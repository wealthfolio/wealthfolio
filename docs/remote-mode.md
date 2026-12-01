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
  enables the Rust `remote-mode` feature to skip local profile startup,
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
- **Session storage.** The shell stores the server-issued Bearer token in the
  native secure store with the origin that issued it. Switching servers clears
  the saved session. Builds upgrading from the prototype require sign-in again
  because older saved tokens lack an origin.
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

1. Enter the server address. The shell normalizes it to a bare origin
   (`https://host[:port]`) and checks `GET /api/v1/healthz` and
   `GET /api/v1/auth/status`. The server must offer password or OIDC sign-in.
   Plain HTTP is accepted only for loopback or private LAN addresses after
   confirmation.
2. Sign in with the server password or select single sign-on. SSO opens the
   system browser while the app waits for a deep link. The server returns a
   one-time code bound to a challenge from that sign-in attempt. The app
   redeems the code with its verifier and stores the Bearer token.
3. **Change server** on the sign-in or connection screen clears the saved
   server and session. Settings → Remote server → Disconnect does the same.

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

- Set `WF_CORS_ALLOW_ORIGINS` to the exact origin the shell sends.
  The default is `http://tauri.localhost` on Android and Windows, and
  `tauri://localhost` on iOS, macOS, and Linux. If your build overrides
  the WebView scheme, allowlist the actual Origin header.
- Enable password or OIDC authentication. Profile admission for an
  unauthenticated server requires a same-site browser cookie.
- For OIDC, use the server's normal IdP callback URL. The server returns
  Remote Mode sign-ins to `wealthfolio://oidc-callback`. Remote Mode sign-out
  clears the shell's session and requests revocation of its server-side
  profile grant. The system browser and identity provider may retain their
  own sessions.

## What is NOT in this prototype

- No runtime adapter switch or migration between local and remote data.
  Local data is available through the standard native build.
- No `Settings.serverUrl`, no `CONNECT_API_URL` / `WEALTHFOLIO_SERVER_URL`
  redirect, no local-DB sync/merge layer.
- No translations yet: new strings use `t(..., { defaultValue: "…" })`
  under `settings:remoteMode.*` so English works now and `i18n:extract`
  can pick them up for the other locales.
- Device-level verification should cover Android and iOS setup, the native
  OIDC callback, and connecting to a different server after sign-out.
