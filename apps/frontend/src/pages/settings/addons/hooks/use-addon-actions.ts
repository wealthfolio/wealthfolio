import i18n from "i18next";
import { useState } from "react";
import { useMutation, useMutationState, useQuery, useQueryClient } from "@tanstack/react-query";
import { useToast } from "@wealthfolio/ui/components/ui/use-toast";
import {
  isTauri,
  logger as envLogger,
  installAddon,
  getInstalledAddons,
  toggleAddon,
  uninstallAddon,
  extractAddon,
  clearAddonStaging,
  updateAddonNetworkApprovals,
} from "@/adapters";
import type { InstalledAddon, Permission, ExtractedAddon } from "@/adapters";

import { reloadAllAddons } from "@/addons/addons-core";
import type { RiskLevel, AddonManifest } from "@wealthfolio/addon-sdk";
import { QueryKeys } from "@/lib/query-keys";

interface PermissionDialogState {
  open: boolean;
  manifest?: AddonManifest;
  permissions?: Permission[];
  riskLevel?: RiskLevel;
  fileData?: Uint8Array;
  onApprove?: (approvedNetworkHosts: string[]) => void | Promise<void>;
  onCancel?: () => void;
}

const UNINSTALL_ADDON_KEY = [QueryKeys.INSTALLED_ADDONS, "uninstall"] as const;

interface ViewPermissionDialogState {
  open: boolean;
  addon?: InstalledAddon;
  permissions?: Permission[];
  riskLevel?: RiskLevel;
}

