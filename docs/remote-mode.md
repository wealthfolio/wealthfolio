# Remote Mode (prototype)

Remote Mode runs the **web build of the frontend inside the Tauri shell**
(mobile app) and points it at a self-hosted Wealthfolio server, so the phone
app sees the same data as the server. It is the smallest shippable version of
the design in the linked issue: no local SQLite, no local profiles, no
device-sync enrollment — every read/write goes to the server DB over
`/api/v1`, exactly like the PWA.

This is **not** PR #1399. #1399 redirected the Wealthfolio Connect client
(`api.wealthfolio.app`, Supabase JWT, `/sync/brokerage/*`) at a self-hosted
server, which does not implement those endpoints and uses different auth.
Remote Mode reuses the web adapter instead and never touches Connect auth.

## How it is built

```sh
# 1. Web frontend (BUILD_TARGET=web), output to dist/
pnpm --filter frontend build

# 2. Tauri shell around that dist/ — WITHOUT the normal beforeBuildCommand,
#    which would rebuild the frontend with BUILD_TARGET=tauri and overwrite it.
pnpm tauri build --config apps/tauri/tauri.remote.conf.json
```

Notes:

- `pnpm --filter frontend build:tauri` always builds with
  `BUILD_TARGET=tauri` (the script hardcodes it), so it cannot produce this
  bundle. `pnpm build:tauri` with `BUILD_TARGET=web` in the environment does
  not work either — `cross-env BUILD_TARGET=tauri` inside the script wins.
- `apps/tauri/tauri.remote.conf.json` clears `build.beforeBuildCommand`
  and widens the static `connect-src` to `http:`/`https:` (the server
  origin is user-configured and unknown at build time); everything else
  merges from `tauri.conf.json` (the same `--config` merge the dev config
  already uses). Confirmed on a real `tauri build --debug` run
  (2026-12-01, Linux): an empty `beforeBuildCommand` disables the hook —
  the build went straight to `cargo`, printed no hook invocation and no
  `vite`/`tsc` output, and the prebuilt web `dist/` was byte-identical
  afterwards (4,371 files, same hashes). The build itself did not finish
  on that box (missing `gdk-3.0.pc` — the Linux GTK dev packages are not
  installed there), which is unrelated to the hook: the hook runs before
  `cargo`, so a rebuild would have shown up in `dist/` first.
- The mobile shell is the target (Android/iOS). A desktop Tauri shell with
  this bundle also works, but the gate only needs the phone case.

## What Tauri provides

- **Secure storage.** The mode choice and server origin are stored in the OS
  keychain / credential manager / Android keystore via three new commands
  (`get/set/clear_remote_mode_config`, `apps/tauri/src/commands/remote_mode.rs`)
  backed by the existing `SecretStore` (`crates/core/src/secrets/mod.rs`,
  key `remote_mode_config_v1`). It is app-level, not profile-scoped: the
  existing `set_secret` command needs a profile, and no profile exists yet
  at first run. Nothing is stored in Settings/SQLite or in a plaintext file.
- **Deep links, haptics, share.** Unchanged from the Tauri shell; the web
  build already uses the Tauri plugins for these where it can.
- **The WebView itself.** Cookies set by the server (`fetch` with
  `credentials: "include"`) live in the WebView's cookie jar, which is what
  keeps the session across launches.
- **Content-Security-Policy.** The base build's static CSP allows only the
  Wealthfolio origins for `connect-src`. The Remote Mode build has to
  widen it to any `http:`/`https:` origin because the server origin is
  user-configured and unknown at build time — so the gate narrows it back
  at runtime: once the configured origin is known it installs a `<meta>`
  CSP restricting `connect-src` to that exact origin (plus the static
  origins) before any API fetch runs (`features/remote-mode/remote-csp.ts`).
  Policies intersect, so the effective policy is the narrow one. Limit:
  the meta only governs fetches after it is installed, so a script that
  runs before the gate is not contained by it; this is a second layer, not
  the whole defence.

## First-run flow

