import { profilePreferenceKey } from "@/hooks/use-persistent-state";
import { usesLegacyPreferences } from "@/features/profiles/session";
import { ColumnDef } from "@tanstack/react-table";
import { createContext, useContext, useMemo } from "react";
import { useTranslation } from "react-i18next";
import { useNavigate } from "react-router-dom";

import { TickerAvatar } from "@/components/ticker-avatar";
import { Badge, useAmountFormatting, useDateFormatting } from "@wealthfolio/ui";
import { Item } from "@wealthfolio/ui/components/ui/item";
import { Card } from "@wealthfolio/ui/components/ui/card";
import { DataTable } from "@wealthfolio/ui/components/ui/data-table";
import { DataTableColumnHeader } from "@wealthfolio/ui/components/ui/data-table/data-table-column-header";
import { DataTableFacetedFilterProps } from "@wealthfolio/ui/components/ui/data-table/data-table-faceted-filter";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@wealthfolio/ui/components/ui/dropdown-menu";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { Skeleton } from "@wealthfolio/ui/components/ui/skeleton";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@wealthfolio/ui/components/ui/table";
import { Tooltip, TooltipContent, TooltipTrigger } from "@wealthfolio/ui/components/ui/tooltip";

import { formatOptionSubtitle, parseOccSymbol } from "@/lib/occ-symbol";
import { useSettingsContext } from "@/lib/settings-provider";
import { ASSET_KIND_DISPLAY_NAMES, LatestQuoteSnapshot } from "@/lib/types";
import { formatDate } from "@/lib/utils";
import { getNoQuoteReasonText, isStaleQuote, ParsedAsset } from "./asset-utils";

interface AssetsTableProps {
  assets: ParsedAsset[];
  latestQuotes?: Record<string, LatestQuoteSnapshot>;
  heldAssetIds: Set<string> | null;
  isLoading?: boolean;
  onEdit: (asset: ParsedAsset) => void;
  onDelete: (asset: ParsedAsset) => void;
  onUpdateQuotes: (asset: ParsedAsset) => void;
  onRefetchQuotes: (asset: ParsedAsset) => void;
  isUpdatingQuotes?: boolean;
  isRefetchingQuotes?: boolean;
}

interface QuoteState {
  latestQuotes: Record<string, LatestQuoteSnapshot>;
  isUpdatingQuotes?: boolean;
  isRefetchingQuotes?: boolean;
}

// DataTable renders each `cell` as a component, so new columns remount every cell: an open
// row menu closes and a focused button loses focus. Cells read the quotes and the running
// quote actions from here, so the columns stay the same when these change.
const QuoteStateContext = createContext<QuoteState>({ latestQuotes: {} });

function LatestQuoteCell({ asset }: { asset: ParsedAsset }) {
  const { latestQuotes } = useContext(QuoteStateContext);
  const formatting = useAmountFormatting();
  const dateFormatting = useDateFormatting();
  const { t } = useTranslation();
  const { settings } = useSettingsContext();
  const baseCurrency = settings?.baseCurrency ?? "USD";
  const snapshot = latestQuotes[asset.id];
  const quote = snapshot?.quote;
  const stale = isStaleQuote(snapshot, asset);
  const noQuoteReason = getNoQuoteReasonText(snapshot, asset);

  if (!quote) {
    return (
      <div className="text-end">
        <div className="flex items-center justify-end gap-1.5">
          <Tooltip>
            <TooltipTrigger
              render={
                <Icons.AlertTriangle
                  className="text-warning h-3.5 w-3.5"
                  aria-label={noQuoteReason}
                />
              }
            />
            <TooltipContent>{noQuoteReason}</TooltipContent>
          </Tooltip>
          <span className="text-muted-foreground text-sm">{t("asset:table.no_quotes")}</span>
        </div>
      </div>
    );
  }

  return (
    <div className="text-end">
      <div className="flex items-center justify-end gap-1.5">
        {stale ? (
          <Tooltip>
            <TooltipTrigger
              render={
                <Icons.AlertTriangle
                  className="text-warning h-3.5 w-3.5"
                  aria-label={t("asset:table.quote_behind_aria")}
                />
              }
            />
            <TooltipContent>{t("asset:table.quote_behind_tooltip")}</TooltipContent>
          </Tooltip>
        ) : null}
        <span className="font-semibold tabular-nums">
          {formatting.formatPrice(quote.close, quote.currency ?? asset.quoteCcy ?? baseCurrency)}
        </span>
      </div>
      <div className="text-muted-foreground text-2xs">
        {formatDate(quote.timestamp, dateFormatting)}
      </div>
    </div>
  );
}

