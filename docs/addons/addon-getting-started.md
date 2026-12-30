## Prerequisites

```bash
# Check Node.js version (requires 20+)
node --version

# Check pnpm
pnpm --version

# Install pnpm if needed
npm install -g pnpm
```

Requirements:

- Node.js 20+ and pnpm
- Wealthfolio desktop app (optional but recommended: running in development mode
  for live reload and testing)
- Basic TypeScript and React knowledge
- Code editor (VS Code recommended)

## Start Wealthfolio (Recommended)

For the best development experience with live reload and testing, start
Wealthfolio in addon development mode:

```bash
# Clone Wealthfolio repository (if not already done)
git clone https://github.com/wealthfolio/wealthfolio.git
cd wealthfolio

# Install dependencies
pnpm install

# Start in addon development mode
VITE_ENABLE_ADDON_DEV_MODE=true pnpm tauri dev
```

This enables:

- Live addon reload when files change
- Better error messages and debugging
- Automatic addon discovery
- Console logging for development
- Brokered `ctx.api.network` requests without installing the addon. The dev
  server's `manifest.json` is used as is: its `network.allowedHosts` are
  approved, its permissions apply, and it overrides an installed copy of the
  same addon while the dev runtime is active (debug builds only). A failed dev
  activation removes its authorization and allows the installed copy to load

> **Note:** For browser-only development (without Tauri), you can use
> `pnpm dev:addons` instead. Brokered network requests are not available there;
> install the addon to test them.

## Create New Addon

```bash
# Navigate to development directory
cd ~/Documents/WealthfolioAddons

# Create addon using CLI
npx @wealthfolio/addon-dev-tools create hello-world-addon

# Navigate and install
cd hello-world-addon
pnpm install
```

This will scaffold a new addon project with the following structure:

```
hello-world-addon/
├── src/
│   ├── addon.tsx           # Main addon entry point
│   ├── components/         # React components
│   ├── hooks/              # React hooks
│   ├── pages/              # Addon pages
│   ├── utils/              # Utility functions
│   └── types/              # Type definitions
├── dist/                   # Built files (generated)
├── assets/                 # Private static assets (optional)
├── manifest.json           # Addon metadata and permissions
├── package.json            # NPM package configuration
├── vite.config.ts          # Build configuration
├── tsconfig.json           # TypeScript configuration
└── README.md               # Documentation
```

## Manifest File

`manifest.json` defines metadata, the pages your addon contributes, and any data
permissions it needs:

```json
{
  "id": "hello-world-addon",
  "name": "Hello World Addon",
  "version": "1.0.0",
  "description": "My first Wealthfolio addon",
  "author": "Your Name",
  "main": "dist/addon.js",
  "sdkVersion": "3.8.0",
  "minWealthfolioVersion": "3.8.0",
  "enabled": true,
  "contributes": {
    "routes": [{ "id": "hello-world" }],
    "links": {
      "sidebar": [
        {
          "id": "hello-world",
          "route": "hello-world",
          "label": "Hello World",
          "icon": "puzzle-piece",
          "order": 100
        }
      ]
    }
  },
  "permissions": []
}
```

Navigation is **declarative**: the host reads `contributes.routes` and
`contributes.links` from the manifest and renders your sidebar entry _without_
running your addon (this is what enables lazy activation). A **route** is a
durable addon page; a **link** places a route into a host slot (only `"sidebar"`
is consumed today) and references a declared route by `id`. The runtime
`router.add({ id })` in the next section MUST use the same id as the declared
route.

The host derives the route URL from the manifest `id`, so this root page is
mounted at `/addons/hello-world-addon`. Omit `path` for the root; nested pages
use a relative suffix such as `"path": "reports/:year"`.

> **Permissions:** `ui`, `navigation`, `query`, `toast`, `logger`, and `storage`
> are implicit **baseline capabilities** — you do not declare them. Only data
> categories (`accounts`, `portfolio`, `activities`, …) plus `files`, `network`,
> `secrets`, `events`, `snapshots`, and `settings` require a permission entry
> and user consent.

## Main Addon File

`src/addon.tsx` contains the addon logic:

