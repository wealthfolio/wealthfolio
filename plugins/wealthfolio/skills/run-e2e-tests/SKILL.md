---
name: run-e2e-tests
description: >
  How to run Wealthfolio E2E tests correctly. Use this skill whenever you are
  about to run, execute, or trigger Playwright E2E tests — including running a
  single spec file, the full test suite, or checking whether E2E tests pass.
  Also use it when setting up the environment for E2E tests or troubleshooting
  E2E test failures. Do NOT skip this skill just because the task seems simple —
  the environment setup is mandatory and skipping it leads to silent failures.
---

# Running Wealthfolio E2E Tests

Read `e2e/README.md` and follow its instructions **exactly and in order** before
running any E2E test command. Do not skip any step.

## Quick facts (verified against e2e/README.md and package.json)

- Tests use Playwright against the **web app**, not the Tauri desktop app.
- The automated runner builds the web app (`pnpm build:types`, then `pnpm build`
  with `VITE_E2E=true`) and the Rust server, then starts one server per worker.
- Full suite:

```bash
pnpm test:e2e
```

- Focused specs (same runner; Playwright args pass through):

```bash
pnpm test:e2e e2e/24-loan-editing.spec.ts
```

- Workers: `pnpm test:e2e --workers 2` or `WF_E2E_WORKERS=2 pnpm test:e2e`
  (default 4). Use fewer on small machines.
- Other suite scripts from `package.json` (only when the change needs them):
  - `pnpm test:e2e:net-worth`
  - `pnpm test:e2e:addon-sandbox`
  - `pnpm test:e2e:design-system`
  - `pnpm test:e2e:ui`

Manual debugging (separate from the automated runner) is documented in
`e2e/README.md` under “Manual — specific tests or debugging”: prepare a fresh
database, start the web stack, then run Playwright against that server. Prefer
the automated `pnpm test:e2e …` path unless you are iterating on setup itself.

Do not invent alternate E2E entrypoints. If a command is not in `package.json`
or `e2e/README.md`, do not run it.
