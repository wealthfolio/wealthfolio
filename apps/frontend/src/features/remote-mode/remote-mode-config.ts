// Remote Mode configuration: which mode this installation runs in, and —
// for Remote Mode — which server origin the web adapter talks to.
//
// The config lives in the Tauri secure store (OS keychain / credential
// manager / Android keystore) via the `get/set/clear_remote_mode_config`
// Tauri commands, NOT in Settings/SQLite: settings live in the database the
// remote mode is trying to reach (chicken-and-egg), and the value is
// per-installation, not per-profile. The existing profile-scoped
// `set_secret` command cannot serve this: it needs a profile, and no profile
// exists yet at first run.

import { invoke } from "@tauri-apps/api/core";
import { normalizeRemoteBaseUrl } from "../../adapters/web/remote-base-url";

export type RemoteModeConfig = { mode: "local" } | { mode: "remote"; baseUrl: string };

/** Parse a stored config value; null when absent, corrupt, or unknown. */
export function parseRemoteModeConfig(raw: unknown): RemoteModeConfig | null {
  if (typeof raw !== "string" || !raw) return null;
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw) as unknown;
  } catch {
    return null;
  }
  if (!parsed || typeof parsed !== "object") return null;
  const record = parsed as { mode?: unknown; baseUrl?: unknown };
  if (record.mode === "local") return { mode: "local" };
  if (record.mode === "remote") {
    if (typeof record.baseUrl !== "string" || !record.baseUrl) return null;
    // The stored URL must be a bare http(s) origin. A corrupt or tampered
    // value with a path, credentials, or a non-http(s) scheme would
    // otherwise strand the app in broken Remote Mode: the gate would report
    // Remote while the adapter silently stays same-origin (setRemoteBaseUrl
    // ignores invalid URLs). Normalize here so a trailing slash or default
    // port heals instead of stranding.
    const normalized = normalizeRemoteBaseUrl(record.baseUrl);
    if (!normalized.ok) return null;
    return { mode: "remote", baseUrl: normalized.url };
  }
  return null;
}

export function serializeRemoteModeConfig(config: RemoteModeConfig): string {
  return JSON.stringify(config);
}

/**
 * True when the frontend runs inside a Tauri WebView. The Tauri IPC bridge
 * (`window.__TAURI_INTERNALS__`) is only present there; a plain browser
 * never has it.
 */
export function isTauriShell(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

/** Pure decision helper, kept separate so tests can cover it without a build. */
export function shouldOfferRemoteMode(buildTarget: string, inTauriShell: boolean): boolean {
  // Remote Mode only exists for a web build bundled in the Tauri shell
  // (BUILD_TARGET=web). A plain browser build has no secure store to keep
  // the server URL in, and a Tauri build already has its local database.
  return buildTarget === "web" && inTauriShell;
}

/** True when this build can offer Remote Mode at all. */
export function isRemoteModeBuild(): boolean {
  return shouldOfferRemoteMode(__BUILD_TARGET__, isTauriShell());
}

/**
 * Read the stored config from the Tauri secure store. Returns null when
 * nothing was stored, the store is unavailable, or this is not a Tauri shell.
 */
export async function loadRemoteModeConfig(): Promise<RemoteModeConfig | null> {
  const loaded = await loadRemoteModeConfigDetailed();
  return loaded.status === "ok" ? loaded.config : null;
}

/** What reading the stored config found. `invalid` is a stored value that
 * does not parse as a config (corrupt or tampered); `error` is the secure
 * store itself failing. Both must surface instead of silently showing the
 * setup screen as if nothing had ever been stored. */
export type RemoteModeConfigLoad =
  | { status: "ok"; config: RemoteModeConfig }
  | { status: "empty" }
  | { status: "invalid" }
  | { status: "error" };

export async function loadRemoteModeConfigDetailed(): Promise<RemoteModeConfigLoad> {
  let raw: string | null;
  try {
    raw = await invoke<string | null>("get_remote_mode_config");
  } catch {
    return { status: "error" };
  }
  if (raw === null || raw === "") return { status: "empty" };
  const config = parseRemoteModeConfig(raw);
  if (!config) return { status: "invalid" };
  return { status: "ok", config };
}

/** Persist the config in the Tauri secure store. */
export async function saveRemoteModeConfig(config: RemoteModeConfig): Promise<void> {
  await invoke("set_remote_mode_config", { config: serializeRemoteModeConfig(config) });
}

/** Remove the stored config from the Tauri secure store. */
export async function clearRemoteModeConfig(): Promise<void> {
  await invoke("clear_remote_mode_config");
}
