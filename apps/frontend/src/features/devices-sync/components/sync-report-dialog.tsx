import { openFileSaveDialog } from "@/adapters";
import type { BackendSyncDiagnosticReport } from "@/adapters/types";
import { Icons, Spinner } from "@wealthfolio/ui";
import { Button } from "@wealthfolio/ui/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@wealthfolio/ui/components/ui/dialog";
import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { syncService } from "../services/sync-service";
import { logSyncError, userFacingSyncErrorMessage } from "../utils/error-messages";

/**
 * Defense-in-depth allowlist filter so the report preview and copy/download output
 * can never include tokens, signed URLs, keys, or financial records even if extra
 * fields were ever attached upstream.
 */
export function sanitizeDiagnosticReport(
  report: BackendSyncDiagnosticReport,
): BackendSyncDiagnosticReport {
  return {
    generatedAt: report.generatedAt,
    appVersion: report.appVersion,
    os: report.os,
    syncSchemaVersion: report.syncSchemaVersion,
    deviceIdPrefix: report.deviceIdPrefix,
    paused: Boolean(report.paused),
    busy: Boolean(report.busy),
    backgroundRunning: Boolean(report.backgroundRunning),
    bootstrapRequired: Boolean(report.bootstrapRequired),
    cursor: report.cursor,
    waitingToSend: report.waitingToSend,
    unresolvedOutgoing: report.unresolvedOutgoing,
    updateNeeded: Boolean(report.updateNeeded),
    consecutiveFailures: report.consecutiveFailures,
    lastCycleStatus: report.lastCycleStatus,
    lastSuccessfulCheckAt: report.lastSuccessfulCheckAt,
    lastPushAt: report.lastPushAt,
    lastPullAt: report.lastPullAt,
    nextRetryAt: report.nextRetryAt,
    recentCycles: (report.recentCycles ?? []).map((entry) => ({
      finishedAt: entry.finishedAt,
      status: entry.status,
      pushedCount: entry.pushedCount,
      pulledCount: entry.pulledCount,
      cursor: entry.cursor,
      durationMs: entry.durationMs,
    })),
  };
}

interface SyncReportDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}

export function SyncReportDialog({ open, onOpenChange }: SyncReportDialogProps) {
  const { t } = useTranslation();
  const [reportText, setReportText] = useState<string | null>(null);
  const [isLoading, setIsLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  const copiedTimerRef = useRef<number | null>(null);
  const requestIdRef = useRef(0);

  const loadReport = useCallback(async () => {
    const requestId = ++requestIdRef.current;
    setIsLoading(true);
    setReportText(null);
    setError(null);
    try {
      const raw = await syncService.getDiagnosticReport();
      if (requestIdRef.current !== requestId) return;
      const sanitized = sanitizeDiagnosticReport(raw);
      setReportText(JSON.stringify(sanitized, null, 2));
    } catch (err) {
      if (requestIdRef.current !== requestId) return;
      logSyncError("Failed to generate sync report", err);
      setError(userFacingSyncErrorMessage(err));
    } finally {
      if (requestIdRef.current === requestId) {
        setIsLoading(false);
      }
    }
  }, []);

  useEffect(() => {
    if (!open) {
      requestIdRef.current += 1;
      setCopied(false);
      setReportText(null);
      setError(null);
      return;
    }
    void loadReport();
  }, [open, loadReport]);

  useEffect(() => {
    return () => {
      if (copiedTimerRef.current !== null) {
        window.clearTimeout(copiedTimerRef.current);
      }
    };
  }, []);

  const handleCopy = async () => {
    if (!reportText || isLoading) return;
    try {
      await navigator.clipboard.writeText(reportText);
      setCopied(true);
      toast.success(t("sync:report.copied"));
      if (copiedTimerRef.current !== null) {
        window.clearTimeout(copiedTimerRef.current);
      }
      copiedTimerRef.current = window.setTimeout(() => setCopied(false), 2000);
    } catch (err) {
      logSyncError("Failed to copy sync report", err);
      toast.error(t("sync:report.copyFailed"));
    }
  };

  const handleDownload = async () => {
    if (!reportText || isLoading) return;
    try {
      await openFileSaveDialog(reportText, "wealthfolio-sync-report.json");
    } catch (err) {
      logSyncError("Failed to save sync report", err);
      toast.error(t("sync:report.copyFailed"));
    }
  };

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>{t("sync:report.title")}</DialogTitle>
          <DialogDescription>{t("sync:report.privacyNote")}</DialogDescription>
        </DialogHeader>

        {isLoading ? (
          <div className="flex items-center justify-center py-8" role="status">
            <Spinner className="h-5 w-5" />
            <span className="sr-only">{t("common:loading")}</span>
          </div>
        ) : error ? (
          <div
            role="alert"
            className="bg-destructive-subtle text-destructive-subtle-foreground border-destructive-subtle-border rounded-md border p-3 text-xs"
          >
            <p>{error}</p>
            <Button variant="outline" size="sm" className="mt-2" onClick={() => void loadReport()}>
              {t("common:retry")}
            </Button>
          </div>
        ) : reportText ? (
          <pre
            dir="ltr"
            tabIndex={0}
            data-testid="sync-report-preview"
            className="bg-muted/60 max-h-72 overflow-auto rounded-md border p-3 font-mono text-xs leading-relaxed"
          >
            {reportText}
          </pre>
        ) : null}

        <DialogFooter className="gap-2">
          <Button
            variant="outline"
            size="sm"
            onClick={() => void handleDownload()}
            disabled={!reportText || isLoading}
          >
            <Icons.Download className="me-2 h-4 w-4" />
            {t("sync:report.download")}
          </Button>
          <Button size="sm" onClick={() => void handleCopy()} disabled={!reportText || isLoading}>
            {copied ? (
              <>
                <Icons.Check className="me-2 h-4 w-4" />
                {t("sync:report.copied")}
              </>
            ) : (
              <>
                <Icons.Copy className="me-2 h-4 w-4" />
                {t("sync:report.copy")}
              </>
            )}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
