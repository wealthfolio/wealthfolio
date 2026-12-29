import { Icons } from "@wealthfolio/ui";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link, useLocation } from "react-router-dom";
import {
  useLocalDeviceSyncStatus,
  type DeviceSyncStatusReason,
} from "../hooks/use-device-sync-status";

/**
 * Compact, dismissible mobile banner rendered ONLY when device sync enters the
 * "needs_you" tier. Reads local engine status only (zero cloud polling) and is
 * silent in "quiet" and "working" states.
 */
export function MobileSyncAttentionBanner() {
  const { t } = useTranslation();
  const location = useLocation();
  const status = useLocalDeviceSyncStatus();
  const [dismissedReason, setDismissedReason] = useState<DeviceSyncStatusReason | null>(null);

  useEffect(() => {
    if (status.tier !== "needs_you" && dismissedReason !== null) {
      setDismissedReason(null);
    }
  }, [status.tier, dismissedReason]);

  if (status.isLoading || status.tier !== "needs_you") {
    return null;
  }

  // Already on the Connect / Device Sync screen where inline controls are shown.
  if (location.pathname.startsWith("/settings/connect") || location.pathname === "/connect") {
    return null;
  }

  if (dismissedReason === status.reason) {
    return null;
  }

  // The page below no longer reaches the status bar, so it must not leave room for it too.
  return (
    <div
      role="status"
      data-testid="mobile-sync-attention-banner"
      className="bg-warning-subtle/90 text-foreground border-warning/30 flex items-center justify-between gap-2 border-b px-3 pt-[calc(0.5rem+var(--inset-top))] pb-2 text-xs [&~*]:[--inset-top:0px]"
    >
      <Link
        to="/settings/connect"
        className="flex min-w-0 flex-1 items-center gap-2 text-start font-medium"
      >
        <Icons.AlertTriangle className="text-warning h-4 w-4 shrink-0" aria-hidden="true" />
        <span className="truncate">{t(status.labelKey)}</span>
      </Link>
      <Button
        type="button"
        variant="ghost"
        size="icon"
        className="text-muted-foreground hover:text-foreground size-11 shrink-0"
        aria-label={t("common:close")}
        onClick={() => setDismissedReason(status.reason)}
      >
        <Icons.Close className="h-4 w-4" aria-hidden="true" />
      </Button>
    </div>
  );
}
