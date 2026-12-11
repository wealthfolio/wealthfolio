---
name: wealthfolio
description: >
  Develop and contribute to Wealthfolio, the local-first portfolio tracker
  (React, Tauri, Axum). Use when changing this monorepo, choosing where logic
  belongs, running setup or validation commands, or reviewing architecture
  boundaries. Prefer AGENTS.md in the repo root for the full working agreements.
---

# Wealthfolio development

Wealthfolio is a local-first finance app: React frontend, Tauri desktop/mobile
runtime, Axum web server, shared Rust crates, and TypeScript packages.

Start from the repository root. Use the Node version in `.node-version`, the
pnpm version in `package.json` (`packageManager`), and the Rust toolchain in
`rust-toolchain.toml`.

## Setup (verified against README / AGENTS.md)

```bash
pnpm install --frozen-lockfile
pnpm build:types
[ -f .env ] || cp .env.example .env
```

Desktop: `pnpm tauri dev` (persistent).

Web (see README **Web Mode** → Quick Start): create `.env.web` only when missing
(`[ -f .env.web ] || cp .env.web.example .env.web`). Set `WF_SECRET_KEY` (e.g.
`openssl rand -base64 32`) or `WF_SECRET_KEY_FILE` only when neither is already
set — changing an existing key makes encrypted secrets unreadable. Keep a local
listen address such as `WF_LISTEN_ADDR=127.0.0.1:8088` for local dev, then
`pnpm dev:web` (persistent).

Optional Connect setup: `docs/connect-source-builds.md`. Desktop development
uses a separate app identity (`apps/tauri/tauri.dev.conf.json`); set
`WF_DATA_DIR` in `.env` only when you need a non-default development profile
directory.

## Where code lives

| Area                     | Location                                                                    |
| ------------------------ | --------------------------------------------------------------------------- |
| Frontend                 | `apps/frontend/src/`                                                        |
| Shared TS packages       | `packages/` (`addon-sdk`, `addon-dev-tools`, `ui`)                          |
| Adapters                 | `apps/frontend/src/adapters/` (`shared/`, `tauri/`, `web/`)                 |
| Tauri commands           | `apps/tauri/src/commands/` (keep thin)                                      |
| Axum handlers            | `apps/server/src/api/` (keep thin)                                          |
| Business logic           | owning Rust crate; core services in `crates/core/`                          |
| Persistence / migrations | `crates/storage-sqlite/` (add new migrations; never edit shipped ones)      |
| Portfolio engine         | `crates/portfolio-engine/` (facts from `crates/core`, not duplicated rules) |
| Agent tool catalog / MCP | `crates/agent-tools/`, `crates/wealthfolio-mcp/`                            |

Frontend calls go through `@/adapters`. `BUILD_TARGET` selects Tauri vs web at
build time. Trace both runtimes when adding a backend call: adapter export,
Tauri registration in `apps/tauri/src/lib.rs`, web mapping in
`apps/frontend/src/adapters/web/core.ts`, and the Axum route. Use
`apps/frontend/src/adapters/shared/accounts.ts` as the shared-call example and
`apps/frontend/src/adapters/adapter-command-parity.test.ts` for wiring checks.

## Commands (from package.json / AGENTS.md)

| Task                     | Command                                                                        |
| ------------------------ | ------------------------------------------------------------------------------ |
| TS format + lint + types | `pnpm check` (no tests/builds/Rust)                                            |
| Type-check               | `pnpm type-check`                                                              |
| Web build                | `pnpm build`                                                                   |
| Tauri frontend build     | `pnpm build:tauri`                                                             |
| Frontend unit tests      | `pnpm --filter frontend exec vitest run`                                       |
| Script tests             | `pnpm test:scripts`                                                            |
| Focused Rust tests       | `cargo test --locked -p <crate> <filter>`                                      |
| Runtime compile check    | `cargo check --locked -p wealthfolio-app -p wealthfolio-server`                |
| Rust fmt check           | `cargo fmt --all -- --check`                                                   |
| Clippy (one crate)       | `cargo clippy --locked -p <crate> --all-targets --all-features -- -D warnings` |
| i18n                     | `pnpm --filter frontend i18n:check`                                            |

Do not invent scripts. If a command is not listed here or in `package.json` /
`AGENTS.md`, check those files before running it.

## Validation by change

- Docs-only: verify paths/commands; app builds unnecessary.
- Frontend / shared TS: focused Vitest, then `pnpm check` / `pnpm type-check`.
  Adapter or shared-package wiring that hits both bundles: also `pnpm build` and
  `pnpm build:tauri`.
- Adapter/API wiring: also
  `pnpm --filter frontend exec vitest run src/adapters/adapter-command-parity.test.ts`.
- Rust: focused crate tests, fmt, Clippy; compile both runtimes when shared
  backend changes.
- UI copy: update every supported locale, then `i18n:check`.
- E2E: read the `run-e2e-tests` skill and `e2e/README.md` before any Playwright
  command. Never treat a running dev server as a completed build check.

Report checks that were blocked or not run. Prefer the smallest readable change;
match existing style; do not refactor unrelated code.

## Branches and CLA

Name branches `fix/…`, `feat/…`, or `chore/…` plus a short slug. Submitting a PR
agrees to `CLA.md`; nothing separate to sign.

## Related skills

- `run-e2e-tests` — Playwright setup and runners
- `addon-development` — `@wealthfolio/addon-sdk` and addon-dev-tools
- `mcp-agent-access` — connect external agents to the portfolio MCP server
