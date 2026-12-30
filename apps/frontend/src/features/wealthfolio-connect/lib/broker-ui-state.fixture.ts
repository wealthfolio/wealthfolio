import type { BrokerUiState } from "../types";

/** A trusted device whose brokerages are managed in the app, for tests. */
export function brokerUi(overrides: Partial<BrokerUiState> = {}): BrokerUiState {
  return {
    managedIn: "app",
    connectAction: "open_portal",
    canManageConnections: (overrides.connectAction ?? "open_portal") === "open_portal",
    message: "none",
    messageRequired: false,
    launchPrompt: "none",
    needsAttention: (overrides.message ?? "none") !== "none",
    ...overrides,
  };
}
