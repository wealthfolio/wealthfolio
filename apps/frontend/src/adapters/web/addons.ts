import { profileFetch } from "@/features/profiles/session";
// Web adapter - Addon Commands

import { API_PREFIX, invoke } from "./core";
import type {
  AddonManifest,
  AddonRedirectFlowStatus,
  ExtractedAddon,
  InstalledAddon,
} from "../types";
import type { AddonUpdateCheckResult } from "@wealthfolio/addon-sdk";
import type { AddonStoreListing } from "@/lib/types";
import { notifyUnauthorized } from "@/lib/auth-token";

// ============================================================================
// Core Addon Commands
// ============================================================================

export const extractAddonZip = async (zipData: Uint8Array): Promise<ExtractedAddon> => {
  return await invoke<ExtractedAddon>("extract_addon_zip", { zipData });
};

export const installAddonZip = async (
  zipData: Uint8Array,
  enableAfterInstall?: boolean,
  approvedNetworkHosts?: string[],
): Promise<AddonManifest> => {
  return await invoke<AddonManifest>("install_addon_zip", {
    zipData,
    enableAfterInstall,
    approvedNetworkHosts,
  });
};

export const installAddonFile = (
  fileName: string,
  fileContent: string,
  enableAfterInstall?: boolean,
): Promise<AddonManifest> => {
  // Web doesn't support single-file addon installation
  return Promise.reject(
    new Error(
      `installAddonFile not supported in web: ${fileName}, ${fileContent}, ${enableAfterInstall}`,
    ),
  );
};

export const listInstalledAddons = async (): Promise<InstalledAddon[]> => {
  return await invoke<InstalledAddon[]>("list_installed_addons");
};

export const toggleAddon = async (addonId: string, enabled: boolean): Promise<void> => {
  return await invoke<void>("toggle_addon", { addonId, enabled });
};

export const uninstallAddon = async (addonId: string): Promise<void> => {
  return await invoke<void>("uninstall_addon", { addonId });
};

export const loadAddonForRuntime = async (addonId: string): Promise<ExtractedAddon> => {
  return await invoke<ExtractedAddon>("load_addon_for_runtime", { addonId });
};

export const loadAddonAsset = async (
  addonId: string,
  assetId: string,
  _mimeType?: string,
): Promise<Blob> => {
  const response = await profileFetch(
    `${API_PREFIX}/addons/runtime/${encodeURIComponent(addonId)}/assets/${encodeURIComponent(assetId)}`,
    { credentials: "same-origin", signal: AbortSignal.timeout(30_000) },
  );
  if (response.status === 401) {
    notifyUnauthorized();
  }
  if (!response.ok) {
    let message = response.statusText || "Failed to load addon asset";
    try {
      const body = (await response.json()) as { message?: unknown };
      if (typeof body.message === "string") {
        message = body.message;
      }
    } catch {
      // Keep the HTTP status text for non-JSON errors.
    }
    throw new Error(message);
  }
  return response.blob();
};

export const getEnabledAddonsOnStartup = async (): Promise<ExtractedAddon[]> => {
  return await invoke<ExtractedAddon[]>("get_enabled_addons_on_startup");
};

// ============================================================================
// Addon Alias Functions (for consumer compatibility)
// ============================================================================

export const getInstalledAddons = async (): Promise<InstalledAddon[]> => {
  return listInstalledAddons();
};

export const loadAddon = async (addonId: string): Promise<ExtractedAddon> => {
  return loadAddonForRuntime(addonId);
};

export const extractAddon = async (zipData: Uint8Array): Promise<ExtractedAddon> => {
  return extractAddonZip(zipData);
};

export const installAddon = async (
  zipData: Uint8Array,
  enableAfterInstall?: boolean,
  approvedNetworkHosts?: string[],
): Promise<AddonManifest> => {
  return installAddonZip(zipData, enableAfterInstall, approvedNetworkHosts);
};

export const getEnabledAddons = async (): Promise<ExtractedAddon[]> => {
  return getEnabledAddonsOnStartup();
};

// ============================================================================
// Addon Store & Update Commands
// ============================================================================

export const checkAddonUpdate = async (addonId: string): Promise<AddonUpdateCheckResult> => {
  return invoke<AddonUpdateCheckResult>("check_addon_update", { addonId });
};