```typescript
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import type { AddonContext, AddonEnableFunction } from '@wealthfolio/addon-sdk';

function HelloWorldPage() {
  return (
    <div className="p-6 max-w-4xl mx-auto">
      <h1 className="text-4xl font-bold mb-4">Hello Wealthfolio</h1>
      <p className="text-xl mb-8">Your first addon is working.</p>

      <div className="border rounded-lg p-6">
        <h2 className="text-lg font-semibold mb-2">Success</h2>
        <p>You've successfully created and loaded your first addon.</p>
      </div>
    </div>
  );
}

// The host owns a single React root per addon and mounts the route `component`
// itself (with no ctx), so capture the context at enable time for the route
// wrapper to hand down. Do NOT call createRoot yourself.
let addonCtx: AddonContext | undefined;

const HelloWorldRoute = () => (
  <QueryClientProvider client={addonCtx!.api.query.getClient() as QueryClient}>
    <HelloWorldPage />
  </QueryClientProvider>
);

const enable: AddonEnableFunction = (ctx) => {
  addonCtx = ctx;

  // The route `id` MUST match `contributes.routes[].id` in manifest.json.
  // The sidebar entry is declared in the manifest, so there is no
  // ctx.sidebar.addItem call here.
  ctx.router.add({
    id: 'hello-world',
    path: '/addons/hello-world-addon',
    component: HelloWorldRoute,
  });

  ctx.api.logger.info('Hello World addon loaded');

  // The host owns the React root, so there is nothing to unmount here.
  ctx.onDisable(() => {
    addonCtx = undefined;
    ctx.api.logger.info('Hello World addon disabled');
  });
};

export default enable;
```

## Add Packaged Assets

Wealthfolio 3.7 automatically indexes `assets/**` and `dist/assets/**`; there is
no `assets` manifest field or permission. Load a hand-authored image, JSON file,
font, media file, or Wasm module through the private registry:

```typescript
const logoUrl = await ctx.assets.getUrl("assets/logo.png");
const configBlob = await ctx.assets.getBlob("assets/config.json");
const config = JSON.parse(await configBlob.text());
```

Use Blob URLs only for the current addon lifetime. The sandbox revokes them on
reload or disable. Local CSS `url(...)` references are resolved relative to the
stylesheet automatically, while remote CSS URLs and `@import` are rejected.
JavaScript/JSX strings are not rewritten, so images rendered by components must
use `getUrl()`.

`ctx.assets` contains package files; `ctx.api.assets` manages Wealthfolio
financial instruments. Addons using `ctx.assets` must set `sdkVersion` and
`minWealthfolioVersion` to `3.7.0`. See the
[v3.6 to v3.7 guide](./addon-migration-guide-v3.6-to-v3.7.md) for limits and
compatibility.

> **Do not call `createRoot` yourself.** The host owns the single React root and
> mounts your `component` into it. A per-route `createRoot` leaves an orphaned
> React tree whose re-renders never reach the DOM — the classic "buttons do
> nothing" bug. The component receives a `{ location }` prop (an
> `AddonRouteLocation`), and the sandbox has **no** react-router provider, so do
> not call `useLocation()` / `useParams()`. `render` still exists as a legacy
> imperative escape hatch, but `component` is preferred.

## Start Development

```bash
# Start development server (recommended)
pnpm dev:server
```

Output:

```
Wealthfolio Addon Development Server
Addon: hello-world-addon
Server: http://localhost:3001
Watching for changes...
```

### Hot Reload Features

- File watching in `src/` directory
- Fast rebuilds with Vite
- Hot Module Replacement for component updates
- Auto-discovery by Wealthfolio
- Error recovery with overlay messages

### Available Commands

```bash
pnpm dev:server   # Start development server (recommended)
pnpm build        # Production build
pnpm type-check   # Run TypeScript checks
pnpm lint         # Run configured checks (the CLI initially uses tsc)
pnpm format       # After adding a formatter; see recommended tooling below
pnpm bundle       # Bundle addon for distribution
```

Verify in Wealthfolio:

1. Open Wealthfolio in addon development mode with
   `VITE_ENABLE_ADDON_DEV_MODE=true pnpm tauri dev`
2. Check sidebar for "Hello World"
3. Click to load addon page
4. Check console for log message

## Add Data Access