1. Before any profile/settings load, the gate (`RemoteModeGate` in `App`)
   shows Local vs Remote — only in a web build inside the Tauri shell.
2. Remote: enter the server address. It is normalized to a bare origin
   (`https://host[:port]`, `https://` assumed) and validated with
   `GET {base}/api/v1/healthz` then `GET {base}/api/v1/auth/status`.
   Anything that does not answer with the Wealthfolio auth shape is
   rejected. `https` is required except loopback/LAN
   (`127.0.0.0/8`, `::1`, `10/8`, `172.16/12`, `192.168/16`), which needs
   an explicit "not encrypted" confirm; plain `http` to a public host is
   refused outright.
3. Sign-in reuses the normal web login: password via
   `POST {base}/api/v1/auth/login`, or OIDC via
   `{base}/api/v1/auth/oidc/login?token_session=1`. No Connect/Supabase auth anywhere.
   For OIDC the server's callback redirects the shell to its deep link
   (`wealthfolio://oidc-callback?code=...`) with a one-time code; the app
   exchanges the code for the Bearer <redacted> (`POST /api/v1/auth/oidc/code`) and
   stores it in the secure store, then reloads. The cookie is still set for
   the server origin as well, so a plain browser landing there keeps working.
4. The URL + mode are stored in the secure store; the web adapter resolves
   every `/api/v1/...` call against the origin from then on
   (`adapters/web/remote-base-url.ts`).

Settings → Remote server shows the current mode/URL and disconnects
(clears the secure store, back to the mode-choice screen). Switching servers
goes through the same disconnect; the new address is re-validated first.

## What is stubbed / disabled in Remote Mode

- **Connect login and device-sync enrollment:** hidden (nav, `/connect`,
  Settings → Connect). Broker sync still runs — server-side, against the
  server's own stored Connect session. The phone never signs in to Connect.
- **Auto-update UI:** hidden (the startup check and the About-page button).
  The server's update check is not this app's update, and the shell cannot
  install it.
- **Database restore from a backup file:** unavailable in the web adapter
  already ("only available in the native app") — unchanged. Server-side
  backup create/list/delete/download/export keep working; they are server
  endpoints (`web/settings.ts`).
- **MCP server controls:** the desktop embedded server never renders in a
  web build. The server-backed Agent Access page (PATs, audit log, server
  MCP status) is unchanged — it already routes to server equivalents.
- **FIRE planner:** unchanged — the web adapter already routes it to the
  server's `/goals/retirement/*` endpoints.
- **Offline:** online-only. No queued writes, no cached reads in v1; a
  failed request surfaces the normal connection error.

## Server requirements (deployment, not code)

- `WF_CORS_ALLOW_ORIGINS` must allowlist the Tauri WebView origin
  (`tauri://localhost` on desktop, `https://tauri.localhost` on mobile).
  `*` is rejected when auth is enabled, so this is explicit per install.
- The session cookie must be sent cross-origin: the frontend uses
  `credentials: "include"` whenever a remote origin is set.
- OIDC login navigates the WebView to the IdP and the server's callback
  returns the shell to its deep link (`wealthfolio://oidc-callback`) with a
  one-time code, which the app exchanges for the Bearer <redacted> (see
  `features/remote-mode/oidc-return.ts`); the token is stored in the secure
  store. Plain browsers (no `token_session`) still land back on the server
  origin (`/`) with the cookie session. Password login stays entirely
  inside the bundle.

## What is NOT in this prototype

- No runtime adapter switch (Local ↔ Remote is a first-run choice, changed
  only by disconnecting in Settings; no migration or merge, ever).
- No `Settings.serverUrl`, no `CONNECT_API_URL` / `WEALTHFOLIO_SERVER_URL`
  redirect, no local-DB sync/merge layer.
- No translations yet: new strings use `t(..., { defaultValue: "…" })`
  under `settings:remoteMode.*` so English works now and `i18n:extract`
  can pick them up for the other locales.
- No verification against a live server in this change (no network calls to
  the live Pi were made). End-to-end proof against a throwaway server is
  the verifier's job, including the CORS/cookie behaviour above and the
  OIDC return path.
