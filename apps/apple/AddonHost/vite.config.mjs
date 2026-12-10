// Builds the add-on host page for the native app from the web's own add-on
// host code (apps/frontend/src/addons), unchanged. Tauri's modules are swapped
// for shims that hand each command to the app (see src/shims), the way the
// web build swaps the Tauri adapters for HTTP ones.
//
//   pnpm --dir apps/frontend exec vite build --config ../apple/AddonHost/vite.config.mjs
//
// Vite and its plugins resolve from apps/frontend, which owns them.
import { createRequire } from "node:module";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const frontend = path.resolve(here, "../../frontend");
const fromFrontend = createRequire(path.join(frontend, "package.json"));
const load = async (name) => (await import(pathToFileURL(fromFrontend.resolve(name)).href)).default;

const tailwindcss = await load("@tailwindcss/vite");
const shims = path.join(here, "src/shims");

export default {
  root: here,
  base: "./",
  publicDir: false,
  plugins: [tailwindcss()],
  define: {
    __BUILD_TARGET__: JSON.stringify("tauri"),
  },
  resolve: {
    alias: [
      { find: "@tauri-apps/api/core", replacement: path.join(shims, "tauri-core.ts") },
      { find: "@tauri-apps/api/event", replacement: path.join(shims, "tauri-event.ts") },
      { find: "@tauri-apps/api/app", replacement: path.join(shims, "tauri-app.ts") },
      { find: "@tauri-apps/api/window", replacement: path.join(shims, "tauri-window.ts") },
      { find: "@tauri-apps/plugin-log", replacement: path.join(shims, "tauri-log.ts") },
      { find: "@tauri-apps/plugin-dialog", replacement: path.join(shims, "tauri-dialog.ts") },
      { find: "@tauri-apps/plugin-fs", replacement: path.join(shims, "tauri-fs.ts") },
      { find: "@tauri-apps/plugin-deep-link", replacement: path.join(shims, "tauri-deep-link.ts") },
      { find: /^react-router-dom$/, replacement: fromFrontend.resolve("react-router-dom") },
      { find: /^sonner$/, replacement: path.join(shims, "sonner.ts") },
      {
        find: "@wealthfolio/addon-sdk",
        replacement: path.resolve(frontend, "../../packages/addon-sdk/src"),
      },
      { find: "@wealthfolio/ui", replacement: path.resolve(frontend, "../../packages/ui/src") },
      {
        find: "@/lib/utils",
        replacement: path.resolve(frontend, "../../packages/ui/src/lib/utils"),
      },
      { find: "@/adapters", replacement: path.join(frontend, "src/adapters/tauri") },
      { find: "#platform", replacement: path.join(frontend, "src/adapters/tauri/core") },
      { find: /^@\//, replacement: `${path.join(frontend, "src")}/` },
    ],
    extensions: [".js", ".ts", ".jsx", ".tsx", ".json"],
  },
  build: {
    outDir: path.resolve(here, "../build/AddonHost"),
    emptyOutDir: true,
    assetsInlineLimit: 0,
    target: ["safari17"],
    sourcemap: false,
  },
};