For data access, it's recommended to use
[TanStack Query](https://tanstack.com/query/latest).

First, install TanStack Query in your addon:

```bash
pnpm add @tanstack/react-query@^5.90.0
```

Update `src/addon.tsx` to access portfolio data using TanStack Query:

```typescript
import {
  QueryClient,
  QueryClientProvider,
  useQuery,
} from '@tanstack/react-query';
import { useEffect } from 'react';
import type {
  Account,
  AddonContext,
  AddonEnableFunction,
} from '@wealthfolio/addon-sdk';

function HelloWorldPage({ ctx }: { ctx: AddonContext }) {
  const {
    data: accounts = [],
    isLoading,
    isError,
    error,
    refetch
  } = useQuery<Account[]>({
    queryKey: ['accounts'],
    queryFn: () => ctx.api.accounts.getAll(),
    staleTime: 5 * 60 * 1000, // 5 minutes
    refetchOnWindowFocus: false,
  });

  useEffect(() => {
    if (isError) {
      ctx.api.logger.error(`Failed to load accounts: ${String(error)}`);
    }
  }, [ctx, error, isError]);

  return (
    <div className="p-6 max-w-4xl mx-auto">
      <h1 className="text-3xl font-bold mb-6">Hello Wealthfolio</h1>

      <div className="border rounded-lg p-6 mb-8">
        <div className="flex justify-between items-center mb-4">
          <h2 className="text-lg font-semibold">Portfolio Summary</h2>
          <button
            onClick={() => refetch()}
            disabled={isLoading}
            className="px-3 py-1 text-sm border rounded hover:bg-gray-50 disabled:opacity-50"
          >
            {isLoading ? 'Loading...' : 'Refresh'}
          </button>
        </div>

        {isLoading ? (
          <div className="flex items-center space-x-2">
            <div className="animate-spin rounded-full h-4 w-4 border-b-2 border-gray-900"></div>
            <span>Loading accounts...</span>
          </div>
        ) : isError ? (
          <div className="text-red-600">
            <p>Failed to load accounts: {error?.message}</p>
            <button
              onClick={() => refetch()}
              className="mt-2 px-3 py-1 text-sm bg-red-100 text-red-700 rounded hover:bg-red-200"
            >
              Try Again
            </button>
          </div>
        ) : (
          <div>
            <p className="mb-4">
              You have {accounts.length} account{accounts.length !== 1 ? 's' : ''}:
            </p>

            {accounts.length > 0 ? (
              <div className="grid gap-3">
                {accounts.map((account) => (
                  <div key={account.id} className="border rounded-lg p-4">
                    <div className="flex justify-between items-center">
                      <div>
                        <h3 className="font-semibold">{account.name}</h3>
                        <p className="text-sm text-muted-foreground">
                          {account.currency} • {account.isActive ? 'Active' : 'Inactive'}
                        </p>
                      </div>
                      <div className="text-right">
                        <div className="text-lg font-semibold">
                          {account.accountType}
                        </div>
                        <div className="text-sm text-muted-foreground">
                          {account.trackingMode}
                        </div>
                      </div>
                    </div>
                  </div>
                ))}
              </div>
            ) : (
              <p className="text-muted-foreground">
                No accounts found. Add an account in Wealthfolio to see data.
              </p>
            )}
          </div>
        )}
      </div>
    </div>
  );
}

// The host mounts this route component itself with no ctx, so the wrapper
// pulls the captured context and shares one QueryClient across navigations.
let addonCtx: AddonContext | undefined;

const HelloWorldRoute = () => (
  <QueryClientProvider client={addonCtx!.api.query.getClient() as QueryClient}>
    <HelloWorldPage ctx={addonCtx!} />
  </QueryClientProvider>
);

const enable: AddonEnableFunction = (ctx) => {
  addonCtx = ctx;

  ctx.router.add({
    id: 'hello-world',
    path: '/addons/hello-world-addon',
    component: HelloWorldRoute,
  });

  ctx.onDisable(() => {
    addonCtx = undefined;
  });
};

export default enable;
```

## Update Permissions

Update `manifest.json` to include account access. Each permission is an object
declaring a data `category`, the `functions` you call, and a human-readable
`purpose` shown to the user at install time:

```json
{
  "id": "hello-world-addon",
  "name": "Hello World Addon",
  "version": "1.0.0",
  "description": "My first Wealthfolio addon",
  "author": "Your Name",
  "main": "dist/addon.js",
  "sdkVersion": "3.8.0",
  "minWealthfolioVersion": "3.8.0",
  "enabled": true,
  "contributes": {
    "routes": [{ "id": "hello-world" }],
    "links": {
      "sidebar": [
        {
          "id": "hello-world",
          "route": "hello-world",
          "label": "Hello World",
          "icon": "puzzle-piece",
          "order": 100
        }
      ]
    }
  },
  "permissions": [
    {
      "category": "accounts",
      "functions": ["getAll"],
      "purpose": "Display account summary"
    }
  ]
}
```

There is no `ui` permission — reading portfolio/UI navigation is part of the
baseline. Only the `accounts` data access needs declaring here.

## Build and Package

```bash
# Build for production
pnpm build

# Package for distribution
pnpm bundle
```

Creates `dist/hello-world-addon.zip` for installation.

## Tell Users About New Versions

People who install your addon from a file can ask Wealthfolio to tell them when
a new version is out. For that:

1. Name the public GitHub repository in `manifest.json`, exactly as
   `https://github.com/<owner>/<repo>`:

   ```json
   "repository": "https://github.com/your-name/hello-world-addon"
   ```

2. Publish each version as a GitHub release whose tag is the manifest `version`,
   with or without a `v`: `v1.2.0` or `1.2.0`. Attach the zip to it.

Settings → Add-ons then shows a **Check for updates** switch on your addon. It
is off by default, and Wealthfolio asks GitHub nothing until the user turns it
on. After that, opening the page reads the release GitHub shows as latest, at
most once an hour. GitHub leaves out drafts and releases marked as pre-releases,
so mark betas that way: when the latest release has a beta tag, or a tag that is
not a version, no update is shown.

A newer version shows a link to the release page. Nothing is downloaded or
installed: the user gets the zip there and uses **Install from file**, where
they review its permissions and hosts as usual.

The switch belongs to the user and to that repository. A value shipped in a
package is ignored, a new version from the same repository keeps the choice, and
a package that names another repository starts with the check off. If you rename
or transfer the repository, publish a version with the new address: Wealthfolio
does not follow GitHub's redirect to the new one.

## Debugging and Development Tools

### Browser Developer Tools

Access full debugging capabilities:

```typescript
// Use console for debugging
ctx.api.logger.info("Debug message");
ctx.api.logger.error("Error message");

// Access React DevTools
// Components will show up in React DevTools extension
```

### Error Handling

```typescript
const enable: AddonEnableFunction = (ctx) => {
  try {
    // Your addon code
  } catch (error) {
    ctx.api.logger.error("Addon error: " + (error as Error).message);
    // Handle gracefully
  }
};
```

> **Sandbox error surfaces.** Because addons run in an isolated sandbox, the
> host classifies common failures and surfaces them both as a toast and as an
> inline panel in the addon frame: **blocked storage** (a `localStorage` call —
> use `ctx.api.storage` instead), an **unknown API** (calling a method the host
> doesn't expose), or an **unavailable route surface** (navigating to a route
> whose runtime `router.add({ id })` doesn't match a declared
> `contributes.routes[].id`). Watch for these when a page renders blank or a
> control does nothing.

### Development Server Features

- Port: `http://localhost:3001`
- CORS configured for Wealthfolio
- Source maps for debugging
- Real-time TypeScript checking
- Hot Module Replacement
- Coherent `/runtime-package` generations for code, CSS, and private assets

Wealthfolio 3.7 requires `@wealthfolio/addon-dev-tools` 3.7 or newer. If the
host reports that the server does not support v3.7 runtime packages, upgrade the
package and restart `pnpm dev:server`.

## IDE Setup

### VS Code (Recommended)

Recommended extensions:

- TypeScript 7 (`typescriptteam.native-preview`), after opting into TypeScript 7
  below
- Oxc (`oxc.oxc-vscode`), for Oxlint and Oxfmt
- ESLint, if your addon retains ESLint rules
- ES7+ React/Redux/React-Native snippets
- Tailwind CSS IntelliSense
- Auto Rename Tag
- Error Lens

After installing the [recommended tooling](#recommended-tooling), create
`.vscode/settings.json`:

```json
{
  "typescript.preferences.importModuleSpecifier": "relative",
  "editor.formatOnSave": true,
  "editor.defaultFormatter": "oxc.oxc-vscode",
  "js/ts.experimental.useTsgo": true,
  "js/ts.tsdk.path": "./node_modules/@typescript/native"
}
```

## Code Quality and Testing

### Recommended Tooling

We recommend TypeScript 7, typed Oxlint, and Oxfmt for TypeScript/React addon
projects too. These are development tools; an addon's compiler, linter, and
formatter do not have to match the host app to run in Wealthfolio.

This setup is opt-in. The current CLI template still installs TypeScript 5.9,
uses `tsc --noEmit` for both `lint` and `type-check`, and does not install a
formatter. Existing ESLint/Prettier setups remain supported.

To adopt the versions used by this repository, run in your addon directory:

```bash
pnpm add -D '@typescript/native@npm:typescript@^7.0.2' \
  'typescript@npm:@typescript/typescript6@^6.0.2' \
  oxlint@^1.89.0 oxlint-tsgolint@^7.0.2005 oxfmt@^0.74.0
```

The native alias supplies `tsc`; the TypeScript 6 alias keeps the compiler API
available to tools such as typescript-eslint. Keep required ambient types
explicit in `tsconfig.json`, as the CLI template already does with
`"types": ["node", "react", "react-dom"]`. See the repository's
[TypeScript setup](../frontend-tooling.md#typescript) for migration details.

Add `.oxlintrc.json` to enable React checks alongside typed linting:

```json
{
  "$schema": "./node_modules/oxlint/configuration_schema.json",
  "plugins": ["typescript", "react"],
  "options": {
    "typeAware": true,
    "reportUnusedDisableDirectives": "warn"
  },
  "ignorePatterns": ["dist/**", "node_modules/**"],
  "rules": {
    "react/rules-of-hooks": "error",
    "react/exhaustive-deps": "warn"
  }
}
```

Use the package scripts below with this setup. For existing addons, compare lint
coverage before removing ESLint: this starter config does not reproduce the
host's entire lint policy. The host retains ESLint for TanStack Query, React
deprecation, and optional-chain checks; see
[retained lint rules](../frontend-tooling.md#linting). When keeping those
checks, run both linters in `lint`. Transfer existing formatting options and
ignores to `.oxfmtrc.json` before replacing Prettier; see
[Oxfmt's migration guide](https://oxc.rs/docs/guide/usage/formatter/migrate-from-prettier.html).

### Manual Testing

1. Start development server
2. Open Wealthfolio
3. Navigate to your addon
4. Test all features
5. Check console for errors

### Code Quality Commands

```bash
# Type checking
pnpm type-check

# Linting
pnpm lint

# Formatting
pnpm format
```

## Configuration Files

### Package.json Scripts

After opting into the recommended tooling, use:

```json
{
  "scripts": {
    "dev:server": "wealthfolio-addon dev",
    "build": "vite build",
    "type-check": "tsc --noEmit",
    "lint": "oxlint --type-aware src",
    "format": "oxfmt --write src",
    "format:check": "oxfmt --check src",
    "bundle": "pnpm build && zip -r addon.zip manifest.json dist/ assets/"
  }
}
```

### TypeScript Configuration

```json
{
  "compilerOptions": {
    "target": "ES2020",
    "lib": ["ES2020", "DOM", "DOM.Iterable"],
    "module": "ESNext",
    "skipLibCheck": true,
    "moduleResolution": "bundler",
    "types": ["node", "react", "react-dom"],
    "allowImportingTsExtensions": true,
    "resolveJsonModule": true,
    "isolatedModules": true,
    "noEmit": true,
    "jsx": "react-jsx",
    "strict": true,
    "noUnusedLocals": true,
    "noUnusedParameters": true,
    "noFallthroughCasesInSwitch": true
  },
  "include": ["src"],
  "references": [{ "path": "./tsconfig.node.json" }]
}
```

### Vite Build Configuration

```typescript
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";
import { defineConfig } from "vite";

// Host-provided dependencies are marked `external` so they are NOT bundled —
// the sandbox provides the real instances at runtime (one shared React module
// and one QueryClient scoped to this addon). Keep this list aligned with
// `hostDependencies` in manifest.json.
const hostProvidedDependencies = [
  "@tanstack/react-query",
  "@wealthfolio/addon-sdk",
  "@wealthfolio/addon-sdk/host-api",
  "@wealthfolio/addon-sdk/host-dependencies",
  "@wealthfolio/addon-sdk/manifest",
  "@wealthfolio/addon-sdk/permissions",
  "@wealthfolio/addon-sdk/types",
  "@wealthfolio/addon-sdk/utils",
  "@wealthfolio/ui",
  "@wealthfolio/ui/chart",
  "date-fns",
  "lucide-react",
  "react",
  "react-dom",
  "react-dom/client",
  "react/jsx-dev-runtime",
  "react/jsx-runtime",
  "recharts",
];

export default defineConfig({
  plugins: [react(), tailwindcss()],
  define: {
    "process.env.NODE_ENV": JSON.stringify("production"),
  },
  build: {
    target: ["chrome107", "edge107", "firefox104", "safari16"],
    lib: {
      entry: "src/addon.tsx",
      formats: ["es"],
      fileName: () => "addon.js",
    },
    outDir: "dist",
    minify: true,
    sourcemap: false,
    rollupOptions: {
      external: hostProvidedDependencies,
    },
  },
});
```

## Next Steps

You now understand:

- Project structure and development workflow
- Permission system and security model
- Hot reload development
- API integration for portfolio data
- UI integration with navigation

Continue with:

- [API Reference](/docs/addons/api-reference) - All available APIs
- [Examples](https://github.com/wealthfolio/wealthfolio-addons/tree/main/official) -
  Real addon implementations
