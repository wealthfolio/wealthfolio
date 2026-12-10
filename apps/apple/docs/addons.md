# Add-ons in the native app

## Goal

The add-ons people already install on desktop and web install and run in the
native app unchanged: same store, same ZIP files, same SDK, same manifest, same
permission prompts, on iPhone, iPad and Mac. No new add-on format and no second
host implementation.

## How it works

The desktop app runs add-ons in a web view: the web app's add-on host code
(`apps/frontend/src/addons`) starts each add-on in an
`<iframe sandbox="allow-scripts">`, checks every call against its allowlist and
the add-on's declared permissions (`type-bridge.ts`), and answers through the
frontend adapters, which call `invoke(command, args)` into Tauri.

The native app runs **that same host code**, built from source and unedited:

```
add-on (sandboxed iframe, unchanged SDK)
  └─ postMessage RPC ─▶ host page = apps/frontend/src/addons, unchanged
                          allowlist + permission guard + host API + adapters
                          └─ invoke(command, args)
                               └─ shim (AddonHost/src/shims) ─▶ WebKit message handler
                                    └─ Swift relay (AddonHost.swift): main frame only
                                         └─ Rust: WealthfolioCore::invoke_host_command
                                              └─ core services (crates/core)
```

- **Host page** (`apps/apple/AddonHost`): a Vite build of the web's add-on host
  code in which Tauri's modules are swapped for small shims, the way the web
  build swaps the Tauri adapters for HTTP ones. `src/main.ts` only boots
  add-ons, reports their pages to the app, and shows the page the app asks for.
  `scripts/build-addon-host.sh` builds it, with the same sandbox runtime the
  desktop app ships, into `build/AddonHost` (bundled as a folder resource).
- **Relay** (`App/Addons/AddonHost.swift`): one `WKWebView` with a
  non-persistent data store loads the page from `wealthfolio-addons://app/` with
  the desktop window's content security policy minus its network origins.
  Messages are accepted only from the host page's own frame and origin; add-on
  iframes share the web view and can see the handler, so this check is what
  keeps them away from the core. Navigation outside the host page and new
  windows are refused. Swift interprets no command except the app-shell one
  Tauri also answers itself (`open_external_url`, after the host page asked the
  user).
- **Rust** (`crates/native-bridge/src/host_commands.rs`,
  `host_data_commands.rs`): answers the same command names, with the same
  argument names, results and error shapes as the Tauri commands, by calling the
  same core services. Commands this app cannot serve yet answer
  `not_implemented`, which the host code shows as "not available".
- **Package handling** is the shared `wealthfolio_core::addons::AddonService`,
  built in the native context as on desktop: store and ZIP installs, staging,
  `minWealthfolioVersion`, enabled state in `manifest.json`, the `addon_storage`
  table, add-on secrets (`addon:<id>:<key>` in the platform secret store), and
  the network broker (approved hosts only). Packages live in
  `<data dir>/addons`, the desktop layout.

## Screens

- **Settings → Add-ons**: installed add-ons (switch, update, view permissions,
  remove), the store, and install from a ZIP file, with the desktop's strings.
  Each change is the desktop screen's call, followed by a restart of add-ons.
- **Permission sheet** before every install, and from an installed add-on (where
  only network hosts change): the desktop dialog's categories, functions, access
  summary and network host approvals.
- **Add-on pages** appear in the More drawer (and the iPad/Mac More list) after
  the built-in destinations. Opening one moves the shared web view into the
  screen; between pages it is parked in the window so add-ons keep running.
- Toasts and the "open external page?" question are shown natively; theme,
  language and the portfolio/market events follow the app.

## Architecture impact

- **Changed:** the native bridge builds `AddonService` and `GoalService` and
  gains `invoke_host_command`; the native app gains the host page, relay and
  screens.
- **Unchanged:** `apps/frontend`, `apps/tauri`, `apps/server`; the add-on
  package format, store API, install verification, storage tables and paths, the
  network broker, the sandbox page and runtime; where permissions are checked
  (the host code's guard, as on desktop; Rust still enforces network hosts and
  secrets).
- **Validation:** Rust tests for the dispatcher (shapes, unknown command,
  missing argument, a write); a simulator run installing an add-on, opening its
  page and calling a data method.

## Known gaps

- Commands whose services the native context does not build yet (spending,
  contribution limits, allocation targets, imports, file dialogs and file drops)
  answer `not_implemented`. Goals answer the five commands the SDK uses (list,
  create, update, read and save funding); goal plans do not yet.
- Redirect flows (`startRedirectFlow`) need a deep link back into the app, which
  the native app does not register yet.
- Existing, not introduced here: store downloads are checked only against a
  SHA-256 from the same store response, and the desktop update card installs
  through staging without a "no new permissions" check.

## App Store

Add-on code runs only in WebKit and reaches only Wealthfolio's own data through
the host API, never device features, matching the published Tauri iOS app.
Guideline 4.7.2 is the line to hold: add-ons must not get native platform APIs.
