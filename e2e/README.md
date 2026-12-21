# E2E Tests

Wealthfolio E2E tests use [Playwright](https://playwright.dev/) and run against
the **web app** (not the Tauri desktop app). The frontend and Rust backend run
against a fresh SQLite database. The automated runner uses synthetic market-data
fixtures; application APIs and persistence are not mocked.

---

## Prerequisites

- `pnpm` installed
- Rust toolchain installed (for the backend server)
- Chrome installed (Playwright uses the system Chrome)

---

## Running E2E Tests

### Automated — full suite

The easiest way to run the entire suite. Handles everything automatically:
prepares a fresh data directory, builds the web app (`pnpm build:types`, then
`pnpm build` with `VITE_E2E=true`) and the server, starts one server per
Playwright worker, runs Playwright, and shuts everything down. `.env.web` is
created from `.env.web.example` when missing.

- **Built app, not the Vite dev server.** Each server serves the build and the
  API on one port. Each test opens a fresh browser, and a cold dev-server load
  fetches about 1,400 modules; on seven specs the build cut the run from 416 s
  to 293 s. `VITE_E2E=true` keeps the `?dir=` and `?swipe=` test switches, which
  other production builds strip. Specs can't import `/src/...` modules in the
  page.
- **One server and database per worker.** `WF_E2E_WORKERS` (default 4) servers
  listen on consecutive ports from 8088 (`WF_E2E_BACKEND_URL` moves the first),
  each with its own folder under the data directory. A worker uses the server at
  its parallel index (`WF_E2E_WORKER_URLS`, read by `e2e/helpers.ts`).
- **Onboarding first.** `01-happy-path` (project `onboarding`) runs alone on the
  first server while it is new; the runner onboards the others through the API.
  Every other spec (project `chromium`) starts on an onboarded database that
  earlier specs on the same worker have used: create preconditions through the
  API (`e2e/api.ts`), name records uniquely, assert only on your own records,
  and put back app-wide settings you change.

```bash
pnpm test:e2e
```

Options (combine as needed; Playwright arguments such as spec paths or
`--headed` pass through):

| To                                             | Run                                                                           |
| ---------------------------------------------- | ----------------------------------------------------------------------------- |
| Use fewer or more parallel workers (default 4) | `pnpm test:e2e --workers 2` or `WF_E2E_WORKERS=2 pnpm test:e2e`               |
| Run one at a time, as before                   | `pnpm test:e2e --workers 1`                                                   |
| Run some specs                                 | `pnpm test:e2e e2e/24-loan-editing.spec.ts e2e/25-loan-payments.spec.ts`      |
| Watch the browser                              | `pnpm test:e2e --headed e2e/02-activities.spec.ts`                            |
| Move the servers off busy ports                | `WF_E2E_BACKEND_URL=http://localhost:8200 pnpm test:e2e` (uses 8200, 8201, …) |

Each worker costs a server, a browser and their recalculations. Four suits a
12-core machine; on a smaller or busier one, use 2-3: specs that check timing,
scroll or focus start failing under load before the run gets faster. `--workers`
also sets how many servers start, so the two always match; it takes a whole
number (not Playwright's percentages).

The runner first checks that the given specs or `--grep` match at least one
test, then runs `01-happy-path` and the other specs as two Playwright runs. Each
keeps its results and HTML report in its own folder: `test-results/onboarding`
and `playwright-report/onboarding`, `test-results/app` and
`playwright-report/app`.

On POSIX, the main and add-on sandbox runners start each server in its own
process group. Cleanup signals the group even if the launcher has exited and
waits for the launcher if it is still running. A runner killed with `SIGKILL`
leaves its detached server groups running. On Windows, cleanup signals and waits
for the direct child.

The runner replaces supported market-data providers with fixtures and disables
other providers. Treasury fixtures supply security terms and yield curves to the
real Treasury parser and calculator. See
[the fixture contract](fixtures/quotes/README.md).

Run the regular bond regression with the same setup:

```bash
pnpm test:e2e e2e/22-bond-fixtures.spec.ts
```

To open the Playwright UI instead:

```bash
pnpm test:e2e:ui
```

---

### Manual — specific tests or debugging

Use this when you want to run a subset of tests or iterate quickly without
restarting the server on every run.

#### Step 1 — Prepare a fresh database

If your shell exports an empty `WF_SECRET_KEY_FILE`, unset it first: the script
and `dev:web` both prefer shell values over `.env.web`, so the empty value hides
a key file set there and the script replaces it with a throwaway key.

```bash
node scripts/prep-e2e.mjs
```

This creates `.env.web` from `.env.web.example` if needed, then a unique
timestamped data directory (e.g. `db/app-testing-20260411T120000Z-XXXXXX/`), and
writes its database, vault, and addon paths to `.env.web`. When neither
`WF_SECRET_KEY` nor `WF_SECRET_KEY_FILE` is set, it also writes a throwaway
server key to `secret.key` in that directory and points `WF_SECRET_KEY_FILE` at
it; a key you set yourself is kept. The profile registry and profile databases
stay in that directory too. **Run this every time** before starting the server —
changing only the database filename would reuse the previous installation's
profiles. The script also deletes `db/app-testing-*` directories from runs more
than three days old that no server has open; copy one elsewhere to keep it.

#### Step 2 — Start the web app

**Option A — watch the terminal output directly:**

```bash
WEALTHFOLIO_E2E=1 WEALTHFOLIO_FIXTURE_DIR="$PWD/e2e/fixtures/quotes" pnpm run dev:web
```

Leave those fixture variables unset only when running the opt-in live-provider
spec.

Wait until you see Vite's "ready in Xms" and the Rust server binding messages,
then move on to Step 3 in a separate terminal.

**Option B — redirect output to a log file and use the wait script:**

```bash
WEALTHFOLIO_E2E=1 WEALTHFOLIO_FIXTURE_DIR="$PWD/e2e/fixtures/quotes" pnpm run dev:web > /tmp/wealthfolio-dev2.log 2>&1 &
./scripts/wait-for-both-servers-to-be-ready.sh
```

`wait-for-both-servers-to-be-ready.sh` polls Vite and the Axum server's
`/api/v1/healthz` on port 8088 until both answer, then prints the last few lines
of the log file. It exits with status 1 if they still don't answer after 60
attempts with a 2-second pause after each (`-m` and `-i` change these), for
example while `cargo` is still compiling the server; run it again to keep
waiting.

> **If the web app is already running:** Stop it first (Ctrl+C), then re-run
> `prep-e2e.mjs` and restart. The running instance is using a stale database —
> tests assume an empty DB and will silently skip asset creation if data already
> exists, causing failures for unrelated reasons.

#### Step 3 — Run specific tests

```bash
# Run a specific spec file
npx playwright test e2e/10-symbol-mapping-validation.spec.ts

# Run with browser visible (useful for debugging)
npx playwright test e2e/10-symbol-mapping-validation.spec.ts --headed

# Run and open the HTML report afterwards
npx playwright test e2e/10-symbol-mapping-validation.spec.ts && npx playwright show-report
```

For the whole suite, use `pnpm test:e2e`: it runs `01-happy-path` first, on a
new installation, then the rest in parallel. A plain `npx playwright test` runs
everything on this one server, one test at a time, with `01-happy-path` not
necessarily first.

---

## Writing a spec

A spec runs on its worker's database after other specs, in no fixed order, and
other workers run at the same time on their own databases.

- **Import `test` and `expect` from `./fixtures`**, not `@playwright/test`. Its
  crash guard fails a test when a page it drives crashes: an uncaught error, or
  a render error the page error boundary caught ("Something went wrong"). It
  covers the test's `page` and pages from `browser.newPage()`. A crash is an app
  bug to fix, not one to silence.
- **Click only through what the spec tests.** Create preconditions (accounts,
  activities, assets, settings) with `e2e/api.ts`; keep the UI for the flow
  under test.
- **Use names unique to the run** (`uniqueName`) and **assert only on your own
  records**: filter by your account or ids, never the first row, whole-database
  totals, or "the only account".
- **Put back app-wide settings you change** (language, region, base currency,
  text size, providers, Spending accounts) in `finally`/`afterEach`;
  `updateSettings` and `useSpendingAccounts` return the previous values.
- **No `/src/...` imports in `page.evaluate`**: the build doesn't serve them.
  Use the API from the test instead. `?dir=rtl` and `?swipe=app` still work.
- **Wait on state, not time**: after closing a picker or menu, wait until it is
  gone before opening the next; the build is faster than the dev server.
- **Phone specs use `e2e/phone.ts`**: `test.use(PHONE)` gives the 390×844
  screen, touch input and iPhone user agent the phone layout needs (Chrome
  only). `addActivityOnPhone` saves an activity through the step form (type
  card, Next, details, Add Activity) and returns what the server saved; its
  parts (`openPhoneActivityForm`, `choosePhoneActivityType`,
  `fillPhoneActivityDetails`, `savePhoneActivity`) drive one step at a time.
  `tabBar` finds the tab bar, and `tapBack` taps the top screen's Back.

## Important rules

- **Always run `prep-e2e.mjs` before starting the server.** Tests assume an
  empty database. If you run against an existing database, setup steps may
  silently skip asset creation and tests may fail for unrelated reasons.
- **Do not run E2E tests against the Tauri desktop app.** The manual flow's
  tests default to `http://localhost:1420` (`WF_E2E_BASE_URL` changes it);
  `pnpm test:e2e` uses its own servers from port 8088 (`WF_E2E_BACKEND_URL`
  moves them).
- **Do not run E2E tests while the Tauri dev server (`pnpm tauri dev`) is
  running** on the same ports — they conflict.
- Tests in one file run in order; files run in parallel only through
  `pnpm test:e2e`, which gives each worker its own server and database. Don't
  raise `--workers` against a single server.

---

## Test files

| File                                   | What it tests                                                                                                               |
| -------------------------------------- | --------------------------------------------------------------------------------------------------------------------------- |
| `health-activity-reasons.spec.ts`      | Persisted engine activity reasons rendered in French on desktop and Arabic on mobile, with RTL and overflow checks          |
| `page-sweep.spec.ts`                   | No crash, leftover skeletons or content past the sides on any page: normal, slow API, RTL, phone                            |
| `01-happy-path.spec.ts`                | Onboarding, accounts, deposits, trades                                                                                      |
| `02-activities.spec.ts`                | All activity types                                                                                                          |
| `03-fx-cash-balance.spec.ts`           | FX cash balances                                                                                                            |
| `04-csv-import.spec.ts`                | CSV activity import                                                                                                         |
| `05-form-validation.spec.ts`           | Form field validation errors                                                                                                |
| `06-activity-data-grid.spec.ts`        | Activity data grid interactions                                                                                             |
| `07-asset-creation.spec.ts`            | Manual asset creation and editing                                                                                           |
| `08-holdings-and-performance.spec.ts`  | Holdings and performance views                                                                                              |
| `09-bulk-holdings.spec.ts`             | Bulk holdings CSV import                                                                                                    |
| `10-symbol-mapping-validation.spec.ts` | Symbol mapping real-time validation (Yahoo Finance, Börse Frankfurt)                                                        |
| `13-multi-exchange-import.spec.ts`     | Multi-exchange CSV import: XETRA/LSE/TSX/NASDAQ resolution, region & instrument-type classification (issue #855)            |
| `16-final-cash-policy.spec.ts`         | Final-cash writer policy through CSV import: persisted amounts + review flags per policy row, fixture-computed ledger total |
| `20-asset-exchange-edit.spec.ts`       | Asset exchange edits: unchanged keys, duplicate-identity errors, and ISO-only venues                                        |
| `21-bond-live.spec.ts`                 | Opt-in real-provider bond checks; requires `WF_BOND_LIVE_E2E=1` and a server started without fixture mode                   |
| `22-bond-fixtures.spec.ts`             | UI bond creation/buy, CUSIP/ISIN reuse, provider terms, numerical Treasury prices, holdings valuation, and type filters     |
| `23-loan-lifecycle.spec.ts`            | Shared loan fixture lifecycle, net-worth consistency, loan creation, and asset-type presentation                            |
| `24-loan-editing.spec.ts`              | Loan event management, form validation, interest conventions, balance edits, and recalculation                              |
| `25-loan-payments.spec.ts`             | Loan payments from a cash account: Paid from, linking from Spending and the loan, suggestions, extra repayments, unlinking  |
| `26-cost-basis-transfer.spec.ts`       | A transfer between accounts on different cost basis methods; switching the sender's method recalculates the receiver        |
| `27-cost-basis-methods.spec.ts`        | Switching an account between FIFO, LIFO, HIFO and WAC in the account form, and the book cost each leaves                    |
| `29-asset-mobile-scroll.spec.ts`       | Mobile asset section switching preserves page scroll while neighboring virtualized activity lists mount                     |
| `30-activity-scroll.spec.ts`           | Desktop asset/account activity tabs preserve page scroll; Spending selection and mobile tab switching preserve scroll       |
| `30-activity-sticky-header.spec.ts`    | Activity tables pin their column header below the page header when they fit, and scroll sideways when they don't            |
| `31-manual-liability.spec.ts`          | Manual loan origination, balance correction/deletion, principal fallback, and net-worth consistency                         |
| `33-metric-tile-mobile-tap.spec.ts`    | On a phone, tapping a return tile's animated value opens its explanation                                                    |
| `31-formatting-regions.spec.ts`        | Austria, Romania, and Bulgaria formatting selections persist after saving and reloading settings                            |
| `33-cash-balance-edit.spec.ts`         | Desktop/mobile cash adjustments persist the selected currency's native delta without changing other currencies              |
| `34-activity-column-widths.spec.ts`    | The activity table's column widths stay the same while scrolling brings rows with wider values into view                    |
| `35-holdings-sticky-header.spec.ts`    | Holdings, account Holdings tab, Securities: header stays pinned as rows scroll, in short windows and on Shift+Tab (#2125)   |
| `36-phone-taps-and-swipes.spec.ts`     | Phone: Spending's Next doesn't save, Performance's Plus stays on screen, swipes scroll period rows                          |
| `38-account-section-scroll.spec.ts`    | Phone, in WebKit: switching an account between Holdings and Activities keeps the page's scroll position                     |
| `48-account-gain-row.spec.ts`          | The account's gain row keeps its height while the gain loads and when balances are hidden (#2438)                           |
| `34-import-mapping-sticky.spec.ts`     | CSV import Mapping step: the Activity Preview's header row and # column stay pinned as it scrolls (#2010)                   |
| `33-import-mapping-layout.spec.ts`     | CSV import Mapping step: both previews fit the step area; on a phone, the step's blocks keep their height (#2002)           |
| `39-text-size.spec.ts`                 | Appearance's text size saves, scales the root font size, and is applied by index.html before the app loads (#1734)          |
| `37-import-skip-rows.spec.ts`          | CSV import Mapping step: skipping a row with an unmapped symbol lets the other rows import (#2262)                          |
| `43-phone-dashboard-wash.spec.ts`      | Phone: each dashboard tab's coloured wash reaches the bottom of the screen, scrolled to the end or shorter than the screen  |
| `44-performance-date-range.spec.ts`    | ALL calendar inception, mobile Done/Clear persistence and unbounded requests, on desktop/phone in LTR and RTL               |
| `45-moex-provider.spec.ts`             | MOEX fixtures, provider icon, symbol guidance in LTR/RTL, and disabling the provider                                        |
| `46-phone-tab-links.spec.ts`           | Phone: links to the dashboard's and Insights' Spending tab open it, though the tab joins the page after settings load       |
| `47-currency-picker-scroll.spec.ts`    | Desktop currency pickers (base currency, exchange rate From/To) scroll in one area, not two nested ones (#2450)             |
| `51-phone-happy-path.spec.ts`          | Phone: tab bar, account, holding, activity edit, Dashboard/Insights, goal, expense, settings                                |
| `52-phone-activity-entry.spec.ts`      | Phone: each activity type saved through the step form and read back from the API                                            |
| `53-phone-validation.spec.ts`          | Phone: activity form errors stay on screen; amounts typed with a decimal comma save their value                             |

---

## CI coverage and local gates

The PR workflow keeps formatting, lint, type checks, unit tests, and the
frontend build automatic for frontend changes. It installs browsers and runs
`pnpm test:e2e:addon-sandbox` only for changes to the addon runtime or its
shared inputs: UI/SDK/dev-tool packages, styles/localization, browser tests,
build configuration/scripts, dependencies, and CI workflows/helpers. The
[`addon_sandbox` classifier](../.github/scripts/ci_changes.py) defines the exact
paths. Both installation and test execution use that filter, so unrelated page
and documentation changes do not install browsers. The sandbox suite still runs
in Chromium, Firefox, and WebKit and blocks the PR if it fails when requested.

The standalone net-worth suite is a local gate for relevant layout changes,
including RTL; it is not run in PR checks. It starts its own Vite harness and
does not need the Rust backend or a seeded database:

```bash
pnpm build:types
pnpm exec playwright install chromium
pnpm test:e2e:net-worth
```

The standalone addon sandbox runner also needs no Rust backend or database. To
run it locally, install its browsers, then let the runner build the frontend and
start its preview server:

```bash
pnpm exec playwright install --with-deps chromium firefox webkit
pnpm test:e2e:addon-sandbox
```

The top-level application specs do not run in CI. That suite needs a built Rust
backend and one server and database per worker (`scripts/run-e2e.mjs`).

Standing that up is its own change — it should add the whole suite as one job,
not smuggle individual specs in. Until then these specs are a local gate only:
run `pnpm test:e2e` before merging anything that touches activities, import, or
holdings.

---

## Debugging a failing test

```bash
# Run with Playwright inspector (step through actions)
npx playwright test e2e/<spec>.spec.ts --debug

# Show the last HTML report (pnpm test:e2e writes playwright-report/app and
# playwright-report/onboarding; pass the folder)
npx playwright show-report playwright-report/app

# Open the trace kept for a failed test (playwright.config.ts: trace: "retain-on-failure";
# under test-results/app/ or test-results/onboarding/ after pnpm test:e2e)
npx playwright show-trace test-results/<test-folder>/trace.zip
```

## Profile startup and switching

The isolated profile suite uses a disposable installation directory, a generated
server secret, and the production web build. It starts its own server and does
not run `prep-e2e.mjs` or rewrite `.env.web`.

Run from the repository root:

```bash
cargo build -p wealthfolio-server
pnpm build
pnpm exec playwright test --config playwright.profiles.config.ts
```

Rebuild for web if the last frontend build targeted Tauri. Chrome must be
installed and port 18388 available. The suite exercises profile switching,
appearance, shared-browser tab routing, and mobile navigation. Native privacy
covers, OS lifecycle events, and native OAuth require device testing.

See the
[profile architecture](../docs/architecture/multi-profile-and-app-lock.md) for
access boundaries and additional release verification requirements.

## UI primitive guardrails (on demand)

`e2e/design-system/` checks the `@wealthfolio/ui` primitives on a synthetic
gallery (`apps/frontend/e2e/design-system/`): screenshots of every component and
open overlay (light and dark, 390 and 1440 px), overlay and keyboard behaviour,
and an axe WCAG 2.1 A/AA scan. It runs in Chromium and WebKit, only when asked;
it is not part of CI.

Screenshots and accessibility results compare against a baseline recorded on the
same machine from the code before a change, kept in `.local/design-system/`
(never committed, so baselines never cross platforms):

```bash
git switch main
pnpm test:e2e:design-system:baseline   # record the "before" state
git switch <your-branch>
pnpm test:e2e:design-system            # compare; differences fail with a diff
```

The accessibility scan records which rules fail on how many elements, because
the primitives do not pass cleanly yet: in WebKit it counts the focus guards
Base UI keeps around open popups, which Safari exposes as buttons without a
name.

Right-to-left runs through the development-only `?dir=rtl` override, since no
shipped language is right-to-left yet: `visual.spec.ts` shoots every gallery and
overlay state again with an `-rtl` suffix, and `rtl.spec.ts` checks the mirrored
arrows, popup and sheet sides, and a live switch between directions.
`pnpm ui:design-ratchet` also counts physical left/right classes (`ml-2`,
`text-left`, `left-0`, `border-r`, `rounded-l-md`), so a new one fails in favour
of its logical form; classes under `ltr:`/`rtl:` or a physical side variant, and
centring with `left-1/2 -translate-x-1/2`, are not counted.

`colors.spec.ts` is the colour contract: every role a theme defines, text pairs
at 4.5:1 and the focus ring at 3:1, in light and dark. Callouts, banners and
pills on a status use its subtle surface (`bg-warning-subtle`,
`text-warning-subtle-foreground`, `border-warning-subtle-border`): status text
on a tint of its own colour (`text-warning` on `bg-warning/10`) can't reach
4.5:1. `Alert`'s status variants show that surface as glass (60% fill, a
hairline and `--surface-highlight` along the top), also checked at 4.5:1.

Each test is retried once in a fresh browser: late in a long run WebKit
sometimes stalls a page load without sending a request. Playwright reports a
test that only passes on retry as flaky; a real difference fails both attempts.

`pnpm ui:design-ratchet` counts, per file, font sizes off the type scale
(`text-[11px]`; the scale is `text-2xs` to `text-3xl` in `globals.css`), other
hard-coded px sizes in class names (`w-[300px]`; borders, rings, shadows and
offsets up to 4 px stay in px), and raw colours that bypass the theme's roles
(`text-amber-600`, hex literals, `rgb()`/`hsl()` values) or tint a status colour
(`bg-warning/10`), and fails when a file gains one. Sizes in rem follow the root
font size, which the Text size setting will change. Run it with `--update` after
removing some. A moved or renamed file keeps its recorded counts: a path that
left the tree hands them to new paths. It runs in the PR checks as the "Design
ratchet" job.
