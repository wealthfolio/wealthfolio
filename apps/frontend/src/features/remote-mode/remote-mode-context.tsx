// The single Remote Mode flag every gated screen consumes. The value is
// provided by `RemoteModeGate` (which owns the stored config); outside that
// provider — plain browser builds, desktop builds, tests — the default is
// Local mode, so existing behaviour is untouched.
import { createContext, useContext } from "react";
import type { RemoteModeConfig } from "./remote-mode-config";

export interface RemoteModeState {
  /** True when the app runs in Remote Mode against a configured server. */
  isRemoteMode: boolean;
  /** The configured remote server origin, or null in Local mode. */
  baseUrl: string | null;
  /** True when this build can offer Remote Mode at all (web build in the Tauri shell). */
  canUseRemoteMode: boolean;
  /** The stored mode config, or null when no choice has been stored yet. */
  config: RemoteModeConfig | null;
  /** Clear the stored server + mode and return to the mode-choice screen. */
  disconnect: () => Promise<void>;
}

export const RemoteModeContext = createContext<RemoteModeState>({
  isRemoteMode: false,
  baseUrl: null,
  canUseRemoteMode: false,
  config: null,
  disconnect: () => Promise.resolve(),
});

export function useRemoteMode(): RemoteModeState {
  return useContext(RemoteModeContext);
}
