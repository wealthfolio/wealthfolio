import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import fs from "node:fs";
import path from "path";
import { defineConfig } from "vitest/config";
import { vitestUiBarrelPlugin } from "./scripts/vitest-ui-barrel.ts";

const host = process.env.TAURI_DEV_HOST;
const apiTarget =
  process.env.VITE_API_TARGET || process.env.WF_API_TARGET || "http://127.0.0.1:8088";
const enableProxy = process.env.WF_ENABLE_VITE_PROXY === "true";
const devPort = Number.parseInt(process.env.VITE_DEV_PORT || "1420", 10);
const serverProxy = enableProxy
  ? {
      "/api": {
        target: apiTarget,
        // Profile admission validates the browser Origin against the original Host.
        changeOrigin: false,
      },
      "/docs": {
        target: apiTarget,
        changeOrigin: true,
      },
    }
  : undefined;

// Determine build target: "tauri" for desktop, "web" for browser
// Default to "tauri" for local development - use BUILD_TARGET=web for web builds
// TAURI_DEV_HOST is only set for mobile/network dev, so we can't rely on it
const buildTarget = process.env.BUILD_TARGET || "tauri";

// Modules that are imported both statically and with import(), on purpose:
// addons-core breaks its import cycle with addons-loader, i18n.ts loads every
// catalog lazily while a few English catalogs are needed synchronously, and the
// Tauri adapter imports these Tauri APIs statically. Rolldown warns
// (INEFFECTIVE_DYNAMIC_IMPORT) that such an import() can't split the module out;
// the warning stays on for other module paths.
const intendedMixedImports = [
  "/@tauri-apps/api/core.js",
  "/@tauri-apps/api/event.js",
  "/@tauri-apps/plugin-dialog/dist-js/index.js",
  "/@tauri-apps/plugin-fs/dist-js/index.js",
  "/src/addons/addons-loader.ts",
  "/src/i18n/locales/en/activity.json",
  "/src/i18n/locales/en/settings.json",
  "/src/i18n/locales/en/spending.json",
  "/src/i18n/locales/en/taxonomies.json",
];

// Classify test files into fast (shared module cache) vs isolated projects so
// tests without module/global mocks avoid re-evaluating hundreds of shared
// modules per file, and pure .ts tests skip jsdom altogether.
interface ClassifiedTests {
  nodeFast: string[];
  nodeIsolated: string[];
  domFast: string[];
  domIsolated: string[];
  uiMocked: string[];
}

