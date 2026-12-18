---
name: addon-development
description: >
  Build Wealthfolio addons with @wealthfolio/addon-sdk and
  @wealthfolio/addon-dev-tools. Use when scaffolding an addon, wiring manifest
  routes/permissions, running addon hot reload, or changing the addon SDK
  packages in this monorepo.
---

# Wealthfolio addon development

Wealthfolio ships a TypeScript addon SDK and CLI. Official docs live under
`docs/addons/` (`addon-getting-started.md`, `addon-api-reference.md`,
`addon-architecture.md`). The published packages are `@wealthfolio/addon-sdk`,
`@wealthfolio/addon-dev-tools`, and `@wealthfolio/ui`.

## Scaffold (from docs/addons/addon-getting-started.md)

Outside this monorepo (typical addon author workflow):

```bash
npx @wealthfolio/addon-dev-tools create hello-world-addon
cd hello-world-addon
pnpm install
```

From this monorepo checkout, the same CLI is available as:

```bash
pnpm addon:create hello-world-addon
```

(`package.json` maps `addon:create` to `packages/addon-dev-tools`
`cli.js create`.)

## Host in addon development mode

Desktop (recommended for live reload and brokered `ctx.api.network`):

```bash
VITE_ENABLE_ADDON_DEV_MODE=true pnpm tauri dev
```

Browser-only (no Tauri; brokered network requests unavailable until installed):

```bash
pnpm dev:addons
```

Dev-server `manifest.json` permissions and `network.allowedHosts` apply while
the dev runtime is active (debug builds). A failed activation drops that
authorization so an installed copy of the same addon can load again.

## Manifest and activation

- Declare pages in `manifest.json` under `contributes.routes` and sidebar
  entries under `contributes.links.sidebar`. Navigation is declarative so the
  host can show links without running the addon.
- Runtime `router.add({ id })` must use the same route `id` as the manifest.
- Root page URL is `/addons/<manifest-id>` (omit `path` for the root).
- Request only the permissions the addon needs; the host asks for user consent.

## Monorepo package work

| Package         | Path                       |
| --------------- | -------------------------- |
| SDK             | `packages/addon-sdk`       |
| Dev tools / CLI | `packages/addon-dev-tools` |
| Shared UI       | `packages/ui`              |

Root helpers: `pnpm addon:dev /absolute/path/to/addon` starts the
addon-dev-tools server (path required; without it the script looks for
`manifest.json` under `packages/addon-dev-tools` and exits). Prefer an absolute
path because the root script `cd`s into that package first. Alternatively, from
the addon directory run `pnpm dev:server` (maps to `wealthfolio-addon dev`).
`pnpm publish:sdk` / `publish:ui` / `publish:addon-dev-tools` publish the
packages (maintainers only). Addon sandbox E2E: `pnpm test:e2e:addon-sandbox`
(read the `run-e2e-tests` skill first).

Prefer `docs/addons/` and the package READMEs over inventing APIs. Example
addons live in the separate
[wealthfolio-addons](https://github.com/wealthfolio/wealthfolio-addons)
repository, not in this monorepo.
