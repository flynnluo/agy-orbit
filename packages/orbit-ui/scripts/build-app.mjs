import { mkdir, readFile, readdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { build, transform } from "esbuild";

const __dirname = dirname(fileURLToPath(import.meta.url));
export const ORBIT_UI_STYLES_DIR = join(__dirname, "../src/styles");

/**
 * Bundles a Preact + @agy-orbit/ui app into a single self-contained HTML file.
 */
export async function buildOrbitApp({
  entry,
  htmlTemplate,
  extraCssFiles = [],
  outHtml,
  version,
  maxBytes = 180 * 1024,
}) {
  const jsResult = await build({
    entryPoints: [entry],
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

  const baseCssNames = (await readdir(ORBIT_UI_STYLES_DIR))
    .filter((f) => f.endsWith(".css"))
    .sort();
  const baseCssPaths = baseCssNames.map((f) => join(ORBIT_UI_STYLES_DIR, f));
  const cssParts = await Promise.all(
    [...baseCssPaths, ...extraCssFiles].map((p) => readFile(p, "utf8")),
  );
  const minCss = (await transform(cssParts.join("\n"), { loader: "css", minify: true })).code;

  const template = await readFile(htmlTemplate, "utf8");
  const finalHtml = template
    .replace("/*__APP_CSS__*/", () => minCss)
    .replace("/*__APP_JS__*/", () => appJs.replace(/<\/script/gi, "<\\/script"));

  const totalBytes = Buffer.byteLength(finalHtml, "utf8");
  if (totalBytes > maxBytes) {
    throw new Error(
      `${outHtml} exceeds ${(maxBytes / 1024).toFixed(0)} KiB budget (${(totalBytes / 1024).toFixed(1)} KiB)`,
    );
  }

  await mkdir(dirname(outHtml), { recursive: true });
  await writeFile(outHtml, finalHtml, "utf8");

  return {
    totalBytes,
    cssBytes: Buffer.byteLength(minCss, "utf8"),
    jsBytes: Buffer.byteLength(appJs, "utf8"),
  };
}
