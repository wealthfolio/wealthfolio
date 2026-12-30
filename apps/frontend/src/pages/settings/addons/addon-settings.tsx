import { getDynamicNavItems, subscribeToNavigationUpdates } from "@/addons/addons-runtime-context";
import { useAddonNavigationPins } from "@/pages/layouts/navigation/addon-navigation-pins";
import { PermissionDialog } from "@/pages/settings/addons/components/addon-permission-dialog";
import { AddonStoreBrowser } from "@/pages/settings/addons/components/addon-store-browser";
import { AddonUpdateCard } from "@/pages/settings/addons/components/addon-update-card";
import { AddonUpdateCheck } from "@/pages/settings/addons/components/addon-update-check";
import { cardSurfaceClassName } from "@wealthfolio/ui/components/ui/card";
import { cn } from "@/lib/utils";
import { RatingDialog } from "@/pages/settings/addons/components/rating-dialog";
import {
  Badge,
  Button,
  DeleteConfirm,
  Icons,
  Popover,
  PopoverContent,
  PopoverTrigger,
  Switch,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
  Tooltip,
  TooltipContent,
  TooltipTrigger,
  Spinner,
  Empty,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
  EmptyDescription,
  EmptyContent,
} from "@wealthfolio/ui";
import { useToast } from "@wealthfolio/ui/components/ui/use-toast";
import { useEffect, useMemo, useState } from "react";
import { Trans, useTranslation } from "react-i18next";
import { SettingsHeader } from "../settings-header";
import { useAddonActions } from "./hooks/use-addon-actions";
import { useAddonUpdates } from "./hooks/use-addon-updates";