export function useAddonActions() {
  const [isLoading, setIsLoading] = useState(false);
  const [togglingAddonId, setTogglingAddonId] = useState<string | null>(null);
  const queryClient = useQueryClient();

  // Kept in the app-wide mutation cache, so leaving the page and coming back
  // during a removal keeps the guard and, while still listed, shows it as running.
  const uninstallMutation = useMutation({
    mutationKey: UNINSTALL_ADDON_KEY,
    mutationFn: (addonId: string) => uninstallAddon(addonId),
    onSuccess: async (_result, addonId) => {
      // Drop the add-on from the list before the removal stops counting as
      // running: a list fetch started before the removal, or a failed refetch,
      // would otherwise show its card with Delete enabled again.
      await queryClient.cancelQueries({ queryKey: [QueryKeys.INSTALLED_ADDONS] });
      queryClient.setQueryData<InstalledAddon[]>([QueryKeys.INSTALLED_ADDONS], (addons) =>
        addons?.filter((addon) => addon.metadata.id !== addonId),
      );
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.INSTALLED_ADDONS] });
    },
    networkMode: "always",
  });
  const uninstallingAddonIds = useMutationState({
    filters: { mutationKey: UNINSTALL_ADDON_KEY, status: "pending" },
    select: (mutation) => mutation.state.variables as string,
  });

  // Permission dialog state
  const [permissionDialog, setPermissionDialog] = useState<PermissionDialogState>({
    open: false,
  });

  // View permissions dialog state
  const [viewPermissionDialog, setViewPermissionDialog] = useState<ViewPermissionDialogState>({
    open: false,
  });

  const { toast } = useToast();

  // Use TanStack Query for installed addons
  const {
    data: installedAddons = [],
    isLoading: isLoadingAddons,
    refetch: loadInstalledAddons,
  } = useQuery({
    queryKey: [QueryKeys.INSTALLED_ADDONS],
    queryFn: getInstalledAddons,
    staleTime: 30 * 1000, // 30 seconds
  });

  // Helper function to calculate risk level from permissions
  const calculateRiskLevel = (permissions: Permission[]): RiskLevel => {
    const hasHighRiskCategories = permissions.some((perm) =>
      ["accounts", "activities", "settings"].includes(perm.category),
    );
    const hasMediumRiskCategories = permissions.some((perm) =>
      ["portfolio", "files", "financial-planning"].includes(perm.category),
    );

    return hasHighRiskCategories ? "high" : hasMediumRiskCategories ? "medium" : "low";
  };

  const handleLoadAddon = async () => {
    try {
      setIsLoading(true);
      if (isTauri) {
        // Dynamically import Tauri APIs in desktop to avoid bundling in web
        const { open } = await import("@tauri-apps/plugin-dialog");
        const { readFile } = await import("@tauri-apps/plugin-fs");

        // Open file dialog for ZIP files only
        const filePath = await open({
          filters: [{ name: i18n.t("settings:messages.addonPackages"), extensions: ["zip"] }],
          multiple: false,
        });

        if (!filePath || Array.isArray(filePath)) {
          return;
        }

        // Read the ZIP file (desktop)
        const fileData = await readFile(filePath);
        await handleInstallZipAddon(filePath, fileData);
        return;
      }

      // Web: use a hidden file input to pick a .zip and read it
      const input = document.createElement("input");
      input.type = "file";
      input.accept = ".zip,application/zip";
      input.style.display = "none";

      const filePromise = new Promise<File | null>((resolve) => {
        // Cancelling fires no change event, and leaves no file.
        input.onchange = input.oncancel = () => {
          const file = input.files?.[0] ?? null;
          resolve(file);
          // Cleanup
          if (input.parentNode) {
            input.parentNode.removeChild(input);
          }
        };
        document.body.appendChild(input);
        input.click();
      });

      const file = await filePromise;
      if (!file) {
        return;
      }
      // Ensure it's a zip by extension or MIME (best effort)
      const isZip = file.name.toLowerCase().endsWith(".zip") || file.type === "application/zip";
      if (!isZip) {
        toast({
          title: i18n.t("common:notifications.invalid_file_type"),
          description: i18n.t("common:notifications.please_select_a_zip_addon_package"),
          variant: "destructive",
        });
        return;
      }

      const arrayBuffer = await file.arrayBuffer();
      const fileData = new Uint8Array(arrayBuffer);
      await handleInstallZipAddon(file.name, fileData);
    } catch (error) {
      envLogger.error("Error loading addon: " + (error as Error).message);
      toast({
        title: i18n.t("common:notifications.error_loading_addon"),
        description:
          error instanceof Error
            ? error.message
            : i18n.t("common:notifications.error_loading_addon"),
        variant: "destructive",
      });
    } finally {
      setIsLoading(false);
    }
  };

  const handleInstallZipAddon = async (_filePath: string, fileData: Uint8Array) => {
    try {
      // First, extract and analyze the addon to check permissions
      const { metadata } = await extractAddon(fileData);
      const installed = queryClient
        .getQueryData<InstalledAddon[]>([QueryKeys.INSTALLED_ADDONS])
        ?.find((addon) => addon.metadata.id === metadata.id)?.metadata;

      // Start from the hosts the user approved before, never from a list
      // shipped in the package.
      const approvedHosts = installed?.network?.approvedHosts ?? [];
      const manifest = metadata.network
        ? {
            ...metadata,
            network: {
              ...metadata.network,
              approvedHosts: approvedHosts.filter((host) =>
                metadata.network?.allowedHosts.includes(host),
              ),
            },
          }
        : metadata;

      // Calculate risk level based on permissions
      const permissions = metadata.permissions || [];
      const riskLevel = calculateRiskLevel(permissions);

      // Show permission dialog
      setPermissionDialog({
        open: true,
        manifest,
        permissions,
        riskLevel,
        fileData,
        onApprove: async (approvedNetworkHosts) => {
          setPermissionDialog({ open: false });
          await performAddonInstallation(fileData, approvedNetworkHosts, installed);
        },
      });
    } catch (error) {
      console.error("Error analyzing addon permissions:", error);
      toast({
        title: i18n.t("common:notifications.permission_analysis_failed"),
        description:
          error instanceof Error
            ? error.message
            : i18n.t("common:notifications.permission_analysis_failed"),
        variant: "destructive",
      });
    }
  };

  const handleShowPermissionDialog = (
    extractedAddon: ExtractedAddon,
    onApprove: (approvedNetworkHosts: string[]) => Promise<void>,
  ) => {
    // Calculate risk level based on permissions
    const permissions = extractedAddon.metadata.permissions || [];
    const riskLevel = calculateRiskLevel(permissions);

    // Show permission dialog
    setPermissionDialog({
      open: true,
      manifest: extractedAddon.metadata,
      permissions,
      riskLevel,
      onApprove: async (approvedNetworkHosts) => {
        setPermissionDialog({ open: false });
        try {
          await onApprove(approvedNetworkHosts);
          // Invalidate and refetch installed addons query
          queryClient.invalidateQueries({ queryKey: [QueryKeys.INSTALLED_ADDONS] });
          await reloadAllAddons();
          toast({
            title: i18n.t("common:notifications.addon_installed_successfully"),
            description: i18n.t("settings:messages.addonInstalled", {
              name: extractedAddon.metadata.name,
            }),
          });
        } catch (error) {
          // Clear staging for this specific addon on installation failure
          try {
            await clearAddonStaging(extractedAddon.metadata.id);
          } catch (cleanupError) {
            console.error("Failed to clear staging after installation failure:", cleanupError);
          }
          toast({
            title: i18n.t("common:notifications.installation_failed"),
            description:
              error instanceof Error
                ? error.message
                : i18n.t("common:notifications.installation_failed"),
            variant: "destructive",
          });
        }
      },
      onCancel: async () => {
        setPermissionDialog({ open: false });
        // Clear staging for this specific addon on cancellation
        try {
          await clearAddonStaging(extractedAddon.metadata.id);
        } catch (error) {
          console.error("Failed to clear staging directory:", error);
        }
      },
    });
  };

  const performAddonInstallation = async (
    fileData: Uint8Array,
    approvedNetworkHosts: string[],
    installed?: AddonManifest,
  ) => {
    try {
      // Install the ZIP addon persistently. An update stays off if it was off.
      const metadata = await installAddon(
        fileData,
        installed?.enabled ?? true,
        approvedNetworkHosts,
      );

      // Invalidate and refetch installed addons query
      queryClient.invalidateQueries({ queryKey: [QueryKeys.INSTALLED_ADDONS] });

      // Reload all addons to load the newly installed addon immediately
      await reloadAllAddons();

      toast(
        installed
          ? {
              title: i18n.t("settings:addon_update_successful"),
              description: i18n.t("settings:addon_update_success_message", {
                name: metadata.name,
                version: metadata.version,
              }),
            }
          : {
              title: i18n.t("common:notifications.addon_installed_successfully"),
              description: i18n.t("settings:messages.addonInstalled", { name: metadata.name }),
            },
      );
    } catch (error) {
      console.error("Error installing ZIP addon:", error);
      toast({
        title: i18n.t("common:notifications.installation_failed"),
        description:
          error instanceof Error
            ? error.message
            : i18n.t("common:notifications.installation_failed"),
        variant: "destructive",
      });
    }
  };

  const handleToggleAddon = async (addonId: string, currentEnabled: boolean) => {
    try {
      setTogglingAddonId(addonId);
      const newEnabled = !currentEnabled;
      await toggleAddon(addonId, newEnabled);

      // Invalidate and refetch installed addons query
      queryClient.invalidateQueries({ queryKey: [QueryKeys.INSTALLED_ADDONS] });

      const addon = installedAddons.find((a) => a.metadata.id === addonId);
      if (addon) {
        toast({
          title: i18n.t(
            newEnabled ? "settings:messages.addonEnabled" : "settings:messages.addonDisabled",
          ),
          description: i18n.t(
            newEnabled
              ? "settings:messages.addonEnabledDescription"
              : "settings:messages.addonDisabledDescription",
            { name: addon.metadata.name },
          ),
        });
      }

      // Reload all addons to apply the changes immediately
      await reloadAllAddons();
    } catch (error) {
      console.error("Error toggling addon:", error);
      toast({
        title: i18n.t("common:notifications.error_toggling_addon"),
        description:
          error instanceof Error
            ? error.message
            : i18n.t("common:notifications.error_toggling_addon"),
        variant: "destructive",
      });
    } finally {
      setTogglingAddonId(null);
    }
  };

  const handleUninstallAddon = async (addonId: string) => {
    // Read the cache, not render state: a second call can come before the re-render.
    const isRunning = queryClient.isMutating({
      mutationKey: UNINSTALL_ADDON_KEY,
      predicate: (mutation) => mutation.state.variables === addonId,
    });
    if (isRunning) return;
    try {
      // The cache, not this render's list: a stale card may call this after removal.
      const addon = queryClient
        .getQueryData<InstalledAddon[]>([QueryKeys.INSTALLED_ADDONS])
        ?.find((a) => a.metadata.id === addonId);
      if (!addon) return;

      await uninstallMutation.mutateAsync(addonId);

      toast({
        title: i18n.t("common:notifications.addon_uninstalled"),
        description: i18n.t("settings:messages.addonRemoved", { name: addon.metadata.name }),
      });

      // Reload all addons to remove the uninstalled addon from runtime
      await reloadAllAddons();
    } catch (error) {
      console.error("Error uninstalling addon:", error);
      toast({
        title: i18n.t("common:notifications.error_uninstalling_addon"),
        description:
          error instanceof Error
            ? error.message
            : i18n.t("common:notifications.error_uninstalling_addon"),
        variant: "destructive",
      });
    }
  };

  const handleViewPermissions = (addon: InstalledAddon) => {
    try {
      // Use the stored permissions from the addon metadata
      const storedPermissions = addon.metadata.permissions || [];

      // Calculate risk level based on stored permissions
      const riskLevel = calculateRiskLevel(storedPermissions);

      setViewPermissionDialog({
        open: true,
        addon,
        permissions: storedPermissions,
        riskLevel,
      });
    } catch (error) {
      console.error("Error loading addon permissions:", error);
      toast({
        title: i18n.t("common:notifications.error_loading_permissions"),
        description: i18n.t("common:notifications.could_not_load_addon_permissions"),
        variant: "destructive",
      });
    }
  };

  const handleUpdateNetworkApprovals = async (
    addon: InstalledAddon,
    approvedNetworkHosts: string[],
  ) => {
    try {
      const metadata = await updateAddonNetworkApprovals(addon.metadata.id, approvedNetworkHosts);

      queryClient.invalidateQueries({ queryKey: [QueryKeys.INSTALLED_ADDONS] });
      setViewPermissionDialog({ open: false });
      await reloadAllAddons();

      toast({
        title: i18n.t("common:notifications.network_permissions_updated"),
        description: i18n.t("settings:messages.addonNetworkSaved", { name: metadata.name }),
      });
    } catch (error) {
      console.error("Error updating network approvals:", error);
      toast({
        title: i18n.t("common:notifications.error_updating_network_permissions"),
        description:
          error instanceof Error
            ? error.message
            : i18n.t("common:notifications.error_updating_network_permissions"),
        variant: "destructive",
      });
    }
  };

  return {
    // State
    installedAddons,
    isLoading,
    isLoadingAddons,
    togglingAddonId,
    uninstallingAddonIds,
    permissionDialog,
    viewPermissionDialog,

    // Actions
    loadInstalledAddons,
    handleLoadAddon,
    handleInstallZipAddon,
    handleShowPermissionDialog,
    handleToggleAddon,
    handleUninstallAddon,
    handleViewPermissions,
    handleUpdateNetworkApprovals,

    // Dialog setters
    setPermissionDialog,
    setViewPermissionDialog,
  };
}