const ISOLATION_TRIGGER_RE =
  /\bvi\.(mock|doMock|unmock|hoisted|stubGlobal|stubEnv|resetModules|useFakeTimers)\b|\bi18n\.(init|changeLanguage)\(|\binstallFakeAddonDom\b|@vitest-isolate|Object\.defineProperty\(\s*(?:window|globalThis|navigator|document)/;
const UI_BARREL_MOCK_RE = /\bvi\.(?:mock|doMock)\(\s*["']@wealthfolio\/ui["']/;

function classifyTests(srcDir: string): ClassifiedTests {
  const result: ClassifiedTests = {
    nodeFast: [],
    nodeIsolated: [],
    domFast: [],
    domIsolated: [],
    uiMocked: [],
  };
  const stack = [srcDir];
  while (stack.length > 0) {
    const dir = stack.pop()!;
    for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
      const fullPath = path.join(dir, entry.name);
      if (entry.isDirectory()) {
        stack.push(fullPath);
      } else if (/\.(test|spec)\.(js|mjs|cjs|ts|mts|cts|jsx|tsx)$/.test(entry.name)) {
        const rel = path.relative(import.meta.dirname, fullPath).replaceAll(path.sep, "/");
        const content = fs.readFileSync(fullPath, "utf8");
        if (UI_BARREL_MOCK_RE.test(content)) {
          result.uiMocked.push(rel);
          continue;
        }
        const isDom =
          /\.(jsx|tsx)$/.test(entry.name) ||
          content.slice(0, 256).includes("@vitest-environment jsdom");
        const needsIsolation = ISOLATION_TRIGGER_RE.test(content);
        if (isDom) {
          (needsIsolation ? result.domIsolated : result.domFast).push(rel);
        } else {
          (needsIsolation ? result.nodeIsolated : result.nodeFast).push(rel);
        }
      }
    }
  }
  result.nodeFast.sort();
  result.nodeIsolated.sort();
  result.domFast.sort();
  result.domIsolated.sort();
  result.uiMocked.sort();
  return result;
}

const isVitest = Boolean(process.env.VITEST);
const classifiedTests = isVitest
  ? classifyTests(path.resolve(import.meta.dirname, "src"))
  : { nodeFast: [], nodeIsolated: [], domFast: [], domIsolated: [], uiMocked: [] };

// https://vitejs.dev/config/
export default defineConfig({
  envDir: "../..",
  plugins: isVitest ? [react()] : [react(), tailwindcss()],
  publicDir: "public",
  optimizeDeps: {
    include: ["lucide-react", "recharts", "@tauri-apps/plugin-barcode-scanner"],
  },
  define: {
    __BUILD_TARGET__: JSON.stringify(buildTarget),
  },
  resolve: {
    alias: {
      "@wealthfolio/addon-sdk": path.resolve(import.meta.dirname, "../../packages/addon-sdk/src"),
      "@wealthfolio/ui": path.resolve(import.meta.dirname, "../../packages/ui/src"),
      // Conditional adapter alias based on build target
      "@/adapters": path.resolve(
        import.meta.dirname,
        buildTarget === "tauri" ? "./src/adapters/tauri" : "./src/adapters/web",
      ),
      // Platform-specific core module for shared adapters
      "#platform": path.resolve(
        import.meta.dirname,
        buildTarget === "tauri" ? "./src/adapters/tauri/core" : "./src/adapters/web/core",
      ),
      "@": path.resolve(import.meta.dirname, "./src"),
    },
    extensions: [".js", ".ts", ".jsx", ".tsx", ".json"],
  },
  // Vite options tailored for Tauri development and only applied in `tauri dev` or `tauri build`
  //
  // 1. prevent vite from obscuring rust errors
  clearScreen: false,
  // 2. tauri expects a fixed port, fail if that port is not available
  server: {
    port: Number.isFinite(devPort) ? devPort : 1420,
    strictPort: true,
    host: host ? "0.0.0.0" : false,
    headers: {
      "Access-Control-Allow-Origin": "*",
    },
    hmr: host
      ? {
          protocol: "ws",
          host,
          port: 1421,
        }
      : undefined,
    proxy: serverProxy,
    watch: {
      // 3. tell vite to ignore watching `apps/desktop`
      ignored: ["**/apps/tauri/**"],
    },
  },
  // 3. to make use of `TAURI_DEBUG` and other env variables
  // https://tauri.app/v1/api/config#buildconfig.beforedevcommand
  // Connect storage settings belong to Rust; expose only public app configuration.
  envPrefix: [
    "VITE_",
    "TAURI_",
    "CONNECT_API_URL",
    "CONNECT_AUTH_URL",
    "CONNECT_AUTH_PUBLISHABLE_KEY",
    "CONNECT_OAUTH_CALLBACK_URL",
  ],
  build: {
    target: ["chrome107", "edge107", "firefox104", "safari16"],
    // Output to project root's dist folder (for Tauri)
    outDir: "../../dist",
    // outDir is outside the Vite root, so Vite won't clean it by default —
    // stale hashed bundles then accumulate and Tauri embeds the ENTIRE dist
    // tree into release builds (tauri.conf.json frontendDist).
    emptyOutDir: true,
    rolldownOptions: {
      input: {
        main: path.resolve(import.meta.dirname, "index.html"),
        "addon-sandbox": path.resolve(import.meta.dirname, "addon-sandbox.html"),
      },
      onwarn(warning, warn) {
        const id = warning.code === "INEFFECTIVE_DYNAMIC_IMPORT" ? warning.id : undefined;
        if (id && intendedMixedImports.some((suffix) => id.endsWith(suffix))) return;
        warn(warning);
      },
    },
    // don't minify for debug builds
    minify: !process.env.TAURI_DEBUG ? "oxc" : false,
    // produce sourcemaps for debug builds
    sourcemap: !!process.env.TAURI_DEBUG,
  },
  test: {
    globals: true,
    // Vitest 5 clears mock calls before every test by default; keep Vitest 4's
    // behaviour so tests that count calls made in beforeAll or at module load hold.
    clearMocks: false,
    deps: {
      optimizer: {
        client: {
          enabled: true,
          // Pre-bundle heavy third-party packages that tests never vi.mock().
          // Packages mocked by tests (react-router-dom, recharts, react-i18next,
          // @tanstack/react-query, sonner) stay out of the optimizer so partial
          // mocks do not trigger CJS default-export errors.
          include: [
            "@testing-library/react",
            "@testing-library/user-event",
            "@testing-library/jest-dom",
            "@base-ui/react",
            "react-aria-components",
            "@tanstack/react-table",
            "lucide-react",
            "@phosphor-icons/react",
            "motion",
            "date-fns",
            "i18next",
            "react-hook-form",
            "zod",
            "cmdk",
            "react-day-picker",
          ],
        },
      },
    },
    projects: [
      {
        extends: true,
        plugins: [vitestUiBarrelPlugin()],
        test: {
          name: "node-fast",
          environment: "node",
          isolate: false,
          setupFiles: "./src/test/setup-i18n.ts",
          include: classifiedTests.nodeFast,
        },
      },
      {
        extends: true,
        plugins: [vitestUiBarrelPlugin()],
        test: {
          name: "node-isolated",
          environment: "node",
          isolate: true,
          setupFiles: "./src/test/setup-i18n.ts",
          include: classifiedTests.nodeIsolated,
        },
      },
      {
        extends: true,
        plugins: [vitestUiBarrelPlugin()],
        test: {
          name: "dom-fast",
          environment: "jsdom",
          isolate: false,
          setupFiles: "./src/test/setup.ts",
          include: classifiedTests.domFast,
        },
      },
      {
        extends: true,
        plugins: [vitestUiBarrelPlugin()],
        test: {
          name: "dom-isolated",
          environment: "jsdom",
          isolate: true,
          setupFiles: "./src/test/setup.ts",
          include: classifiedTests.domIsolated,
        },
      },
      {
        extends: true,
        test: {
          name: "dom-ui-mocked",
          environment: "jsdom",
          isolate: true,
          setupFiles: "./src/test/setup.ts",
          include: classifiedTests.uiMocked,
        },
      },
    ],
  },
} as unknown as import("vitest/config").UserConfigExport);