export default function AddonSettingsPage() {
  const { t } = useTranslation();
  const [activeTab, setActiveTab] = useState<"installed" | "store">("installed");
  const [ratingDialog, setRatingDialog] = useState<{
    open: boolean;
    addonId?: string;
    addonName?: string;
  }>({ open: false });
  const [addonNavItems, setAddonNavItems] = useState(() => getDynamicNavItems());
  const { isAddonPinned, setAddonPinned } = useAddonNavigationPins();

  const {
    installedAddons,
    isLoading,
    isLoadingAddons,
    togglingAddonId,
    uninstallingAddonIds,
    permissionDialog,
    viewPermissionDialog,
    loadInstalledAddons,
    handleLoadAddon,
    handleToggleAddon,
    handleUninstallAddon,
    handleViewPermissions,
    handleUpdateNetworkApprovals,
    setPermissionDialog,
    setViewPermissionDialog,
  } = useAddonActions();

  const {
    isCheckingUpdates,
    checkAllUpdates,
    savingUpdateCheckAddonId,
    handleSetUpdateCheck,
    getUpdateResult,
    hasUpdates,
    getUpdateCount,
    getCriticalUpdateCount,
    clearUpdateResult,
  } = useAddonUpdates({
    installedAddons,
    autoCheck: true,
  });

  const { toast } = useToast();

  useEffect(() => {
    const updateAddonNavItems = () => {
      setAddonNavItems(getDynamicNavItems());
    };

    updateAddonNavItems();
    const unsubscribe = subscribeToNavigationUpdates(updateAddonNavItems);
    return () => {
      unsubscribe();
    };
  }, []);

  const addonNavItemsByAddonId = useMemo(() => {
    const itemsByAddonId = new Map<string, (typeof addonNavItems)[number]>();

    addonNavItems.forEach((item) => {
      if (!itemsByAddonId.has(item.addonId)) {
        itemsByAddonId.set(item.addonId, item);
      }
    });

    return itemsByAddonId;
  }, [addonNavItems]);

  const handleCheckUpdates = async () => {
    try {
      await checkAllUpdates();
    } catch (_error) {
      // Error handling is done in the hook
    }
  };

  const handleUpdateComplete = async (addonId: string) => {
    // Refresh addon list and clear update result
    await loadInstalledAddons();
    clearUpdateResult(addonId);
  };

  const handleRateAddon = (addonId: string, addonName: string) => {
    setRatingDialog({
      open: true,
      addonId,
      addonName,
    });
  };

  const handleRatingSubmitted = () => {
    // Could refresh addon data here if needed in the future
    toast({
      title: t("settings:addons_rating_thanks"),
      description: t("settings:addons_rating_success"),
    });
  };

  const installedAddonIds = installedAddons.map((addon) => addon.metadata.id);

  return (
    <div className="space-y-6">
      <div className="flex items-center justify-between">
        <SettingsHeader
          heading={t("settings:nav.items.addons")}
          text={t("settings:addons_description")}
        />

        <div className="flex items-center gap-3">
          <Popover>
            <PopoverTrigger
              render={
                <Button variant="ghost" size="icon" aria-label={t("settings:addons_info_title")} />
              }
            >
              <Icons.Info className="h-4 w-4" />
            </PopoverTrigger>
            <PopoverContent className="w-80">
              <div className="space-y-3">
                <div className="space-y-2">
                  <h4 className="font-medium">{t("settings:addons_info_title")}</h4>
                  <p className="text-muted-foreground text-sm">
                    {t("settings:addons_info_description")}
                  </p>
                </div>
                <div className="border-t pt-2">
                  <div className="flex items-start gap-2">
                    <Icons.AlertTriangle className="text-warning mt-0.5 h-4 w-4 shrink-0" />
                    <p className="text-muted-foreground text-xs">
                      <span className="text-warning font-medium">
                        {t("settings:addons_security_notice")}
                      </span>{" "}
                      {t("settings:addons_security_message")}
                    </p>
                  </div>
                </div>
              </div>
            </PopoverContent>
          </Popover>
        </div>
      </div>

      <Tabs
        value={activeTab}
        onValueChange={(value: string) => setActiveTab(value as "installed" | "store")}
      >
        <TabsList className="grid w-full grid-cols-2">
          <TabsTrigger
            value="installed"
            className="flex items-center justify-center gap-1.5 sm:gap-2"
          >
            <Icons.Package className="h-4 w-4 flex-shrink-0" />
            <span className="truncate">{t("settings:addons_tab_installed")}</span>
            {installedAddons.length > 0 && (
              <Badge variant="secondary" className="ms-0.5 flex-shrink-0 sm:ms-1">
                {installedAddons.length}
              </Badge>
            )}
          </TabsTrigger>
          <TabsTrigger value="store" className="flex items-center justify-center gap-1.5 sm:gap-2">
            <Icons.Store className="h-4 w-4 flex-shrink-0" />
            <span className="truncate">{t("settings:addons_tab_available")}</span>
          </TabsTrigger>
        </TabsList>

        <TabsContent value="installed" className="space-y-4">
          <div className="space-y-4">
            <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
              <div className="space-y-1">
                <h3 className="text-base font-medium sm:text-lg">
                  {t("settings:addons_installed_title")}
                </h3>
                <div className="text-muted-foreground flex flex-wrap items-center gap-x-3 gap-y-1 text-xs sm:text-sm">
                  <span>
                    {t("settings:addons_installed_count", { count: installedAddons.length })}
                  </span>
                  {hasUpdates() && (
                    <Badge
                      variant={getCriticalUpdateCount() > 0 ? "destructive" : "default"}
                      className="text-xs"
                    >
                      {t("settings:addons_updates_available", { count: getUpdateCount() })}
                      {getCriticalUpdateCount() > 0 &&
                        ` ${t("settings:addons_updates_critical", {
                          count: getCriticalUpdateCount(),
                        })}`}
                    </Badge>
                  )}
                </div>
              </div>

              {/* Tab Actions */}
              <div className="flex flex-wrap items-center gap-2">
                {/* Check Updates */}
                <Popover>
                  <PopoverTrigger
                    render={
                      <Button
                        variant="outline"
                        size="icon"
                        onClick={handleCheckUpdates}
                        disabled={isCheckingUpdates || installedAddons.length === 0}
                        className="hover:bg-muted/50 relative"
                        title={t("settings:addons_check_updates")}
                      />
                    }
                  >
                    {isCheckingUpdates ? (
                      <Spinner className="h-4 w-4" />
                    ) : (
                      <Icons.Refresh className="h-4 w-4" />
                    )}
                    {hasUpdates() && (
                      <div className="bg-destructive absolute -end-1 -top-1 h-2 w-2 rounded-full" />
                    )}
                  </PopoverTrigger>
                  <PopoverContent className="w-64" side="bottom" align="end">
                    <div className="space-y-2">
                      <div className="flex items-center gap-2">
                        <Icons.Refresh className="h-4 w-4" />
                        <span className="font-medium">{t("settings:addons_check_updates")}</span>
                      </div>
                      <p className="text-muted-foreground text-sm">
                        {t("settings:addons_check_updates_description")}
                      </p>
                      {hasUpdates() && (
                        <div className="border-t pt-2">
                          <Badge
                            variant={getCriticalUpdateCount() > 0 ? "destructive" : "default"}
                            className="text-xs"
                          >
                            {t("settings:addons_updates_available", { count: getUpdateCount() })}
                          </Badge>
                        </div>
                      )}
                    </div>
                  </PopoverContent>
                </Popover>

                {/* Install from File */}
                <Popover>
                  <PopoverTrigger
                    render={
                      <Button
                        variant="outline"
                        size="icon"
                        onClick={handleLoadAddon}
                        disabled={isLoading}
                        className="hover:bg-muted/50"
                        title={t("settings:addons_install_from_file")}
                      />
                    }
                  >
                    {isLoading ? (
                      <Spinner className="h-4 w-4" />
                    ) : (
                      <Icons.Plus className="h-4 w-4" />
                    )}
                  </PopoverTrigger>
                  <PopoverContent className="w-64" side="bottom" align="end">
                    <div className="space-y-2">
                      <div className="flex items-center gap-2">
                        <Icons.Plus className="h-4 w-4" />
                        <span className="font-medium">
                          {t("settings:addons_install_from_file")}
                        </span>
                      </div>
                      <p className="text-muted-foreground text-sm">
                        {t("settings:addons_install_from_file_description")}
                      </p>
                    </div>
                  </PopoverContent>
                </Popover>

                {/* Browse Addons */}
                <Button
                  variant="outline"
                  onClick={() => setActiveTab("store")}
                  className="flex items-center gap-1.5"
                >
                  <Icons.Store className="h-4 w-4 flex-shrink-0" />
                  <span className="hidden sm:inline">{t("settings:addons_browse_button")}</span>
                  <span className="sm:hidden">{t("settings:addons_browse_short")}</span>
                </Button>
              </div>
            </div>

            {isLoadingAddons ? (
              <div className="flex items-center justify-center py-12">
                <Spinner className="text-muted-foreground h-8 w-8" />
                <span className="text-muted-foreground ms-2 text-sm sm:text-base">
                  {t("settings:addons_loading")}
                </span>
              </div>
            ) : installedAddons.length === 0 ? (
              <Empty>
                <EmptyHeader>
                  <EmptyMedia variant="icon">
                    <Icons.Package />
                  </EmptyMedia>
                  <EmptyTitle>{t("settings:addons_empty_title")}</EmptyTitle>
                  <EmptyDescription>{t("settings:addons_empty_description")}</EmptyDescription>
                </EmptyHeader>
                <EmptyContent>
                  <div className="flex w-full flex-col gap-2 sm:w-auto sm:flex-row sm:gap-3">
                    <Button onClick={() => setActiveTab("store")} className="w-full sm:w-auto">
                      <Icons.Store className="me-2 h-4 w-4" />
                      {t("settings:addons_browse_button")}
                    </Button>
                    <Button
                      variant="outline"
                      onClick={handleLoadAddon}
                      disabled={isLoading}
                      className="w-full sm:w-auto"
                    >
                      <Icons.Plus className="me-2 h-4 w-4" />
                      {t("settings:addons_install_from_file")}
                    </Button>
                  </div>
                </EmptyContent>
              </Empty>
            ) : (
              <div className="space-y-3">
                {installedAddons.map((addon) => {
                  const addonNavItem = addonNavItemsByAddonId.get(addon.metadata.id);
                  const isPinned = addonNavItem ? isAddonPinned(addonNavItem) : false;
                  const isRemoving = uninstallingAddonIds.includes(addon.metadata.id);

                  return (
                    <div
                      key={addon.metadata.id}
                      aria-busy={isRemoving || undefined}
                      className={cn(
                        "p-4 transition-all duration-200 sm:p-6",
                        // A card being removed doesn't react to hover.
                        !isRemoving && "group",
                        // A card being removed uses the muted surface; its text stays opaque.
                        isRemoving
                          ? "bg-muted text-muted-foreground rounded-(--card-radius) border"
                          : addon.metadata.enabled
                            ? cn(cardSurfaceClassName, "hover:bg-accent/30")
                            : "bg-muted/30 rounded-(--card-radius) border border-dashed opacity-75 hover:opacity-90",
                      )}
                    >
                      <div className="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
                        <div className="min-w-0 flex-1 space-y-2 sm:space-y-3">
                          {/* Header section with name and version */}
                          <div className="flex flex-wrap items-center gap-2">
                            <div className="flex items-center gap-2">
                              {!addon.metadata.enabled && (
                                <Icons.PauseCircle className="text-muted-foreground/60 h-5 w-5 flex-shrink-0" />
                              )}
                              <h4
                                className={`truncate text-sm font-semibold md:text-lg ${
                                  addon.metadata.enabled ? "" : "text-muted-foreground"
                                }`}
                              >
                                {addon.metadata.name}
                              </h4>
                            </div>
                            <Badge
                              variant="outline"
                              className="text-muted-foreground shrink-0 text-xs"
                            >
                              v{addon.metadata.version}
                            </Badge>
                            {!addon.metadata.enabled && (
                              <Badge variant="warning-subtle" className="shrink-0">
                                <Icons.AlertCircle className="me-1 h-3 w-3" />
                                {t("settings:addons_disabled_badge")}
                              </Badge>
                            )}
                          </div>

                          {/* Description */}
                          {addon.metadata.description && (
                            <p
                              className={`text-xs leading-relaxed sm:text-sm ${
                                addon.metadata.enabled || isRemoving
                                  ? "text-muted-foreground"
                                  : "text-muted-foreground/70"
                              }`}
                            >
                              {addon.metadata.description}
                            </p>
                          )}

                          {/* Author info */}
                          {addon.metadata.author && (
                            <div
                              className={`flex items-center gap-2 text-xs sm:text-sm ${
                                addon.metadata.enabled || isRemoving
                                  ? "text-muted-foreground"
                                  : "text-muted-foreground/70"
                              }`}
                            >
                              <Icons.Users className="h-4 w-4 shrink-0" />
                              <span className="truncate">
                                {t("settings:addon_card_by", { author: addon.metadata.author })}
                              </span>
                            </div>
                          )}
                        </div>

                        {/* Controls section */}
                        <div className="flex items-center justify-between gap-2 sm:ms-6 sm:justify-normal">
                          <div className="flex items-center gap-2">
                            {/* Permissions button */}
                            <Button
                              variant="outline"
                              size="icon"
                              disabled={isRemoving}
                              onClick={() => handleViewPermissions(addon)}
                              className="text-muted-foreground hover:bg-accent hover:text-foreground h-9 w-9 p-0 sm:opacity-0 sm:transition-opacity sm:group-hover:opacity-100"
                            >
                              <Icons.Eye className="h-4 w-4" />
                              <span className="sr-only">
                                {t("settings:addons_view_permissions")}
                              </span>
                            </Button>

                            {/* Rating button */}
                            <Button
                              variant="outline"
                              size="icon"
                              disabled={isRemoving}
                              onClick={() =>
                                handleRateAddon(addon.metadata.id, addon.metadata.name)
                              }
                              className="text-muted-foreground hover:bg-accent hover:text-foreground h-9 w-9 p-0 sm:opacity-0 sm:transition-opacity sm:group-hover:opacity-100"
                            >
                              <Icons.Star className="h-4 w-4" />
                              <span className="sr-only">{t("settings:addons_rate_addon")}</span>
                            </Button>

                            {/* Delete button with confirmation */}
                            <DeleteConfirm
                              deleteConfirmTitle={t("settings:addons_remove_confirm_title")}
                              deleteConfirmMessage={
                                <div className="space-y-2">
                                  <p>
                                    <Trans
                                      i18nKey="settings:addons_remove_confirm_message"
                                      values={{ name: addon.metadata.name }}
                                      components={{ strong: <strong /> }}
                                    />
                                  </p>
                                  <p className="text-muted-foreground text-sm">
                                    {t("settings:addons_remove_confirm_description")}
                                  </p>
                                </div>
                              }
                              handleDeleteConfirm={() => handleUninstallAddon(addon.metadata.id)}
                              isPending={isRemoving}
                              button={
                                <Button
                                  variant="outline"
                                  size="icon"
                                  disabled={isRemoving}
                                  // Keeps focus somewhere to return to when the confirmation closes.
                                  focusableWhenDisabled
                                  className={cn(
                                    "text-muted-foreground h-9 w-9 p-0 sm:opacity-0 sm:transition-opacity sm:group-hover:opacity-100 sm:focus:opacity-100",
                                    // Focusable while disabled, so the :disabled styles don't apply.
                                    isRemoving
                                      ? "pointer-events-none sm:opacity-100"
                                      : "hover:bg-destructive-subtle hover:text-destructive-subtle-foreground",
                                  )}
                                >
                                  {isRemoving ? (
                                    <Spinner className="h-4 w-4" />
                                  ) : (
                                    <Icons.Trash className="h-4 w-4" />
                                  )}
                                  <span className="sr-only">
                                    {t("settings:addons_remove_addon")}
                                  </span>
                                </Button>
                              }
                            />

                            {addon.metadata.enabled && addonNavItem && (
                              <Tooltip>
                                <TooltipTrigger
                                  render={
                                    <Button
                                      variant={isPinned ? "default" : "outline"}
                                      size="icon"
                                      disabled={isRemoving}
                                      onClick={() => setAddonPinned(addonNavItem, !isPinned)}
                                      className={
                                        isPinned
                                          ? "h-9 w-9 p-0"
                                          : "text-muted-foreground hover:bg-accent hover:text-foreground h-9 w-9 p-0"
                                      }
                                      aria-label={
                                        isPinned
                                          ? t("settings:addons_unpin_from_navigation", {
                                              name: addon.metadata.name,
                                            })
                                          : t("settings:addons_pin_to_navigation", {
                                              name: addon.metadata.name,
                                            })
                                      }
                                    />
                                  }
                                >
                                  {isPinned ? (
                                    <Icons.PinOff className="h-4 w-4" />
                                  ) : (
                                    <Icons.Pin className="h-4 w-4" />
                                  )}
                                </TooltipTrigger>
                                <TooltipContent side="bottom">
                                  {isPinned
                                    ? t("settings:addons_unpin_tooltip")
                                    : t("settings:addons_pin_tooltip")}
                                </TooltipContent>
                              </Tooltip>
                            )}

                            {/* Enable/Disable Switch */}
                            <Switch
                              id={`addon-${addon.metadata.id}`}
                              checked={addon.metadata.enabled}
                              onCheckedChange={(checked) =>
                                handleToggleAddon(addon.metadata.id, !checked)
                              }
                              disabled={togglingAddonId === addon.metadata.id || isRemoving}
                            />
                          </div>
                        </div>
                      </div>

                      {addon.updateCheckRepository && (
                        <AddonUpdateCheck
                          addonId={addon.metadata.id}
                          repository={addon.updateCheckRepository}
                          enabled={addon.metadata.updateCheckEnabled ?? false}
                          error={getUpdateResult(addon.metadata.id)?.error}
                          disabled={savingUpdateCheckAddonId === addon.metadata.id || isRemoving}
                          onEnabledChange={(enabled) =>
                            handleSetUpdateCheck({ addonId: addon.metadata.id, enabled })
                          }
                        />
                      )}

                      {/* Update Card - Show if update is available */}
                      {(() => {
                        const updateResult = getUpdateResult(addon.metadata.id);
                        return updateResult?.updateInfo.updateAvailable ? (
                          <div className="mt-3">
                            <AddonUpdateCard
                              addonId={addon.metadata.id}
                              addonName={addon.metadata.name}
                              updateInfo={updateResult.updateInfo}
                              onUpdateComplete={() => handleUpdateComplete(addon.metadata.id)}
                              disabled={togglingAddonId === addon.metadata.id || isRemoving}
                              enableAfterInstall={addon.metadata.enabled ?? true}
                              approvedNetworkHosts={addon.metadata.network?.approvedHosts ?? []}
                            />
                          </div>
                        ) : null;
                      })()}
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        </TabsContent>

        <TabsContent value="store">
          <AddonStoreBrowser
            installedAddonIds={installedAddonIds}
            onInstallSuccess={loadInstalledAddons}
          />
        </TabsContent>
      </Tabs>

      {/* Permission Dialog */}
      <PermissionDialog
        open={permissionDialog.open}
        onOpenChange={(open) => {
          if (!open && permissionDialog.open) {
            void permissionDialog.onCancel?.();
          }
          setPermissionDialog({ ...permissionDialog, open });
        }}
        manifest={permissionDialog.manifest}
        declaredPermissions={permissionDialog.permissions || []}
        riskLevel={permissionDialog.riskLevel || "low"}
        onApprove={(approvedNetworkHosts) => {
          if (permissionDialog.onApprove) {
            void permissionDialog.onApprove(approvedNetworkHosts);
          }
        }}
        onDeny={() => {
          void permissionDialog.onCancel?.();
          setPermissionDialog({ open: false });
          toast({
            title: t("settings:addons_install_cancelled"),
            description: t("settings:addons_install_cancelled_description"),
          });
        }}
      />

      {/* View Permissions Dialog */}
      {viewPermissionDialog.addon && (
        <PermissionDialog
          open={viewPermissionDialog.open}
          onOpenChange={(open) => setViewPermissionDialog({ ...viewPermissionDialog, open })}
          manifest={viewPermissionDialog.addon.metadata}
          declaredPermissions={viewPermissionDialog.permissions || []}
          riskLevel={viewPermissionDialog.riskLevel || "low"}
          onApprove={(approvedNetworkHosts) => {
            const addon = viewPermissionDialog.addon;
            if (!addon?.metadata.network?.allowedHosts?.length) {
              setViewPermissionDialog({ open: false });
              return;
            }
            void handleUpdateNetworkApprovals(addon, approvedNetworkHosts);
          }}
          onDeny={() => {
            setViewPermissionDialog({ open: false });
          }}
          isViewOnly={true}
          canEditNetworkHosts={true}
        />
      )}

      {/* Rating Dialog */}
      <RatingDialog
        open={ratingDialog.open}
        onOpenChange={(open) => setRatingDialog({ ...ratingDialog, open })}
        addonId={ratingDialog.addonId || ""}
        addonName={ratingDialog.addonName || ""}
        onRatingSubmitted={handleRatingSubmitted}
      />
    </div>
  );
}
