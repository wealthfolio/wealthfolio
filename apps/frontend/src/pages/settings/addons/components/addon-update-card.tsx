import type { ExtractedAddon } from "@/adapters";
import { clearAddonStaging, downloadAddonForReview, installFromStaging } from "@/adapters";
import { reloadAllAddons } from "@/addons/addons-core";
import { ExternalLink } from "@/components/external-link";
import { cn } from "@/lib/utils";
import type { AddonUpdateInfo, Permission, RiskLevel } from "@wealthfolio/addon-sdk";
import { useDateFormatting, buttonVariants, Spinner } from "@wealthfolio/ui";
import { Alert, AlertDescription, AlertTitle } from "@wealthfolio/ui/components/ui/alert";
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
  /** Opens the file picker; a community release is installed from its downloaded zip. */
  onInstallFromFile?: () => void;
  isInstallingFromFile?: boolean;
  disabled?: boolean;
  enableAfterInstall?: boolean;
  approvedNetworkHosts?: string[];
}

export function AddonUpdateCard({
  addonId,
  addonName,
  updateInfo,
  onUpdateComplete,
  onInstallFromFile,
  isInstallingFromFile = false,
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
      {/* The warning or notes are read before the buttons, which sit beside the title in a wide card. */}
      <div className="bg-background @container rounded-lg border p-4">
        <div className="grid items-center gap-3 @lg:grid-cols-[1fr_auto]">
          <div className="min-w-0 space-y-1">
            <div className="flex flex-wrap items-center gap-2">
              <h4 className="font-medium">
                {t("settings:addon_update_version_available", {
                  version: updateInfo.latestVersion,
                })}
              </h4>
              {getUpdateBadgeText() && (
                <Badge variant={getUpdateBadgeVariant()} className="text-xs">
                  {getUpdateBadgeText()}
                </Badge>
              )}
            </div>

            <p className="text-muted-foreground text-xs">
              {t("settings:addon_update_current_version", { version: updateInfo.currentVersion })}
              {updateInfo.releaseDate && (
                <>
                  {" · "}
                  {t("settings:addon_update_released", {
                    date: formatting.formatDate(updateInfo.releaseDate),
                  })}
                </>
              )}
            </p>
          </div>

          {updateInfo.releaseUrl ? (
            <Alert variant="warning" role="note" className="text-xs @lg:col-span-2 @lg:row-start-2">
              <Icons.AlertTriangle />
              <AlertTitle>{t("settings:addon_update_trust")}</AlertTitle>
              <AlertDescription>{t("settings:addon_update_not_reviewed")}</AlertDescription>
            </Alert>
          ) : (
            // The website announces a community release only to apps that can run it,
            // so the required version is shown for official add-ons alone.
            (updateInfo.releaseNotes || updateInfo.minWealthfolioVersion) && (
              <div className="text-muted-foreground space-y-1 text-sm @lg:col-span-2 @lg:row-start-2">
                {updateInfo.releaseNotes && (
                  <p className="line-clamp-2">{updateInfo.releaseNotes}</p>
                )}
                {updateInfo.minWealthfolioVersion && (
                  <p className="text-xs">
                    {t("settings:addon_update_requires", {
                      version: updateInfo.minWealthfolioVersion,
                    })}
                  </p>
                )}
              </div>
            )
          )}

          <div className="flex flex-wrap items-center gap-2 *:grow @lg:col-start-2 @lg:row-start-1">
            {updateInfo.releaseUrl ? (
              // A community release is downloaded from GitHub and installed by hand.
              <>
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
                  {t("settings:addon_update_get_on_github")}
                  <Icons.ExternalLink className="ms-1 h-3 w-3" />
                </ExternalLink>
                <Button
                  variant="outline"
                  size="sm"
                  onClick={onInstallFromFile}
                  disabled={disabled || isInstallingFromFile}
                >
                  {t("settings:addon_update_install_zip")}
                </Button>
              </>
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
