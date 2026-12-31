import type { ExtractedAddon } from "@/adapters";
import { clearAddonStaging, downloadAddonForReview, installFromStaging } from "@/adapters";
import { reloadAllAddons } from "@/addons/addons-core";
import { ExternalLink } from "@/components/external-link";
import { cn } from "@/lib/utils";
import type { AddonUpdateInfo, Permission, RiskLevel } from "@wealthfolio/addon-sdk";
import { useDateFormatting, buttonVariants, Spinner } from "@wealthfolio/ui";
import { Badge } from "@wealthfolio/ui/components/ui/badge";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { useToast } from "@wealthfolio/ui/components/ui/use-toast";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { PermissionDialog } from "./addon-permission-dialog";

interface AddonUpdateCardProps {
  addonId: string;
  addonName: string;
  updateInfo: AddonUpdateInfo;
  onUpdateComplete?: () => void;
  disabled?: boolean;
  enableAfterInstall?: boolean;
  approvedNetworkHosts?: string[];
}

export function AddonUpdateCard({
  addonId,
  addonName,
  updateInfo,
  onUpdateComplete,
  disabled = false,
  enableAfterInstall = true,
  approvedNetworkHosts = [],
}: AddonUpdateCardProps) {
  const formatting = useDateFormatting();
  const { t } = useTranslation();
  const [isUpdating, setIsUpdating] = useState(false);
  const [permissionReview, setPermissionReview] = useState<{
    open: boolean;
    addon?: ExtractedAddon;
    permissions: Permission[];
    riskLevel: RiskLevel;
  }>({
    open: false,
    permissions: [],
    riskLevel: "low",
  });
  const { toast } = useToast();
  const addonDetailUrl = `https://wealthfolio.app/addons/${encodeURIComponent(addonId)}`;

  const calculateRiskLevel = (permissions: Permission[]): RiskLevel => {
    const hasHighRiskCategories = permissions.some((perm) =>
      ["accounts", "activities", "settings"].includes(perm.category),
    );
    const hasMediumRiskCategories = permissions.some((perm) =>
      ["portfolio", "files", "financial-planning"].includes(perm.category),
    );

    return hasHighRiskCategories ? "high" : hasMediumRiskCategories ? "medium" : "low";
  };

  const withCurrentNetworkApprovals = (extractedAddon: ExtractedAddon): ExtractedAddon => {
    const allowedHosts = extractedAddon.metadata.network?.allowedHosts ?? [];
    if (!extractedAddon.metadata.network) {
      return extractedAddon;
    }
    return {
      ...extractedAddon,
      metadata: {
        ...extractedAddon.metadata,
        network: {
          ...extractedAddon.metadata.network,
          approvedHosts: approvedNetworkHosts.filter((host) => allowedHosts.includes(host)),
        },
      },
    };
  };

  const handleUpdate = async () => {
    if (!updateInfo.downloadUrl) {
      toast({
        title: t("settings:addon_update_not_available"),
        description: t("settings:addon_update_no_url"),
        variant: "destructive",
      });
      return;
    }

    try {
      setIsUpdating(true);

      const extractedAddon = withCurrentNetworkApprovals(await downloadAddonForReview(addonId));
      const permissions = extractedAddon.metadata.permissions || [];
      setPermissionReview({
        open: true,
        addon: extractedAddon,
        permissions,
        riskLevel: calculateRiskLevel(permissions),
      });
    } catch (error) {
      console.error("Error preparing addon update:", error);
      toast({
        title: t("settings:addon_update_failed"),
        description:
          error instanceof Error ? error.message : t("settings:addon_update_failed_fallback"),
        variant: "destructive",
      });
    } finally {
      setIsUpdating(false);
    }
  };

  const handleApproveUpdate = async (approvedHosts: string[]) => {
    try {
      setPermissionReview((current) => ({ ...current, open: false }));
      setIsUpdating(true);

      await installFromStaging(addonId, enableAfterInstall, approvedHosts);
      await reloadAllAddons();

      toast({
        title: t("settings:addon_update_successful"),
        description: t("settings:addon_update_success_message", {
          name: addonName,
          version: updateInfo.latestVersion,
        }),
      });

      onUpdateComplete?.();
    } catch (error) {
      console.error("Error updating addon:", error);
      try {
        await clearAddonStaging(addonId);
      } catch (cleanupError) {
        console.error("Failed to clear staging after update failure:", cleanupError);
      }
      toast({
        title: t("settings:addon_update_failed"),
        description:
          error instanceof Error ? error.message : t("settings:addon_update_failed_fallback"),
        variant: "destructive",
      });
    } finally {
      setIsUpdating(false);
    }
  };

  const handleDenyUpdate = async () => {
    setPermissionReview({ open: false, permissions: [], riskLevel: "low" });
    try {
      await clearAddonStaging(addonId);
    } catch (error) {
      console.error("Failed to clear staging after update denial:", error);
    }
  };

  const handleReviewOpenChange = (open: boolean) => {
    if (!open && permissionReview.open) {
      void handleDenyUpdate();
      return;
    }
    setPermissionReview((current) => ({ ...current, open }));
  };

  const getUpdateBadgeVariant = () => {
    if (updateInfo.isCritical) return "destructive";
    if (updateInfo.hasBreakingChanges) return "secondary";
    return "default";
  };

  const getUpdateBadgeText = () => {
    if (updateInfo.isCritical) return t("settings:addon_update_critical");
    if (updateInfo.hasBreakingChanges) return t("settings:addon_update_breaking");
    return null; // Don't show badge for regular updates
  };

  if (!updateInfo.updateAvailable) {
    return null;
  }

  return (
    <>
      <div className="border-warning-subtle-border bg-warning-subtle rounded-lg border p-4">
        <div className="flex items-start justify-between">
          <div className="flex-1 space-y-2">
            <div className="flex items-center gap-2">
              <Icons.ArrowUp className="text-warning h-4 w-4" />
              <h4 className="text-warning-subtle-foreground font-medium">
                {t("settings:addon_update_available")}
              </h4>
              {getUpdateBadgeText() && (
                <Badge variant={getUpdateBadgeVariant()} className="text-xs">
                  {getUpdateBadgeText()}
                </Badge>
              )}
            </div>

            <div className="text-warning-subtle-foreground text-sm">
              <p>
                {updateInfo.currentVersion} →{" "}
                <span className="font-medium">{updateInfo.latestVersion}</span>
              </p>
              {updateInfo.releaseDate && (
                <p className="text-xs opacity-80">
                  {t("settings:addon_update_released", {
                    date: formatting.formatDate(updateInfo.releaseDate),
                  })}
                </p>
              )}
            </div>

            {updateInfo.releaseNotes && (
              <p className="text-warning-subtle-foreground line-clamp-2 text-sm">
                {updateInfo.releaseNotes}
              </p>
            )}
          </div>

          <div className="ms-4 flex items-center gap-2">
            {updateInfo.releaseUrl ? (
              // A community release is downloaded from GitHub and installed by hand.
              <ExternalLink
                href={updateInfo.releaseUrl}
                aria-disabled={disabled || undefined}
                tabIndex={disabled ? -1 : undefined}
                onClick={(event) => {
                  if (disabled) event.preventDefault();
                }}
                className={cn(
                  buttonVariants({ size: "sm" }),
                  disabled && "pointer-events-none opacity-50",
                )}
              >
                <Icons.ExternalLink className="me-1 h-3 w-3" />
                {t("settings:addon_update_view_release")}
              </ExternalLink>
            ) : (
              <>
                {(updateInfo.releaseNotes || updateInfo.changelogUrl) && (
                  <ExternalLink
                    href={addonDetailUrl}
                    aria-disabled={disabled || undefined}
                    tabIndex={disabled ? -1 : undefined}
                    onClick={(event) => {
                      if (disabled) event.preventDefault();
                    }}
                    className={cn(
                      buttonVariants({ variant: "ghost", size: "sm" }),
                      disabled && "pointer-events-none opacity-50",
                    )}
                  >
                    <span className="inline-flex items-center">
                      <Icons.FileText className="me-1 h-3 w-3" />
                      {t("settings:addon_update_release_notes")}
                    </span>
                  </ExternalLink>
                )}

                <Button onClick={handleUpdate} disabled={isUpdating || disabled} size="sm">
                  {isUpdating ? (
                    <>
                      <Spinner className="me-1 h-3 w-3" />
                      {t("settings:addon_update_updating")}
                    </>
                  ) : (
                    <>
                      <Icons.Download className="me-1 h-3 w-3" />
                      {t("settings:addon_update_update_button")}
                    </>
                  )}
                </Button>
              </>
            )}
          </div>
        </div>

        {updateInfo.releaseUrl && (
          <p className="text-warning-subtle-foreground mt-2 text-sm">
            {t("settings:addon_update_not_reviewed")}{" "}
            {t("settings:addon_update_install_by_hand", {
              action: t("settings:addons_install_from_file"),
            })}
          </p>
        )}

        {updateInfo.minWealthfolioVersion && (
          <div className="bg-warning-subtle mt-3 rounded-md p-2">
            <p className="text-warning-subtle-foreground text-xs">
              <Icons.Info className="me-1 inline h-3 w-3" />
              {t("settings:addon_update_requires", {
                version: updateInfo.minWealthfolioVersion,
              })}
            </p>
          </div>
        )}
      </div>

      <PermissionDialog
        open={permissionReview.open}
        onOpenChange={handleReviewOpenChange}
        manifest={permissionReview.addon?.metadata}
        declaredPermissions={permissionReview.permissions}
        riskLevel={permissionReview.riskLevel}
        onApprove={handleApproveUpdate}
        onDeny={handleDenyUpdate}
      />
    </>
  );
}
