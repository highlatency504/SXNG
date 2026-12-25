import assert from "node:assert/strict";
import { mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { after, before, test } from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";
import { launch, wait } from "./browser.mjs";
import config from "./vite.config.mjs";

const PORT = Number(process.env.SXNG_PREVIEW_CHECK_PORT ?? 1438);
const ORIGIN = `http://127.0.0.1:${PORT}/`;
const SETTLE = 60;
const captures = process.env.SXNG_PREVIEW_CAPTURES;
const require = createRequire(join(config.root, "package.json"));
const vite = join(dirname(require.resolve("vite/package.json")), "dist/node/index.js");
const { createServer } = await import(pathToFileURL(vite).href);

let server;
let browser;

before(async () => {
  server = await createServer({
    ...config,
    cacheDir: join(dirname(fileURLToPath(import.meta.url)), "../target/check-cache"),
    logLevel: "error",
    server: { ...config.server, port: PORT, hmr: false },
  });
  await server.listen();
  browser = await launch();
});
after(async () => {
  await browser?.close();
  await server?.close();
});

async function open(query = "", [width, height] = [1320, 840], scale = 1) {
  await browser.resize(width, height);
  await browser.open(`${ORIGIN}?${query}`);
  await browser.evaluate((value) => {
    const style = document.createElement("style");
    style.textContent = "*, *::before, *::after { animation: none !important; transition: none !important; }";
    document.head.append(style);
    document.documentElement.style.setProperty("--scale", value);
  }, scale);
  await wait(SETTLE);
}
async function click(selector, index = 0) {
  await browser.evaluate(
    (target, position) => {
      const element = document.querySelectorAll(target)[position];
      if (!element) throw new Error(`${target} [${position}] is missing`);
      element.click();
    },
    selector,
    index,
  );
  await wait(SETTLE);
}
const text = (selector) =>
  browser.evaluate(
    (target) => [...document.querySelectorAll(target)].map((element) => element.innerText.trim()),
    selector,
  );
async function capture(name) {
  if (!captures) return;
  mkdirSync(captures, { recursive: true });
  await wait(250);
  writeFileSync(join(captures, `${name}.png`), await browser.screenshot());
}
async function pages(visit) {
  const tabs = "header nav .tab";
  for (const [index, page] of ["home", "library", "activity", "system", "settings"].entries()) {
    await click(tabs, index);
    if (page !== "settings") await visit(page);
  }
  const sections = (await text(".settings nav button")).length;
  for (let index = 0; index < sections; index += 1) {
    await click(".settings nav button", index);
    await visit(`settings-${index}`);
  }
  await click(tabs, 1);
  await click(".card .open");
  for (let index = 0; index < 3; index += 1) {
    await click("[role=tab]", index);
    await visit(`title-${index}`);
  }
}

function overflow() {
  const found = [];
  const skipped = "svg, .brand, .mark, .sr-only";
  for (const element of document.querySelectorAll(".page *, header *, .dock *, .hints *")) {
    if (element.closest(skipped)) continue;
    const { width, height, right } = element.getBoundingClientRect();
    if (!width || !height) continue;
    const style = getComputedStyle(element);
    const name = `${element.tagName}.${element.className} "${(element.ariaLabel ?? element.textContent).trim().slice(0, 30)}"`;
    if (style.position !== "absolute" && right > innerWidth + 1)
      found.push(`${name} ends ${Math.round(right - innerWidth)} px outside`);
    const excess = element.scrollWidth - element.clientWidth;
    if (!element.closest("nav") && style.overflowX === "visible" && element.clientWidth && excess > 12)
      found.push(`${name} holds ${excess} px more than its width`);
  }
  const controls = [...document.querySelectorAll("header, .page")].flatMap((area) =>
    [...area.querySelectorAll("button, select, input, .filter, .segmented")]
      .filter((element) => {
        for (let node = element; node !== area; node = node.parentElement)
          if (/absolute|fixed|sticky/.test(getComputedStyle(node).position)) return false;
        return element.getBoundingClientRect().width > 0;
      })
      .map((element) => ({ element, box: element.getBoundingClientRect() })),
  );
  const label = ({ ariaLabel, textContent, className }) =>
    (ariaLabel ?? (textContent.trim() || className)).slice(0, 30);
  controls.forEach(({ element, box }, index) => {
    for (const other of controls.slice(index + 1)) {
      if (element.contains(other.element) || element.closest("header") !== other.element.closest("header")) continue;
      const across = Math.min(box.right, other.box.right) - Math.max(box.left, other.box.left);
      const down = Math.min(box.bottom, other.box.bottom) - Math.max(box.top, other.box.top);
      if (across > 2 && down > 2) found.push(`"${label(element)}" overlaps "${label(other.element)}"`);
    }
  });
  for (const group of document.querySelectorAll(".find .segmented")) {
    const { top } = group.getBoundingClientRect();
    const row = [...group.parentElement.children].filter(
      (sibling) => Math.abs(sibling.getBoundingClientRect().top - top) < 12,
    );
    if (row.length === 1) found.push(`${group.ariaLabel} is alone on its row`);
  }
  return found;
}

for (const { name, query, sizes, scales } of [
  { name: "pointer", query: "norunner&pad=xbox", sizes: [[760, 560], [1000, 700], [1320, 840], [1920, 1080]], scales: [0.8, 1, 1.3] },
  { name: "controller", query: "pad=xbox&lang=en", sizes: [[1280, 720], [1920, 1080]], scales: [1, 1.3] },
])
  test(`every page fits the window with a ${name}`, async () => {
    const problems = [];
    for (const size of sizes)
      for (const scale of scales) {
        await open(query, size, scale);
        if (name === "controller") await click("header .icon-button");
        await pages(async (page) => {
          for (const problem of await browser.evaluate(overflow))
            problems.push(`${size.join("x")} at ${scale}, ${page}: ${problem}`);
          if (scale === 1) await capture(`${name}-${size[0]}-${page}`);
        });
      }
    assert.deepEqual(problems, []);
  });

test("the home shelves separate played titles", async () => {
  await open("lang=en");
  assert.deepEqual(await text(".shelf h2"), ["Keep playing", "Not played yet"]);
  const shelves = await browser.evaluate(() =>
    [...document.querySelectorAll(".shelf")].map((shelf) =>
      [...shelf.querySelectorAll("small")].map((entry) => entry.textContent.trim()),
    ),
  );
  assert.ok(shelves[0].length && shelves[0].every((entry) => !/^Not played$/.test(entry)));
  assert.ok(shelves[1].length && shelves[1].every((entry) => /^(Not played|Unavailable)$/.test(entry)));
});

test("a trusted title starts without asking again", async () => {
  await open("lang=en");
  await click(".hero .button.primary");
  assert.equal(await browser.evaluate(() => !!document.querySelector("dialog[open]")), true);
  await click("dialog input[type=checkbox]");
  await click("dialog .button.primary");
  assert.equal((await text(".dock strong")).length, 1);
  await click(".dock .button");
  await wait(900);
  assert.equal((await text(".dock strong")).length, 0);
  await click(".hero .button.primary");
  assert.equal(await browser.evaluate(() => !!document.querySelector("dialog[open]")), false);
  assert.equal((await text(".dock strong")).length, 1);
});

test("the session limit of a title can be set and removed", async () => {
  await open("lang=en");
  await click(".card .open");
  await click("[role=tab]", 1);
  const select = "select[aria-label='Session limit']";
  const choose = async (value) => {
    await browser.evaluate(
      (target, choice) => {
        const element = document.querySelector(target);
        element.value = choice;
        element.dispatchEvent(new Event("change", { bubbles: true }));
      },
      select,
      value,
    );
    await wait(SETTLE);
  };
  const state = () =>
    browser.evaluate(
      (target) => [
        document.querySelector(target).value,
        document.querySelector("input[aria-label='Limit in seconds']")?.value ?? null,
      ],
      select,
    );
  assert.deepEqual(await state(), ["inherit", null]);
  await choose("seconds");
  assert.deepEqual(await state(), ["seconds", "60"]);
  await choose("none");
  assert.deepEqual(await state(), ["none", null]);
  await choose("inherit");
  assert.deepEqual(await state(), ["inherit", null]);
});

test("failures are explained in the interface language", async () => {
  for (const [language, sentence] of [["en", "The session reached its time limit."], ["es", "La sesión alcanzó su límite de tiempo."]]) {
    await open(`lang=${language}`);
    await click("header nav .tab", 2);
    const failures = await browser.evaluate(() => {
      for (const entry of document.querySelectorAll("details")) entry.open = true;
      return [...document.querySelectorAll(".failure")].map((entry) => entry.textContent.trim());
    });
    assert.ok(failures.includes(sentence), failures.join("\n"));
  }
});

test("every launcher error has a Spanish sentence", async () => {
  await open("lang=es");
  const sources = ["core/src", "src-tauri/src"].flatMap((directory) =>
    readdirSync(join(config.root, directory))
      .filter((name) => name.endsWith(".rs"))
      .map((name) => readFileSync(join(config.root, directory, name), "utf8")),
  );
  const sentences = sources.flatMap((source) =>
    [...source.matchAll(/(?:LauncherError|return Err)\(\s*(?:format!\(\s*)?"([^"]+)"/g)].map(
      ([, sentence]) => sentence.replace(/\{[A-Z_]+\}/g, "7"),
    ),
  );
  assert.ok(sentences.length > 20);
  const untranslated = await browser.evaluate(async (list) => {
    const { describe } = await import("/src/messages.ts");
    return list.filter((sentence) => {
      const result = describe(sentence, "es");
      return result === sentence || result.includes("#") || describe(sentence, "en") !== sentence;
    });
  }, sentences);
  assert.deepEqual(untranslated, []);
});

test("damaged settings are reported and the library opens", async () => {
  await open("lang=en&damaged");
  assert.ok((await text("[role=alert], [role=status]")).some((entry) => entry.includes("The settings were damaged")));
  assert.ok((await text(".card strong")).length);
});

test("no page reports an error", () => assert.deepEqual(browser.errors, []));
