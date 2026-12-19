import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";

// A self-contained, read-only operator entry. The LAN server exposes only these two files.
import { localizationPlugin } from "./vite.i18n";

export default defineConfig({
  plugins: [localizationPlugin(), svelte()],
  publicDir: false,
  build: {
    outDir: "dist/browser",
    lib: {
      entry: "src/browser-operator.ts",
      formats: ["es"],
      fileName: () => "operator.js",
      cssFileName: "operator",
    },
    rollupOptions: { output: { codeSplitting: false } },
  },
});
