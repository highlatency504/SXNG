import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const product = process.env.SXNG_PRODUCT_ROOT;
if (!product) throw new Error("Set SXNG_PRODUCT_ROOT to the product checkout.");
const root = resolve(product, "UI/SXNG.Tauri");
const require = createRequire(join(root, "package.json"));
const { svelte } = await import(
  pathToFileURL(require.resolve("@sveltejs/vite-plugin-svelte")).href
);

export default {
  root,
  configFile: false,
  cacheDir: join(here, "../target/preview-cache"),
  clearScreen: false,
  plugins: [
    svelte(),
    {
      name: "sxng-preview-host",
      transformIndexHtml: () => [
        {
          tag: "script",
          children: readFileSync(join(here, "host.js"), "utf8"),
          injectTo: "head-prepend",
        },
      ],
    },
  ],
  server: {
    host: "127.0.0.1",
    port: Number(process.env.SXNG_PREVIEW_PORT ?? 1437),
    strictPort: true,
  },
};
