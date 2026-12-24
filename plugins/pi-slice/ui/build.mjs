import { readFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { buildOrbitApp } from "../../../packages/orbit-ui/scripts/build-app.mjs";

const __dirname = dirname(fileURLToPath(import.meta.url));
const pluginManifest = JSON.parse(await readFile(join(__dirname, "../plugin/plugin.json"), "utf8"));
const version = String(pluginManifest.version || "0.0.0").trim();
const outHtml = join(__dirname, "../dist/app.html");

const stats = await buildOrbitApp({
  entry: join(__dirname, "src/main.tsx"),
  htmlTemplate: join(__dirname, "index.html"),
  extraCssFiles: [
    join(__dirname, "src/styles/00-base.css"),
    join(__dirname, "src/styles/10-header-nav.css"),
    join(__dirname, "src/styles/20-timeline-md.css"),
    join(__dirname, "src/styles/30-composer-dialogs.css"),
  ],
  outHtml,
  version,
  maxBytes: 180 * 1024,
});

const built = await readFile(outHtml, "utf8");
if (/\bzod\b/i.test(built)) {
  throw new Error("Build gate failed: unexpected 'zod' reference in dist/app.html");
}

console.log(
  `[pi-slice-ui] Built v${version}: dist/app.html ${(stats.totalBytes / 1024).toFixed(1)} KiB (css ${(stats.cssBytes / 1024).toFixed(1)} KiB, js ${(stats.jsBytes / 1024).toFixed(1)} KiB)`,
);