export const checkAllAddonUpdates = async (): Promise<AddonUpdateCheckResult[]> => {
  return invoke<AddonUpdateCheckResult[]>("check_all_addon_updates");
};

export const setAddonUpdateCheck = async (
  addonId: string,
  enabled: boolean,
): Promise<AddonManifest> => {
  return invoke<AddonManifest>("set_addon_update_check", { addonId, enabled });
};

export const updateAddon = async (addonId: string): Promise<AddonManifest> => {
  return invoke<AddonManifest>("update_addon_from_store_by_id", { addonId });
};

export const downloadAddonForReview = async (addonId: string): Promise<ExtractedAddon> => {
  return invoke<ExtractedAddon>("download_addon_to_staging", { addonId });
};

export const installFromStaging = async (
  addonId: string,
  enableAfterInstall?: boolean,
  approvedNetworkHosts?: string[],
): Promise<AddonManifest> => {
  return invoke<AddonManifest>("install_addon_from_staging", {
    addonId,
    enableAfterInstall,
    approvedNetworkHosts,
  });
};

export const updateAddonNetworkApprovals = async (
  addonId: string,
  approvedNetworkHosts: string[],
): Promise<AddonManifest> => {
  return invoke<AddonManifest>("update_addon_network_approvals", {
    addonId,
    approvedNetworkHosts,
  });
};

export const clearAddonStaging = async (addonId?: string): Promise<void> => {
  return invoke<void>("clear_addon_staging", { addonId });
};

export const getAddonRatings = async (addonId: string): Promise<unknown[]> => {
  return invoke<unknown[]>("get_addon_ratings", { addonId });
};

export const submitAddonRating = async (
  addonId: string,
  rating: number,
  review?: string,
): Promise<unknown> => {
  if (rating < 1 || rating > 5) {
    throw new Error("Rating must be between 1 and 5");
  }
  return invoke<unknown>("submit_addon_rating", {
    addonId,
    rating,
    review,
  });
};

export const fetchAddonStoreListings = async (): Promise<AddonStoreListing[]> => {
  return invoke<AddonStoreListing[]>("fetch_addon_store_listings");
};

// ============================================================================
// Addon Key-Value Storage
// ============================================================================

export const getAddonStorageItem = async (addonId: string, key: string): Promise<string | null> => {
  return invoke<string | null>("get_addon_storage_item", { addonId, key });
};

export const setAddonStorageItem = async (
  addonId: string,
  key: string,
  value: string,
): Promise<void> => {
  return invoke<void>("set_addon_storage_item", { addonId, key, value });
};

export const deleteAddonStorageItem = async (addonId: string, key: string): Promise<void> => {
  return invoke<void>("delete_addon_storage_item", { addonId, key });
};

// ============================================================================
// Addon Sign-in Redirects
// ============================================================================

/** Registers the sign-in redirect of an addon before its provider page opens. */
export const registerAddonRedirectFlow = async (
  addonId: string,
  state: string,
): Promise<string> => {
  const { flowId } = await invoke<{ flowId: string }>("start_addon_redirect_flow", {
    addonId,
    state,
  });
  return flowId;
};

/** Returns the callback once, after it arrived; "pending" until then. */
export const pollAddonRedirectFlow = async (flowId: string): Promise<AddonRedirectFlowStatus> => {
  return invoke<AddonRedirectFlowStatus>("get_addon_redirect_flow", { flowId });
};

export const releaseAddonRedirectFlow = async (flowId: string): Promise<void> => {
  return invoke<void>("cancel_addon_redirect_flow", { flowId });
};

/**
 * Posts a provider callback from the callback page, which runs without a
 * profile session: the server checks the session cookie and the profile
 * session of the waiting flow itself. True when a flow accepted it.
 */
export const postAddonRedirectCallback = async (
  addonId: string,
  query: string,
): Promise<boolean> => {
  const response = await fetch(`${API_PREFIX}/addon-redirect-callbacks`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ addonId, query }),
    credentials: "same-origin",
  });
  return response.status === 204;
};

// The web server has no addon dev mode, so dev addons have nothing to register.
export const registerDevAddonManifest = (_manifest: AddonManifest): Promise<void> =>
  Promise.resolve();

export const unregisterDevAddonManifest = (_addonId: string): Promise<void> => Promise.resolve();
