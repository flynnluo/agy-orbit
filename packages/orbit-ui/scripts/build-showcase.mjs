import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { buildOrbitApp } from "./build-app.mjs";

const __dirname = dirname(fileURLToPath(import.meta.url));
const pkgRoot = join(__dirname, "..");
const outHtml = join(pkgRoot, "dist/showcase.html");

const stats = await buildOrbitApp({
  entry: join(pkgRoot, "showcase/main.tsx"),
  htmlTemplate: join(pkgRoot, "showcase/index.html"),
  outHtml,
  version: "0.0.0",
  maxBytes: 120 * 1024,
});

console.log(
  `[orbit-ui] Built showcase.html: ${(stats.totalBytes / 1024).toFixed(1)} KiB (css ${(stats.cssBytes / 1024).toFixed(1)} KiB, js ${(stats.jsBytes / 1024).toFixed(1)} KiB)`,
);
