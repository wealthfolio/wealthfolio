import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import fs from "node:fs";
import path from "path";
import { defineConfig } from "vitest/config";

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

// Classify pure .ts/.js test files (without DOM usage) into fast (shared module
// cache) vs isolated Node projects. All .tsx tests, @vitest-environment jsdom
// tests, and any newly created files during `test:watch` fall through to the
// wildcard `dom` project (jsdom + isolate: true).
interface NodeTests {
  nodeFast: string[];
  nodeIsolated: string[];
}

const ISOLATION_TRIGGER_RE =
  /\bvi\.(mock|doMock|unmock|hoisted|stubGlobal|stubEnv|resetModules|useFakeTimers)\b|\bi18n\.(init|changeLanguage)\(|\binstallFakeAddonDom\b|@vitest-isolate|Object\.defineProperty\(\s*(?:window|globalThis|navigator|document)/;

function classifyNodeTests(srcDir: string): NodeTests {
  const result: NodeTests = { nodeFast: [], nodeIsolated: [] };
  const stack = [srcDir];
  while (stack.length > 0) {
    const dir = stack.pop()!;
    for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
      const fullPath = path.join(dir, entry.name);
      if (entry.isDirectory()) {
        stack.push(fullPath);
      } else if (/\.(test|spec)\.(js|mjs|cjs|ts|mts|cts)$/.test(entry.name)) {
        const content = fs.readFileSync(fullPath, "utf8");
        if (content.slice(0, 256).includes("@vitest-environment jsdom")) {
          continue;
        }
        const rel = path.relative(import.meta.dirname, fullPath).replaceAll(path.sep, "/");
        (ISOLATION_TRIGGER_RE.test(content) ? result.nodeIsolated : result.nodeFast).push(rel);
      }
    }
  }
  result.nodeFast.sort();
  result.nodeIsolated.sort();
  return result;
}

const isVitest = Boolean(process.env.VITEST);
const nodeTests = isVitest
  ? classifyNodeTests(path.resolve(import.meta.dirname, "src"))
  : { nodeFast: [], nodeIsolated: [] };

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
        test: {
          name: "node-fast",
          environment: "node",
          isolate: false,
          setupFiles: "./src/test/setup-i18n.ts",
          include: nodeTests.nodeFast,
        },
      },
      {
        extends: true,
        test: {
          name: "node-isolated",
          environment: "node",
          isolate: true,
          setupFiles: "./src/test/setup-i18n.ts",
          include: nodeTests.nodeIsolated,
        },
      },
      {
        extends: true,
        test: {
          name: "dom",
          environment: "jsdom",
          isolate: true,
          // Long form and dialog tests can exceed 5 seconds on slow CI runners.
          testTimeout: 15_000,
          setupFiles: "./src/test/setup.ts",
          // Wildcard include keeps newly created/renamed test files discoverable
          // during `pnpm test:watch` without requiring a Vitest restart.
          include: ["src/**/*.{test,spec}.{js,mjs,cjs,ts,mts,cts,jsx,tsx}"],
          exclude: [
            "**/node_modules/**",
            "**/.git/**",
            ...nodeTests.nodeFast,
            ...nodeTests.nodeIsolated,
          ],
        },
      },
    ],
  },
} as unknown as import("vitest/config").UserConfigExport);
