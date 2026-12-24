import { spawn } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const BROWSERS = [
  "Microsoft/Edge/Application/msedge.exe",
  "Google/Chrome/Application/chrome.exe",
];
const ROOTS = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"];
const CANDIDATES = [
  process.env.SXNG_BROWSER,
  ...BROWSERS.flatMap((path) => ROOTS.map((root) => join(process.env[root] ?? "", path))),
];

export const wait = (milliseconds) =>
  new Promise((done) => setTimeout(done, milliseconds));

async function until(condition, message, attempts = 200) {
  for (let attempt = 0; attempt < attempts; attempt += 1) {
    const value = await condition();
    if (value) return value;
    await wait(50);
  }
  throw new Error(message);
}

export async function launch() {
  const executable = CANDIDATES.find((path) => path && existsSync(path));
  if (!executable) throw new Error("Set SXNG_BROWSER to a Chromium browser.");
  const profile = mkdtempSync(join(tmpdir(), "sxng-preview-"));
  const process = spawn(
    executable,
    [
      "--headless=new",
      "--remote-debugging-port=0",
      `--user-data-dir=${profile}`,
      "--no-first-run",
      "--no-default-browser-check",
      "--disable-extensions",
      "--force-device-scale-factor=1",
      "about:blank",
    ],
    { stdio: "ignore", windowsHide: true },
  );
  const exited = new Promise((done) => process.once("exit", done));
  const active = join(profile, "DevToolsActivePort");
  const port = await until(
    () => existsSync(active) && readFileSync(active, "utf8").split("\n")[0],
    "The browser did not start.",
  );
  const targets = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
  const socket = new WebSocket(
    targets.find((target) => target.type === "page").webSocketDebuggerUrl,
  );
  await new Promise((done, fail) => {
    socket.onopen = done;
    socket.onerror = fail;
  });
  const pending = new Map();
  const errors = [];
  let sequence = 0;
  socket.onmessage = ({ data }) => {
    const { id, result, error, method, params } = JSON.parse(data);
    if (id) {
      const { done, fail } = pending.get(id);
      pending.delete(id);
      if (error) fail(new Error(error.message));
      else done(result);
    } else if (method === "Runtime.exceptionThrown") {
      const { exception, text } = params.exceptionDetails;
      errors.push(exception?.description ?? text);
    } else if (method === "Runtime.consoleAPICalled" && params.type === "error") {
      errors.push(params.args.map((entry) => entry.value ?? entry.description).join(" "));
    }
  };
  const send = (method, params = {}) =>
    new Promise((done, fail) => {
      const id = ++sequence;
      pending.set(id, { done, fail });
      socket.send(JSON.stringify({ id, method, params }));
    });
  const evaluate = async (task, ...values) => {
    const { result, exceptionDetails } = await send("Runtime.evaluate", {
      expression: `(${task})(...${JSON.stringify(values)})`,
      awaitPromise: true,
      returnByValue: true,
    });
    if (exceptionDetails)
      throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text);
    return result.value;
  };
  await send("Page.enable");
  await send("Runtime.enable");
  return {
    errors,
    evaluate,
    resize: (width, height) =>
      send("Emulation.setDeviceMetricsOverride", {
        width,
        height,
        deviceScaleFactor: 1,
        mobile: false,
      }),
    open: async (url) => {
      await send("Page.navigate", { url });
      await until(
        () =>
          evaluate(() => document.readyState === "complete" && !!document.querySelector(".page"))
            .catch(() => false),
        `${url} did not load.`,
      );
      await evaluate(() => document.fonts.ready.then(() => true));
    },
    key: async (key, { code = key, modifiers = 0, keyCode = 0 } = {}) => {
      const event = { key, code, modifiers, windowsVirtualKeyCode: keyCode };
      await send("Input.dispatchKeyEvent", { type: "keyDown", ...event });
      await send("Input.dispatchKeyEvent", { type: "keyUp", ...event });
    },
    screenshot: async () =>
      Buffer.from((await send("Page.captureScreenshot", { format: "png" })).data, "base64"),
    close: async () => {
      await send("Browser.close").catch(() => {});
      await exited;
      for (let attempt = 0; attempt < 40; attempt += 1) {
        try {
          rmSync(profile, { recursive: true, force: true });
          return;
        } catch {
          await wait(100);
        }
      }
    },
  };
}
