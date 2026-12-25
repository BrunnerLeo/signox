import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { gzipSync } from "node:zlib";
import preact from "@preact/preset-vite";
import { defineConfig, type Plugin } from "vite";

/** Writes .gz files next to the text assets; the CMS serves them directly. */
const gzip: Plugin = {
  name: "gzip",
  apply: "build",
  closeBundle() {
    const dist = join(import.meta.dirname, "dist");
    for (const file of readdirSync(dist, { recursive: true, encoding: "utf8" })) {
      if (/\.(html|js|css|svg)$/.test(file)) {
        writeFileSync(join(dist, `${file}.gz`), gzipSync(readFileSync(join(dist, file)), { level: 9 }));
      }
    }
  },
};

export default defineConfig({
  plugins: [preact(), gzip],
  build: { target: "es2022", assetsInlineLimit: 0, modulePreload: { polyfill: false } },
  server: { proxy: { "/api": "http://127.0.0.1:8080" } },
});
