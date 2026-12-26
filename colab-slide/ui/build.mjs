import { mkdir, readFile, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { build, transform } from "esbuild";

const __dirname = dirname(fileURLToPath(import.meta.url));
const pluginManifest = JSON.parse(await readFile(join(__dirname, "../plugin/plugin.json"), "utf8"));
const version = String(pluginManifest.version || "0.0.0").trim();
const outHtml = join(__dirname, "../dist/app.html");
const maxBytes = 220 * 1024;

const jsResult = await build({
  entryPoints: [join(__dirname, "src/main.tsx")],
  bundle: true,
  platform: "browser",
  format: "iife",
  target: "es2022",
  jsx: "automatic",
  jsxImportSource: "preact",
  write: false,
  minify: true,
  define: {
    __APP_VERSION__: JSON.stringify(version),
  },
});
const appJs = jsResult.outputFiles[0].text;

const cssFiles = [
  join(__dirname, "src/styles/00-tokens.css"),
  join(__dirname, "src/styles/10-base.css"),
  join(__dirname, "src/styles/00-colab-tokens.css"),
  join(__dirname, "src/styles/10-shell.css"),
  join(__dirname, "src/styles/20-notebook.css"),
  join(__dirname, "src/styles/30-panels.css"),
];
const cssParts = await Promise.all(cssFiles.map((p) => readFile(p, "utf8")));
const minCss = (await transform(cssParts.join("\n"), { loader: "css", minify: true })).code;

const template = await readFile(join(__dirname, "index.html"), "utf8");
const finalHtml = template
  .replace("/*__APP_CSS__*/", () => minCss)
  .replace("/*__APP_JS__*/", () => appJs.replace(/<\/script/gi, "<\\/script"));

const totalBytes = Buffer.byteLength(finalHtml, "utf8");
if (totalBytes > maxBytes) {
  throw new Error(
    `${outHtml} exceeds ${(maxBytes / 1024).toFixed(0)} KiB budget (${(totalBytes / 1024).toFixed(1)} KiB)`,
  );
}
if (/\bzod\b/i.test(finalHtml)) {
  throw new Error("Build gate failed: unexpected 'zod' reference in dist/app.html");
}

await mkdir(dirname(outHtml), { recursive: true });
await writeFile(outHtml, finalHtml, "utf8");

console.log(
  `[colab-slide-ui] Built v${version}: dist/app.html ${(totalBytes / 1024).toFixed(1)} KiB (css ${(Buffer.byteLength(minCss, "utf8") / 1024).toFixed(1)} KiB, js ${(Buffer.byteLength(appJs, "utf8") / 1024).toFixed(1)} KiB)`,
);
