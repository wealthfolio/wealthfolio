import { cn } from "@/lib/utils";
import {
  deleteSnapshot,
  getAssetHoldingsScope,
  getSnapshotByDate,
  getSnapshots,
  saveManualHoldings,
} from "@/adapters";
import { useAccounts } from "@/hooks/use-accounts";
import { useBalancePrivacy } from "@/hooks/use-balance-privacy";
import { useIsMobileViewport } from "@/hooks/use-platform";
import { getAveragePrice } from "@/lib/holding-performance";
import { QueryKeys } from "@/lib/query-keys";
import { HoldingPerformancePercent } from "@/components/holding-performance-percent";
import type { Account, Holding, HoldingsListResponse, SnapshotInfo } from "@/lib/types";
import { HoldingsScopeNotice } from "@/components/holdings-scope-notice";
import { formatDate } from "@/lib/utils";
import { HoldingsEditMode } from "@/pages/holdings/components/holdings-edit-mode";
import { useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { AmountDisplay, GainAmount, QuantityDisplay, useDateFormatting } from "@wealthfolio/ui";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@wealthfolio/ui/components/ui/alert-dialog";
import { Badge } from "@wealthfolio/ui/components/ui/badge";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { Sheet, SheetContent, SheetHeader, SheetTitle } from "@wealthfolio/ui/components/ui/sheet";
import { Card } from "@wealthfolio/ui/components/ui/card";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@wealthfolio/ui/components/ui/table";
import type { TFunction } from "i18next";
import { useCallback, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { isHoldingsScopeReady } from "@/lib/holdings-scope";

interface AssetAccountHoldingsProps {
  assetId: string;
  baseCurrency: string;
}

/** Returns true if any HOLDINGS-mode account has actual non-calculated snapshots */
export function useHasManualSnapshots(assetId: string): boolean {
  const { accounts } = useAccounts();
  const { data: scope } = useQuery<HoldingsListResponse>({
    queryKey: [QueryKeys.ASSET_HOLDINGS, assetId, "scope"],
    queryFn: () => getAssetHoldingsScope(assetId),
    enabled: !!assetId,
  });

  const assetHoldings = scope?.holdings ?? [];

  const accountsMap = useMemo(() => new Map(accounts.map((a) => [a.id, a])), [accounts]);

  const holdingsModeAccountIds = useMemo(() => {
    return assetHoldings
      .map((h) => h.accountId)
      .filter((accountId) => accountsMap.get(accountId)?.trackingMode === "HOLDINGS");
  }, [assetHoldings, accountsMap]);

  const snapshotQueries = useQueries({
    queries: holdingsModeAccountIds.map((accountId) => ({
      queryKey: QueryKeys.snapshots(accountId),
      queryFn: () => getSnapshots(accountId),
      enabled: !!accountId,
    })),
  });

  return useMemo(() => {
    return snapshotQueries.some((q) => (q.data ?? []).some((snap) => snap.source !== "CALCULATED"));
  }, [snapshotQueries]);
}

/** Holdings table - per-account breakdown for an asset */
export function AssetAccountHoldings({ assetId, baseCurrency }: AssetAccountHoldingsProps) {
  const { t } = useTranslation();
  const { isBalanceHidden } = useBalancePrivacy();
  const { accounts } = useAccounts();
  const isMobile = useIsMobileViewport();

  const {
    data: scope,
    isLoading,
    isError,
  } = useQuery<HoldingsListResponse>({
    queryKey: [QueryKeys.ASSET_HOLDINGS, assetId, "scope"],
    queryFn: () => getAssetHoldingsScope(assetId),
    enabled: !!assetId,
  });
  const assetHoldings = scope?.holdings ?? [];

  const accountsMap = useMemo(() => new Map(accounts.map((a) => [a.id, a])), [accounts]);

  const notice = (
    <HoldingsScopeNotice
      isComplete={!!scope && isHoldingsScopeReady(scope.incompleteAccounts) && !isError}
      isLoading={isLoading}
      isError={isError}
      incompleteAccounts={scope?.incompleteAccounts}
    />
  );
  if (isLoading || assetHoldings.length === 0) return notice;

  if (isMobile) {
    return (
      <div className="space-y-2">
        {notice}
        {assetHoldings.map((h) => {
          const account = accountsMap.get(h.accountId);
          const gainAmount = h.totalGain?.local;
          const gainPct = h.totalGainPct;
          const currency = h.localCurrency ?? baseCurrency;
          return (
            <div key={h.accountId} className="flex items-center gap-3 rounded-lg border p-3">
              <div className="min-w-0 flex-1">
                <div className="flex items-center gap-2">
                  <p className="truncate text-sm font-medium">{account?.name ?? h.accountId}</p>
                  {account?.trackingMode === "HOLDINGS" && (
                    <Badge variant="outline" className="text-2xs shrink-0 px-1 py-0">
                      {t("asset:accountHoldings.manual")}
                    </Badge>
                  )}
                </div>
                <p className="text-muted-foreground text-xs">
                  <QuantityDisplay value={h.quantity} isHidden={isBalanceHidden} />{" "}
                  {t("asset:accountHoldings.shares_suffix")}
                </p>
              </div>
              <div className="shrink-0 text-end">
                <AmountDisplay
                  value={h.marketValue.local}
                  currency={currency}
                  isHidden={isBalanceHidden}
                  className="text-sm"
                />
                <div className="flex items-center justify-end gap-1">
                  <GainAmount
                    value={gainAmount}
                    currency={currency}
                    displayCurrency={false}
                    className="text-xs"
                  />
                  <HoldingPerformancePercent value={gainPct} className="text-xs" />
                </div>
              </div>
            </div>
          );
        })}
      </div>
    );
  }

  return (
    <Card className="overflow-clip">
      {notice}
      <Table>
        <TableHeader>
          <TableRow>
            <TableHead>{t("asset:accountHoldings.account")}</TableHead>
            <TableHead className="text-end">{t("asset:accountHoldings.shares")}</TableHead>
            <TableHead className="text-end">{t("asset:accountHoldings.market_value")}</TableHead>
            <TableHead className="text-end">{t("asset:accountHoldings.cost_basis")}</TableHead>
            <TableHead className="text-end">{t("asset:accountHoldings.total_pnl")}</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          {assetHoldings.map((h) => {
            const account = accountsMap.get(h.accountId);
            const gainAmount = h.totalGain?.local;
            const gainPct = h.totalGainPct;
            return (
              <TableRow key={h.accountId}>
                <TableCell className="font-medium">
                  <div className="flex items-center gap-2">
                    {account?.name ?? h.accountId}
                    {account?.trackingMode === "HOLDINGS" && (
                      <Badge variant="outline" className="text-2xs px-1.5 py-0">
                        {t("asset:accountHoldings.manual")}
                      </Badge>
                    )}
                  </div>
                </TableCell>
                <TableCell className="text-end">
                  <QuantityDisplay value={h.quantity} isHidden={isBalanceHidden} />
                </TableCell>
                <TableCell className="text-end">
                  <AmountDisplay
                    value={h.marketValue.local}
                    currency={h.localCurrency ?? baseCurrency}
                    isHidden={isBalanceHidden}
                  />
                </TableCell>
                <TableCell className="text-end">
                  <AmountDisplay
                    value={h.costBasis?.local}
                    currency={h.localCurrency ?? baseCurrency}
                    isHidden={isBalanceHidden}
                  />
                </TableCell>
                <TableCell className="text-end">
                  <div className="flex items-center justify-end gap-2">
                    <GainAmount
                      value={gainAmount}
                      currency={h.localCurrency ?? baseCurrency}
                      displayCurrency={false}
                    />
                    <HoldingPerformancePercent value={gainPct} variant="badge" />
                  </div>
                </TableCell>
              </TableRow>
            );
          })}
        </TableBody>
      </Table>
    </Card>
  );
}

interface EnrichedSnapshot extends SnapshotInfo {
  accountId: string;
  accountName: string;
  quantity: number;
  avgCost: number;
  currency: string;
  isDetailLoading: boolean;
}

/** Snapshot history with edit/delete - lazy-loaded when tab is active */
export function AssetSnapshotHistory({
  assetId,
  baseCurrency,
}: {
  assetId: string;
  baseCurrency: string;
}) {
  const dateFormatting = useDateFormatting();

  const { t } = useTranslation();
  const { isBalanceHidden } = useBalancePrivacy();
  const queryClient = useQueryClient();
  const { accounts } = useAccounts();
  const isMobile = useIsMobileViewport();

  const { data: scope } = useQuery<HoldingsListResponse>({
    queryKey: [QueryKeys.ASSET_HOLDINGS, assetId, "scope"],
    queryFn: () => getAssetHoldingsScope(assetId),
    enabled: !!assetId,
  });
  const assetHoldings = scope?.holdings ?? [];

  const accountsMap = useMemo(() => new Map(accounts.map((a) => [a.id, a])), [accounts]);

  const holdingsModeAccountIds = useMemo(() => {
    return assetHoldings
      .map((h) => h.accountId)
      .filter((accountId) => accountsMap.get(accountId)?.trackingMode === "HOLDINGS");
  }, [assetHoldings, accountsMap]);

  const snapshotQueries = useQueries({
    queries: holdingsModeAccountIds.map((accountId) => ({
      queryKey: QueryKeys.snapshots(accountId),
      queryFn: () => getSnapshots(accountId),
      enabled: !!accountId,
    })),
  });

  const allSnapshots = useMemo(() => {
    const result: (SnapshotInfo & { accountId: string; accountName: string })[] = [];
    holdingsModeAccountIds.forEach((accountId, idx) => {
      const snapshots = snapshotQueries[idx]?.data ?? [];
      const accountName = accountsMap.get(accountId)?.name ?? accountId;
      for (const snap of snapshots) {
        if (snap.source === "CALCULATED" || !snap.isDateValid) continue;
        result.push({ ...snap, accountId, accountName });
      }
    });
    result.sort((a, b) => b.snapshotDate.localeCompare(a.snapshotDate));
    return result;
  }, [holdingsModeAccountIds, snapshotQueries, accountsMap]);

  // Fetch detailed holdings per snapshot to get avgCost for this asset
  const detailQueries = useQueries({
    queries: allSnapshots.map((snap) => ({
      queryKey: QueryKeys.snapshotHoldings(snap.accountId, snap.snapshotDate),
      queryFn: () => getSnapshotByDate(snap.accountId, snap.snapshotDate),
      enabled: !!snap.accountId,
    })),
  });

  const enrichedSnapshots: EnrichedSnapshot[] = useMemo(() => {
    return allSnapshots.map((snap, idx) => {
      const holdings = detailQueries[idx]?.data ?? [];
      const assetHolding = holdings.find(
        (h) => h.instrument?.id === assetId || h.instrument?.symbol === assetId,
      );
      const quantity = assetHolding?.quantity ?? 0;
      const avgCost = assetHolding && quantity > 0 ? (getAveragePrice(assetHolding) ?? 0) : 0;
      const currency = assetHolding?.localCurrency ?? baseCurrency;
      return {
        ...snap,
        quantity,
        avgCost,
        currency,
        isDetailLoading: detailQueries[idx]?.isLoading ?? false,
      };
    });
  }, [allSnapshots, detailQueries, assetId, baseCurrency]);

  const [editingSnapshot, setEditingSnapshot] = useState<{
    account: Account;
    date: string;
    holdings: Holding[];
  } | null>(null);

  const [deletingSnapshot, setDeletingSnapshot] = useState<{
    accountId: string;
    date: string;
    accountName: string;
    positionCount: number;
  } | null>(null);
  const [isDeleting, setIsDeleting] = useState(false);

  const handleEditSnapshot = useCallback(
    (accountId: string, date: string) => {
      const account = accountsMap.get(accountId);
      if (!account) return;
      const accountHoldings = assetHoldings.filter((h) => h.accountId === accountId);
      setEditingSnapshot({ account, date, holdings: accountHoldings });
    },
    [accountsMap, assetHoldings],
  );

  const handleRemovePosition = useCallback(async () => {
    if (!deletingSnapshot) return;
    setIsDeleting(true);
    try {
      // Fetch full snapshot to get all positions and cash balances
      const snapshotHoldings = await getSnapshotByDate(
        deletingSnapshot.accountId,
        deletingSnapshot.date,
      );

      // Split into positions (non-cash) and cash balances
      const positions = snapshotHoldings.filter((h) => h.holdingType !== "cash");
      const remaining = positions.filter(
        (h) => h.instrument?.id !== assetId && h.instrument?.symbol !== assetId,
      );

      // Rebuild cash balances from cash holdings
      const cashBalances: Record<string, string> = {};
      for (const h of snapshotHoldings) {
        if (h.holdingType === "cash" && h.quantity > 0) {
          cashBalances[h.localCurrency] = String(h.quantity);
        }
      }

      if (remaining.length === 0 && Object.keys(cashBalances).length === 0) {
        // Nothing left — delete the entire snapshot
        await deleteSnapshot(deletingSnapshot.accountId, deletingSnapshot.date);
      } else {
        // Re-save with remaining positions
        const holdingInputs = remaining.map((h) => ({
          assetId: h.instrument?.id,
          symbol: h.instrument?.symbol ?? "",
          quantity: String(h.quantity),
          currency: h.localCurrency,
          averageCost:
            h.costBasis?.local && h.quantity > 0
              ? String(h.costBasis.local / h.quantity)
              : undefined,
        }));
        await saveManualHoldings(
          deletingSnapshot.accountId,
          holdingInputs,
          cashBalances,
          deletingSnapshot.date,
        );
      }

      queryClient.invalidateQueries({ queryKey: [QueryKeys.HOLDINGS] });
      queryClient.invalidateQueries({ queryKey: [QueryKeys.ASSET_HOLDINGS, assetId] });
      queryClient.invalidateQueries({
        queryKey: QueryKeys.snapshots(deletingSnapshot.accountId),
      });
      queryClient.invalidateQueries({
        queryKey: QueryKeys.snapshotHoldings(deletingSnapshot.accountId, deletingSnapshot.date),
      });
      queryClient.invalidateQueries({ queryKey: [QueryKeys.HOLDING] });
      queryClient.invalidateQueries({ queryKey: [QueryKeys.PERFORMANCE_HISTORY] });
      queryClient.invalidateQueries({ queryKey: [QueryKeys.PERFORMANCE_SUMMARY] });
    } finally {
      setIsDeleting(false);
      setDeletingSnapshot(null);
    }
  }, [deletingSnapshot, queryClient, assetId]);

  const handleEditClose = useCallback(() => {
    setEditingSnapshot(null);
    queryClient.invalidateQueries({ queryKey: [QueryKeys.ASSET_HOLDINGS, assetId] });
    queryClient.invalidateQueries({ queryKey: [QueryKeys.HOLDINGS] });
    queryClient.invalidateQueries({ queryKey: [QueryKeys.HOLDING] });
  }, [queryClient, assetId]);

  if (allSnapshots.length === 0) return null;

  return (
    <>
      {isMobile ? (
        <div className="space-y-2">
          {enrichedSnapshots.map((snap) => (
            <div
              key={`${snap.accountId}-${snap.snapshotDate}`}
              className="flex items-center gap-3 rounded-lg border p-3"
            >
              <div className="min-w-0 flex-1">
                <p className="text-sm font-medium">
                  {formatDate(snap.snapshotDate, dateFormatting)}
                </p>
                <div className="text-muted-foreground flex items-center gap-1.5 text-xs">
                  <span className="truncate">{snap.accountName}</span>
                  <Badge variant="outline" className="text-2xs shrink-0 px-1 py-0">
                    {formatSource(snap.source, t)}
                  </Badge>
                </div>
              </div>
              <div className="shrink-0 text-end">
                {snap.isDetailLoading ? (
                  <div className="text-muted-foreground text-xs">...</div>
                ) : snap.quantity > 0 ? (
                  <>
                    <p className="text-sm">
                      <QuantityDisplay value={snap.quantity} isHidden={isBalanceHidden} />
                    </p>
                    <p className="text-muted-foreground text-xs">
                      @{" "}
                      <AmountDisplay
                        value={snap.avgCost}
                        currency={snap.currency}
                        isHidden={isBalanceHidden}
                      />
                    </p>
                  </>
                ) : (
                  <p className="text-muted-foreground text-xs">-</p>
                )}
              </div>
              <div className="flex shrink-0 items-center gap-0.5">
                <Button
                  variant="ghost"
                  size="icon"
                  className="h-7 w-7"
                  aria-label={t("account:snapshot.edit_aria", {
                    date: formatDate(snap.snapshotDate, dateFormatting),
                  })}
                  onClick={() => handleEditSnapshot(snap.accountId, snap.snapshotDate)}
                >
                  <Icons.Pencil className="h-3.5 w-3.5" />
                </Button>
                <Button
                  variant="ghost"
                  size="icon"
                  className="text-destructive h-7 w-7"
                  aria-label={t("account:snapshot.delete_aria", {
                    date: formatDate(snap.snapshotDate, dateFormatting),
                  })}
                  onClick={() =>
                    setDeletingSnapshot({
                      accountId: snap.accountId,
                      date: snap.snapshotDate,
                      accountName: snap.accountName,
                      positionCount: snap.positionCount,
                    })
                  }
                >
                  <Icons.Trash className="h-3.5 w-3.5" />
                </Button>
              </div>
            </div>
          ))}
        </div>
      ) : (
        <Card className="overflow-clip">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>{t("asset:accountHoldings.date")}</TableHead>
                <TableHead>{t("asset:accountHoldings.account")}</TableHead>
                <TableHead className="text-end">{t("asset:accountHoldings.shares")}</TableHead>
                <TableHead className="text-end">{t("asset:accountHoldings.avg_cost")}</TableHead>
                <TableHead>{t("asset:accountHoldings.source")}</TableHead>
                <TableHead className="w-20" />
              </TableRow>
            </TableHeader>
            <TableBody>
              {enrichedSnapshots.map((snap) => (
                <TableRow key={`${snap.accountId}-${snap.snapshotDate}`}>
                  <TableCell className="font-medium">
                    {formatDate(snap.snapshotDate, dateFormatting)}
                  </TableCell>
                  <TableCell>{snap.accountName}</TableCell>
                  <TableCell className="text-end">
                    {snap.isDetailLoading ? (
                      <span className="text-muted-foreground">...</span>
                    ) : snap.quantity > 0 ? (
                      <QuantityDisplay value={snap.quantity} isHidden={isBalanceHidden} />
                    ) : (
                      <span className="text-muted-foreground">-</span>
                    )}
                  </TableCell>
                  <TableCell className="text-end">
                    {snap.isDetailLoading ? (
                      <span className="text-muted-foreground">...</span>
                    ) : snap.avgCost > 0 ? (
                      <AmountDisplay
                        value={snap.avgCost}
                        currency={snap.currency}
                        isHidden={isBalanceHidden}
                      />
                    ) : (
                      <span className="text-muted-foreground">-</span>
                    )}
                  </TableCell>
                  <TableCell>
                    <Badge variant="outline" className="text-2xs px-1.5 py-0">
                      {formatSource(snap.source, t)}
                    </Badge>
                  </TableCell>
                  <TableCell className="text-end">
                    <div className="flex items-center justify-end gap-1">
                      <Button
                        variant="ghost"
                        size="icon"
                        className="h-7 w-7"
                        aria-label={t("account:snapshot.edit_aria", {
                          date: formatDate(snap.snapshotDate, dateFormatting),
                        })}
                        onClick={() => handleEditSnapshot(snap.accountId, snap.snapshotDate)}
                      >
                        <Icons.Pencil className="h-3.5 w-3.5" />
                      </Button>
                      <Button
                        variant="ghost"
                        size="icon"
                        className="text-destructive h-7 w-7"
                        aria-label={t("account:snapshot.delete_aria", {
                          date: formatDate(snap.snapshotDate, dateFormatting),
                        })}
                        onClick={() =>
                          setDeletingSnapshot({
                            accountId: snap.accountId,
                            date: snap.snapshotDate,
                            accountName: snap.accountName,
                            positionCount: snap.positionCount,
                          })
                        }
                      >
                        <Icons.Trash className="h-3.5 w-3.5" />
                      </Button>
                    </div>
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </Card>
      )}

      {editingSnapshot && (
        <Sheet open={!!editingSnapshot} onOpenChange={() => handleEditClose()}>
          <SheetContent
            side={isMobile ? "bottom" : "inline-end"}
            className={cn(
              "flex h-full flex-col p-0",
              isMobile ? "mx-1 rounded-t-4xl [--overlay-max-height:90dvh]" : "w-full sm:max-w-2xl",
            )}
          >
            <SheetHeader className="border-b px-6 py-4">
              <SheetTitle>{t("asset:accountHoldings.update_holdings")}</SheetTitle>
            </SheetHeader>
            <div className="flex-1 overflow-hidden px-6">
              <HoldingsEditMode
                holdings={editingSnapshot.holdings}
                account={editingSnapshot.account}
                isLoading={false}
                onClose={handleEditClose}
                existingSnapshotDate={editingSnapshot.date}
              />
            </div>
          </SheetContent>
        </Sheet>
      )}

      <AlertDialog open={!!deletingSnapshot} onOpenChange={() => setDeletingSnapshot(null)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>{t("asset:accountHoldings.remove_position_title")}</AlertDialogTitle>
            <AlertDialogDescription>
              {t("asset:accountHoldings.remove_position_description", {
                accountName: deletingSnapshot?.accountName ?? "",
                date: deletingSnapshot?.date
                  ? formatDate(deletingSnapshot.date, dateFormatting)
                  : "",
              })}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel disabled={isDeleting}>{t("common:cancel")}</AlertDialogCancel>
            <AlertDialogAction
              onClick={handleRemovePosition}
              disabled={isDeleting}
              variant="destructive"
            >
              {isDeleting ? t("asset:accountHoldings.removing") : t("asset:accountHoldings.remove")}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  );
}

function formatSource(source: string, t: TFunction): string {
  switch (source) {
    case "MANUAL_ENTRY":
      return t("asset:accountHoldings.source_manual");
    case "CSV_IMPORT":
      return t("asset:accountHoldings.source_csv");
    case "BROKER_IMPORTED":
      return t("asset:accountHoldings.source_broker");
    default:
      return source;
  }
}
