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

async function open(query = "", [width, height] = [1320, 840]) {
  await browser.resize(width, height);
  await browser.open(`${ORIGIN}?${query}`);
  await browser.evaluate(() => {
    const style = document.createElement("style");
    style.textContent = "*, *::before, *::after { animation: none !important; transition: none !important; }";
    document.head.append(style);
  });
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
async function type(selector, value) {
  await browser.evaluate(
    (target, next) => {
      const element = document.querySelector(target);
      element.focus();
      element.value = next;
      element.dispatchEvent(new Event("input", { bubbles: true }));
    },
    selector,
    value,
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
  const sections = (await text(".settings nav .place")).length;
  for (let index = 0; index < sections; index += 1) {
    await click(".settings nav .place", index);
    await visit(`settings-${index}`);
  }
  await type(".settings input[type=search]", "a");
  await visit("settings-search");
  await click(".settings .search .icon-button");
  await click(".settings nav .place", 3);
  await click(".titles .title");
  await visit("storage");
  await click("dialog[open] .icon-button");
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
  for (const element of document.querySelectorAll(".page *, header *, .dock *, .hints *, dialog *")) {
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
  const controls = [...document.querySelectorAll("header, .page, dialog[open]")].flatMap((area) =>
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
      if (element.contains(other.element) || element.closest("header, dialog") !== other.element.closest("header, dialog")) continue;
      const across = Math.min(box.right, other.box.right) - Math.max(box.left, other.box.left);
      const down = Math.min(box.bottom, other.box.bottom) - Math.max(box.top, other.box.top);
      if (across > 2 && down > 2) found.push(`"${label(element)}" overlaps "${label(other.element)}"`);
    }
  });
  const menu = document.querySelector(".settings nav");
  if (menu && getComputedStyle(menu).position === "sticky") {
    const limit = document.querySelector(".hints")?.getBoundingClientRect().top ?? innerHeight;
    const excess = Math.round(menu.getBoundingClientRect().bottom - limit);
    if (excess > 0) found.push(`the settings sections end ${excess} px below the window`);
  }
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
  { name: "pointer", query: "norunner&trusted&pad=xbox", sizes: [[760, 560], [1000, 700], [1320, 840], [1920, 1080]], scales: [80, 100, 130] },
  { name: "controller", query: "pad=xbox&lang=en", sizes: [[1280, 720], [1920, 1080]], scales: [100, 130] },
])
  test(`every page fits the window with a ${name}`, async () => {
    const problems = [];
    for (const size of sizes)
      for (const scale of scales) {
        await open(`${query}&scale=${scale}`, size);
        if (name === "controller") await click("header .icon-button");
        await pages(async (page) => {
          for (const problem of await browser.evaluate(overflow))
            problems.push(`${size.join("x")} at ${scale} %, ${page}: ${problem}`);
          if (scale === 100) await capture(`${name}-${size[0]}-${page}`);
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

test("the settings search finds an entry and opens it", async () => {
  await open("lang=en");
  await click("header nav .tab", 4);
  const search = ".settings input[type=search]";
  const names = () => text(".results strong");
  await type(search, "INICIO");
  assert.ok((await names()).includes("Start on"));
  await type(search, "teclas asignar");
  assert.deepEqual(await names(), ["Keyboard and mouse"]);
  await type(search, "dead zone");
  assert.deepEqual(await names(), ["Sticks"]);
  await click(".results button");
  await wait(SETTLE);
  assert.deepEqual(await text(".place.current"), ["Controls"]);
  assert.deepEqual(await text(".editor [aria-selected=true]"), ["Sticks"]);
  assert.equal(await browser.evaluate(() => document.activeElement.textContent.trim()), "Sticks");
  await type(search, "nothing like this");
  assert.deepEqual(await names(), []);
  assert.equal((await text(".settings .empty")).length, 1);
  await click(".settings .search .icon-button");
  assert.deepEqual(await text(".place.current"), ["Controls"]);
  await type(search, "language");
  await browser.evaluate(() =>
    dispatchEvent(new KeyboardEvent("keydown", { key: "k", ctrlKey: true, bubbles: true })),
  );
  await wait(SETTLE);
  await type("dialog input", "vibration");
  const options = await text("dialog [role=option]");
  await click("dialog [role=option]", options.findIndex((entry) => entry.includes("Triggers and vibration")));
  assert.deepEqual(await names(), []);
  assert.deepEqual(await text(".editor [aria-selected=true]"), ["Triggers and vibration"]);
});

test("every setting can be reached from the search", async () => {
  await open("trusted&pad=xbox");
  const result = await browser.evaluate(async () => {
    const { app } = await import("/src/store.svelte.ts");
    const { SETTINGS, settingIds } = await import("/src/settings.ts");
    const pause = (time) => new Promise((done) => setTimeout(done, time));
    const lost = [];
    for (const id of settingIds) {
      if (id === "shortcuts" || id === "about") continue;
      app.openSetting(id);
      await pause(60);
      const target = document.querySelector(".spotlight");
      const box = target?.getBoundingClientRect();
      if (!box || box.top < 0 || box.top > innerHeight) lost.push(id);
    }
    const known = new Set(Object.values(SETTINGS).flatMap(({ key }) => key ?? []));
    return { lost, unlisted: Object.keys(app.defaults).filter((key) => !known.has(key)) };
  });
  assert.deepEqual(result, { lost: [], unlisted: [] });
});

test("changed settings return to their initial values", async () => {
  await open("lang=en");
  await click("header nav .tab", 4);
  await click(".settings nav .place", 1);
  const state = () =>
    browser.evaluate(() => [
      document.documentElement.dataset.surface,
      document.documentElement.dataset.motion,
      document.querySelectorAll(".reset").length,
      !!document.querySelector(".content > header .link"),
    ]);
  assert.deepEqual(await state(), ["glass", "on", 0, false]);
  await click(".theme", 1);
  await click("[role=switch]", 1);
  assert.deepEqual(await state(), ["graphite", "off", 1, true]);
  await click(".reset");
  assert.deepEqual(await state(), ["graphite", "on", 0, true]);
  await click(".content > header .link");
  assert.deepEqual(await state(), ["glass", "on", 0, false]);
  await click(".toast .link");
  assert.deepEqual(await state(), ["graphite", "on", 0, true]);
  await click(".settings nav .place");
  await click(".content .button.ghost");
  assert.equal((await state())[0], "glass");
  assert.equal(await browser.evaluate(() => document.documentElement.lang), "en");
});

test("the layout follows the interface size", async () => {
  await open("lang=en", [1000, 700]);
  await click("header nav .tab", 4);
  await click(".settings nav .place", 1);
  const columns = () =>
    browser.evaluate(
      () => getComputedStyle(document.querySelector(".settings")).gridTemplateColumns.split(" ").length,
    );
  assert.equal(await columns(), 2);
  await click(".segmented button", 5);
  assert.equal(await columns(), 1);
  await click(".segmented button", 2);
  assert.equal(await columns(), 2);
});

test("fast changes keep the last value", async () => {
  await open("lang=en&slow");
  await click("header nav .tab", 4);
  await click(".settings nav .place", 1);
  const slider = ".slider input";
  for (const value of [90, 80, 70, 60, 45]) await type(slider, String(value));
  await wait(400);
  const [shown, writes] = await browser.evaluate(
    (target) => [
      document.querySelector(target).value,
      window.previewWrites.map((entry) => entry.AmbientIntensity),
    ],
    slider,
  );
  assert.equal(shown, "45");
  assert.equal(writes.at(-1), 45);
  assert.deepEqual(writes, [...writes].sort((first, second) => second - first));
});

test("accents stay readable and can follow the artwork", async () => {
  const measure = () =>
    browser.evaluate(() => {
      const canvas = document.createElement("canvas");
      canvas.width = canvas.height = 1;
      const context = canvas.getContext("2d", { willReadFrequently: true });
      const probe = document.createElement("i");
      document.body.append(probe);
      const light = (name) => {
        probe.style.color = `var(${name})`;
        context.fillStyle = getComputedStyle(probe).color;
        context.fillRect(0, 0, 1, 1);
        const [red, green, blue] = [...context.getImageData(0, 0, 1, 1).data].map((value) =>
          value / 255 <= 0.04045 ? value / 255 / 12.92 : ((value / 255 + 0.055) / 1.055) ** 2.4,
        );
        return 0.2126 * red + 0.7152 * green + 0.0722 * blue;
      };
      const contrast = (first, second) => {
        const [low, high] = [light(first), light(second)].sort((one, two) => one - two);
        return (high + 0.05) / (low + 0.05);
      };
      const result = {
        accent: getComputedStyle(document.documentElement).getPropertyValue("--accent"),
        ink: Math.min(contrast("--accent-ink", "--accent-light"), contrast("--accent-ink", "--accent-deep")),
        surface: contrast("--accent", "--ink-3-solid"),
      };
      probe.remove();
      return result;
    });
  const accents = new Set();
  for (const accent of ["aqua", "blue", "violet", "pink", "orange", "lime", "artwork"]) {
    await open(`accent=${accent}`);
    await wait(accent === "artwork" ? 400 : 0);
    const result = await measure();
    assert.ok(result.ink >= 4.5 && result.surface >= 4.5, `${accent}: ${JSON.stringify(result)}`);
    accents.add(result.accent);
  }
  assert.equal(accents.size, 7);
  await click(".card .open", 1);
  await wait(400);
  assert.ok(!accents.has((await measure()).accent));
});

test("save copies are created, restored and deleted", async () => {
  await open("lang=en");
  await click("header nav .tab", 4);
  await click(".settings nav .place", 3);
  await click(".titles .title", 1);
  const dialog = "dialog .space";
  const details = () => text(`${dialog} li small`);
  assert.deepEqual(await text(`${dialog} h2`), ["Aurora Drift"]);
  assert.equal((await details()).length, 3);
  await click(`${dialog} .section-header .button`);
  assert.equal((await details()).length, 4);
  assert.match((await details())[0], /^182 MB, 6 files$/);
  await click(`${dialog} li .button`, 3);
  assert.deepEqual(await text("dialog .copy h2"), ["Restore this copy?"]);
  await click("dialog .copy .primary");
  assert.equal((await details()).length, 5);
  assert.match((await details())[0], /automatic$/);
  assert.equal((await text(`${dialog} .parts dd`))[0], "90 MB");
  await click(`${dialog} li .icon-button`);
  await click("dialog .copy .danger");
  assert.equal((await details()).length, 4);
  await click(`${dialog} .parts .link`, 2);
  await click("dialog .copy .danger");
  assert.equal((await text(`${dialog} .parts dd`))[2], "0 B");
  await click(`${dialog} header .icon-button`);
  assert.equal(await browser.evaluate(() => !!document.querySelector("dialog[open]")), false);
  await click(".usage .button");
  await click("dialog .copy .danger");
  assert.equal((await text(".usage dd"))[2], "0 B");
});

test("a removed title can be brought back", async () => {
  await open("lang=en");
  await click("header nav .tab", 4);
  await click(".settings nav .place", 2);
  const titles = () =>
    browser.evaluate(() =>
      [...document.querySelectorAll(".panel:last-of-type .row")].map((row) => [
        row.querySelector("strong").textContent,
        row.querySelector("button").disabled,
      ]),
    );
  assert.deepEqual(await titles(), [["Ember Coast", false], ["Quiet Static", true]]);
  await click(".panel:last-of-type .row button");
  assert.deepEqual(await titles(), [["Quiet Static", true]]);
  await click("header nav .tab", 1);
  assert.ok((await text(".card strong")).includes("Ember Coast"));
});

test("damaged settings are reported and the library opens", async () => {
  await open("lang=en&damaged");
  assert.ok((await text("[role=alert], [role=status]")).some((entry) => entry.includes("The settings were damaged")));
  assert.ok((await text(".card strong")).length);
});

test("no page reports an error", () => assert.deepEqual(browser.errors, []));