function QuoteMenuItems({
  asset,
  onUpdateQuotes,
  onRefetchQuotes,
}: {
  asset: ParsedAsset;
  onUpdateQuotes: (asset: ParsedAsset) => void;
  onRefetchQuotes: (asset: ParsedAsset) => void;
}) {
  const { t } = useTranslation();
  const { isUpdatingQuotes, isRefetchingQuotes } = useContext(QuoteStateContext);
  return (
    <>
      <DropdownMenuItem onClick={() => onUpdateQuotes(asset)} disabled={isUpdatingQuotes}>
        {t("asset:table.update_quotes")}
      </DropdownMenuItem>
      <DropdownMenuItem onClick={() => onRefetchQuotes(asset)} disabled={isRefetchingQuotes}>
        {t("asset:table.refetch_price_history")}
      </DropdownMenuItem>
    </>
  );
}

export function AssetsTable({
  assets,
  latestQuotes = {},
  heldAssetIds,
  isLoading,
  onEdit,
  onDelete,
  onUpdateQuotes,
  onRefetchQuotes,
  isUpdatingQuotes,
  isRefetchingQuotes,
}: AssetsTableProps) {
  const formatting = useAmountFormatting();
  const dateFormatting = useDateFormatting();
  const { t } = useTranslation();
  const navigate = useNavigate();

  const PRICE_STALE_OPTIONS = useMemo(
    () => [
      { label: t("asset:table.filters.up_to_date"), value: "false" },
      { label: t("asset:table.filters.stale"), value: "true" },
    ],
    [t],
  );

  const HOLDING_STATUS_OPTIONS = useMemo(
    () => [
      { label: t("asset:table.filters.current"), value: "true" },
      { label: t("asset:table.filters.past"), value: "false" },
    ],
    [t],
  );

  const columns: ColumnDef<ParsedAsset>[] = useMemo(
    () => [
      {
        id: "symbol",
        accessorFn: (row) => row.displayCode ?? "",
        header: ({ column }) => (
          <DataTableColumnHeader column={column} title={t("asset:table.security")} />
        ),
        size: 220,
        maxSize: 260,
        cell: ({ row }) => {
          const asset = row.original;
          const rawSymbol = asset.displayCode ?? "";
          const parsedOption = parseOccSymbol(rawSymbol);
          const displaySymbol = parsedOption
            ? parsedOption.underlying
            : (asset.displayCode ?? asset.name ?? t("asset:table.unknown"));
          const subtitle = parsedOption
            ? formatOptionSubtitle(parsedOption, asset.quoteCcy, {
                ...formatting,
                ...dateFormatting,
              })
            : (asset.name ?? "—");
          const avatarSymbol = parsedOption ? parsedOption.underlying : rawSymbol;
          return (
            // An Item button: its padding and rounded corners carry the hover, and the
            // negative margin keeps the logo on the cell's padding.
            <Item
              size="xs"
              render={<button type="button" />}
              data-testid={`security-${asset.instrumentType}-${asset.displayCode}`}
              onClick={() => navigate(`/holdings/${encodeURIComponent(asset.id)}`)}
              className="hover:bg-muted/60 group -mx-2 w-full flex-nowrap gap-2.5 border-0 px-2 py-1 text-start"
            >
              <TickerAvatar
                symbol={avatarSymbol}
                exchangeMic={asset.instrumentExchangeMic}
                instrumentType={asset.instrumentType}
                assetId={asset.id}
                className="h-8 w-8 shrink-0"
              />
              <div className="min-w-0 flex-1">
                <div className="group-hover:text-primary flex items-center gap-1.5 leading-tight font-semibold transition-colors">
                  {displaySymbol}
                  {parsedOption ? (
                    <Badge variant="secondary" className="text-2xs">
                      {t("asset:table.option")}
                    </Badge>
                  ) : null}
                </div>
                <div className="text-muted-foreground line-clamp-2 text-xs leading-tight">
                  {subtitle}
                </div>
              </div>
            </Item>
          );
        },
      },
      {
        id: "market",
        header: ({ column }) => (
          <DataTableColumnHeader column={column} title={t("asset:table.market")} />
        ),
        size: 120,
        cell: ({ row }) => {
          const asset = row.original;
          const isManual = asset.quoteMode === "MANUAL";
          return (
            <div className="space-y-0.5">
              <div className="flex items-center gap-1.5 text-sm">
                {asset.exchangeName ? (
                  <>
                    <span className="font-medium">{asset.exchangeName}</span>
                    <span className="text-muted-foreground/50">·</span>
                  </>
                ) : null}
                <span className="text-muted-foreground">{asset.quoteCcy}</span>
              </div>
              {isManual ? (
                <div>
                  <Badge variant="outline" className="text-2xs px-1.5 py-0">
                    {t("asset:table.manual")}
                  </Badge>
                </div>
              ) : null}
            </div>
          );
        },
      },
      {
        id: "name",
        // Search ignores a column whose first row is null, so a missing name becomes "".
        accessorFn: (row) => row.name ?? "",
        header: () => null,
        cell: () => null,
        enableHiding: false,
      },
      {
        accessorKey: "quoteCcy",
        header: () => null,
        cell: () => null,
        enableHiding: false,
      },
      {
        accessorKey: "assetSubClass",
        header: () => null,
        cell: () => null,
        enableHiding: false,
      },
      {
        accessorKey: "quoteMode",
        header: () => null,
        cell: () => null,
        enableHiding: false,
      },
      {
        accessorKey: "kind",
        header: () => null,
        cell: () => null,
        enableHiding: false,
        filterFn: (row, id, value) => {
          const filterValue = value as string[];
          const cellValue = row.getValue(id);
          return filterValue.includes(cellValue as string);
        },
      },
      {
        accessorKey: "isStale",
        header: () => null,
        cell: () => null,
        enableHiding: false,
        filterFn: (row, id, value) => {
          const filterValue = value as string[];
          const cellValue = row.getValue(id);
          return filterValue.includes(cellValue as string);
        },
      },
      {
        accessorKey: "holdingStatus",
        header: () => null,
        cell: () => null,
        enableHiding: false,
        filterFn: (row, id, value) => {
          if (row.getValue(id) == null) return true;
          const filterValue = value as string[];
          const cellValue = row.getValue(id);
          return filterValue.includes(cellValue as string);
        },
      },
      {
        id: "latestQuote",
        header: ({ column }) => (
          <DataTableColumnHeader
            column={column}
            title={t("asset:table.quote")}
            className="text-end"
          />
        ),
        size: 130,
        cell: ({ row }) => <LatestQuoteCell asset={row.original} />,
      },
      {
        id: "actions",
        header: "",
        size: 56,
        minSize: 56,
        cell: ({ row }) => {
          const asset = row.original;
          return (
            <div className="flex justify-end">
              {/* Rows are keyed by position: keyed by the asset, an open menu never
                  acts on another security that a refetch moves into its row. */}
              <DropdownMenu key={asset.id}>
                <DropdownMenuTrigger
                  render={
                    <button
                      type="button"
                      className="hover:bg-muted text-muted-foreground inline-flex h-9 w-9 items-center justify-center rounded-md border transition"
                      aria-label={t("asset:table.open_actions")}
                    />
                  }
                >
                  <Icons.MoreVertical className="h-4 w-4" />
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end">
                  <DropdownMenuItem onClick={() => onEdit(asset)}>
                    {t("asset:table.edit")}
                  </DropdownMenuItem>
                  <DropdownMenuSeparator />
                  <QuoteMenuItems
                    asset={asset}
                    onUpdateQuotes={onUpdateQuotes}
                    onRefetchQuotes={onRefetchQuotes}
                  />
                  <DropdownMenuSeparator />
                  <DropdownMenuItem
                    className="text-destructive focus:text-destructive"
                    onClick={() => onDelete(asset)}
                  >
                    {t("asset:table.delete")}
                  </DropdownMenuItem>
                </DropdownMenuContent>
              </DropdownMenu>
            </div>
          );
        },
      },
    ],
    [dateFormatting, formatting, onDelete, onEdit, onRefetchQuotes, onUpdateQuotes, navigate, t],
  );

  // Build filter options from assets (quoteMode)
  const quoteModeOptions = useMemo(() => {
    const modes = new Set(assets.map((asset) => asset.quoteMode).filter(Boolean));
    return Array.from(modes).map((mode) => ({
      label: mode === "MARKET" ? t("asset:table.filters.auto") : mode,
      value: mode,
    }));
  }, [assets, t]);

  // Build filter options from assets (kind)
  const kindOptions = useMemo(() => {
    const kinds = new Set(assets.map((asset) => asset.kind).filter(Boolean));
    return Array.from(kinds).map((kind) => ({
      label: ASSET_KIND_DISPLAY_NAMES[kind] ?? kind,
      value: kind,
    }));
  }, [assets]);

  const filters: DataTableFacetedFilterProps<ParsedAsset, unknown>[] = useMemo(
    () => [
      {
        id: "holdingStatus",
        title: t("asset:table.filters.portfolio"),
        options: HOLDING_STATUS_OPTIONS,
      },
      {
        id: "kind",
        title: t("asset:table.filters.kind"),
        options: kindOptions,
      },
      {
        id: "quoteMode",
        title: t("asset:table.filters.mode"),
        options: quoteModeOptions,
      },
      {
        id: "isStale",
        title: t("asset:table.filters.market_data"),
        options: PRICE_STALE_OPTIONS,
      },
    ],
    [kindOptions, quoteModeOptions, HOLDING_STATUS_OPTIONS, PRICE_STALE_OPTIONS, t],
  );

  const quoteState = useMemo(
    () => ({ latestQuotes, isUpdatingQuotes, isRefetchingQuotes }),
    [latestQuotes, isUpdatingQuotes, isRefetchingQuotes],
  );

  // Add computed field for stale status to enable filtering
  const assetsWithStaleFlag = useMemo(
    () =>
      assets.map((asset) => ({
        ...asset,
        isStale: isStaleQuote(latestQuotes[asset.id], asset) ? "true" : "false",
        holdingStatus: heldAssetIds == null ? null : heldAssetIds.has(asset.id) ? "true" : "false",
      })),
    [assets, latestQuotes, heldAssetIds],
  );

  if (isLoading) {
    return (
      <div className="flex h-full flex-col">
        <div className="mb-2 shrink-0">
          <Skeleton className="h-10 w-full" />
        </div>
        <Card className="min-h-0 flex-1 overflow-auto">
          <Table>
            <TableHeader className="bg-card sticky top-0 z-10">
              <TableRow>
                <TableHead>{t("asset:table.security")}</TableHead>
                <TableHead>{t("asset:table.market")}</TableHead>
                <TableHead className="text-end">{t("asset:table.quote")}</TableHead>
                <TableHead className="w-10"></TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {Array.from({ length: 6 }).map((_, index) => (
                <TableRow key={index}>
                  <TableCell>
                    <div className="flex items-center gap-2.5 py-1">
                      <Skeleton className="h-8 w-8 rounded-full" />
                      <div className="space-y-1">
                        <Skeleton className="h-4 w-14" />
                        <Skeleton className="h-3 w-28" />
                      </div>
                    </div>
                  </TableCell>
                  <TableCell>
                    <div className="space-y-1">
                      <Skeleton className="h-4 w-20" />
                      <Skeleton className="h-4 w-10" />
                    </div>
                  </TableCell>
                  <TableCell>
                    <div className="flex flex-col items-end gap-1">
                      <Skeleton className="h-4 w-20" />
                      <Skeleton className="h-3 w-24" />
                    </div>
                  </TableCell>
                  <TableCell>
                    <div className="flex justify-end">
                      <Skeleton className="h-8 w-8" />
                    </div>
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </Card>
      </div>
    );
  }

  return (
    <QuoteStateContext value={quoteState}>
      <DataTable
        data={assetsWithStaleFlag}
        columns={columns}
        searchBy="symbol"
        filters={filters}
        defaultColumnVisibility={{
          name: false,
          quoteCcy: false,
          isStale: false,
          holdingStatus: false,
          assetSubClass: false,
          quoteMode: false,
          kind: false,
        }}
        defaultColumnFilters={[{ id: "holdingStatus", value: ["true"] }]}
        defaultSorting={[{ id: "symbol", desc: false }]}
        storageKey={profilePreferenceKey("securities-table-v5")}
        fallbackStorageKey={usesLegacyPreferences() ? "securities-table-v5" : undefined}
        scrollable
      />
    </QuoteStateContext>
  );
}
