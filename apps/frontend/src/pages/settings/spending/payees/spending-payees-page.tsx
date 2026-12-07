import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Navigate } from "react-router-dom";

import {
  Button,
  Empty,
  EmptyContent,
  EmptyDescription,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
  Icons,
  Input,
  PrivacyAmount,
  Skeleton,
  useDateFormatting,
} from "@wealthfolio/ui";

import { PayeeAvatar } from "@/features/spending/components/payee-avatar";
import { PayeeDeleteDialog } from "@/features/spending/components/payee-delete-dialog";
import { PayeeMergeDialog } from "@/features/spending/components/payee-merge-dialog";
import { PayeeSheet } from "@/features/spending/components/payee-sheet";
import { PayeeSuggestionsPrompt } from "@/features/spending/components/payee-suggestions";
import { useLookalikePayees, usePayees, usePayeeUsage } from "@/features/spending/hooks/use-payees";
import { useSpendingSettings } from "@/features/spending/hooks/use-spending-settings";
import { searchKey } from "@/features/spending/lib/payee";
import type { Payee, PayeeUsage } from "@/features/spending/types/payee";
import { useNameComparator } from "@/hooks/use-name-comparator";
import { useSettingsContext } from "@/lib/settings-provider";

import { SettingsHeader } from "../../settings-header";
import { SpendingBackLink } from "../components/spending-back-link";

/** Rows shown at first, and added by each "Show more". */
const PAGE_SIZE = 100;

export default function SpendingPayeesPage() {
  const { t } = useTranslation();
  const compareNames = useNameComparator();
  const { settings } = useSettingsContext();
  const baseCurrency = settings?.baseCurrency ?? "USD";
  const { isEnabled, isLoading: settingsLoading } = useSpendingSettings();
  const { data: payees, isLoading, isError, refetch } = usePayees();
  // The totals are extra: the list works while they load, or without them.
  const { data: usage } = usePayeeUsage();
  const { data: lookalikes } = useLookalikePayees();

  const [search, setSearch] = useState("");
  const [limit, setLimit] = useState(PAGE_SIZE);
  const [openId, setOpenId] = useState<string>();
  const [adding, setAdding] = useState(false);
  const [merging, setMerging] = useState<{ source: Payee; target?: Payee }>();
  const [deleting, setDeleting] = useState<Payee>();

  const sorted = useMemo(
    () => [...(payees ?? [])].sort((a, b) => compareNames(a.name, b.name)),
    [payees, compareNames],
  );
  // Of payees that look like one, the most used stays: the others are offered
  // to merge into it, once the counts are known.
  const suggestions = useMemo(() => {
    if (!usage) return [];
    const byId = new Map((payees ?? []).map((payee) => [payee.id, payee]));
    const used = (payee: Payee) => usage?.get(payee.id)?.transactionCount ?? 0;
    return (lookalikes ?? []).flatMap((ids) => {
      const [target, ...sources] = ids
        .flatMap((id) => byId.get(id) ?? [])
        .sort((a, b) => used(b) - used(a) || compareNames(a.name, b.name));
      return target ? sources.map((source) => ({ source, target })) : [];
    });
  }, [payees, lookalikes, usage, compareNames]);
  const needle = searchKey(search);
  const found = sorted.filter((payee) => searchKey(payee.name).includes(needle));
  const open = payees?.find((payee) => payee.id === openId);

  if (!settingsLoading && !isEnabled) {
    return <Navigate to="/settings/spending" replace />;
  }

  const closeSheet = () => {
    setOpenId(undefined);
    setAdding(false);
  };

  return (
    <>
      <div className="space-y-6">
        <SpendingBackLink />
        <SettingsHeader
          heading={t("spending:payees.title")}
          text={t("spending:payees.description")}
          backTo="/settings/spending"
        >
          <Button size="sm" onClick={() => setAdding(true)}>
            <Icons.Plus className="me-2 h-3.5 w-3.5" aria-hidden="true" />
            {t("spending:payees.addAction")}
          </Button>
        </SettingsHeader>

        {isLoading ? (
          <div className="space-y-4">
            <Skeleton className="h-12 w-full" />
            <Skeleton className="h-12 w-full" />
            <Skeleton className="h-12 w-full" />
          </div>
        ) : isError ? (
          <Empty>
            <EmptyHeader>
              <EmptyMedia variant="icon">
                <Icons.AlertTriangle />
              </EmptyMedia>
              <EmptyTitle>{t("spending:payees.loadError")}</EmptyTitle>
            </EmptyHeader>
            <EmptyContent>
              <Button variant="outline" onClick={() => refetch()}>
                {t("common:retry")}
              </Button>
            </EmptyContent>
          </Empty>
        ) : sorted.length === 0 ? (
          <div className="space-y-4">
            <PayeeSuggestionsPrompt />
            <Empty>
              <EmptyHeader>
                <EmptyMedia variant="icon">
                  <Icons.Store />
                </EmptyMedia>
                <EmptyTitle>{t("spending:payees.none")}</EmptyTitle>
                <EmptyDescription>{t("spending:payees.emptyDescription")}</EmptyDescription>
              </EmptyHeader>
            </Empty>
          </div>
        ) : (
          <div className="space-y-4">
            <PayeeSuggestionsPrompt />
            {suggestions.length > 0 && (
              <section className="bg-muted/30 rounded-md border p-4" aria-labelledby="merge-title">
                <h2 id="merge-title" className="text-sm font-medium">
                  {t("spending:payees.suggestionsTitle")}
                </h2>
                <ul className="mt-2 space-y-2">
                  {suggestions.map(({ source, target }) => (
                    <li key={source.id} className="flex items-center justify-between gap-3 text-sm">
                      <span className="min-w-0">
                        {t("spending:payees.suggestion", {
                          name: source.name,
                          target: target.name,
                        })}
                      </span>
                      <Button
                        variant="outline"
                        size="sm"
                        className="shrink-0"
                        aria-label={t("spending:payees.mergeTitle", { name: source.name })}
                        onClick={() => setMerging({ source, target })}
                      >
                        {t("spending:payees.merge")}
                      </Button>
                    </li>
                  ))}
                </ul>
              </section>
            )}

            <div className="relative">
              <Icons.Search
                className="text-muted-foreground/60 absolute start-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2"
                aria-hidden="true"
              />
              <Input
                type="search"
                value={search}
                onChange={(event) => {
                  setSearch(event.target.value);
                  setLimit(PAGE_SIZE);
                }}
                placeholder={t("spending:payees.searchPlaceholder")}
                aria-label={t("spending:payees.searchPlaceholder")}
                className="h-9 ps-8"
              />
            </div>

            {found.length === 0 ? (
              <p className="text-muted-foreground rounded-md border border-dashed py-8 text-center text-sm">
                {t("spending:payees.noMatch")}
              </p>
            ) : (
              <ul className="divide-border divide-y rounded-md border">
                {found.slice(0, limit).map((payee) => (
                  <li key={payee.id}>
                    <PayeeRow
                      payee={payee}
                      usage={usage?.get(payee.id)}
                      currency={baseCurrency}
                      onOpen={() => setOpenId(payee.id)}
                    />
                  </li>
                ))}
              </ul>
            )}
            {found.length > limit && (
              <Button variant="outline" onClick={() => setLimit(limit + PAGE_SIZE)}>
                {t("spending:payees.showMore")}
              </Button>
            )}
          </div>
        )}
      </div>

      {(open || adding) && (
        <PayeeSheet
          key={open?.id}
          payee={open}
          usage={open && usage && (usage.get(open.id) ?? null)}
          baseCurrency={baseCurrency}
          onClose={closeSheet}
          onMerge={(source, target) => setMerging({ source, target })}
          onDelete={setDeleting}
        />
      )}
      {merging && (
        <PayeeMergeDialog
          payee={merging.source}
          targetId={merging.target?.id}
          onClose={() => setMerging(undefined)}
          onMerged={() => {
            setMerging(undefined);
            closeSheet();
          }}
        />
      )}
      {deleting && (
        <PayeeDeleteDialog
          payee={deleting}
          onClose={() => setDeleting(undefined)}
          onDeleted={() => {
            setDeleting(undefined);
            closeSheet();
          }}
        />
      )}
    </>
  );
}

function PayeeRow({
  payee,
  usage,
  currency,
  onOpen,
}: {
  payee: Payee;
  usage?: PayeeUsage;
  currency: string;
  onOpen: () => void;
}) {
  const { t } = useTranslation();
  const { formatDate } = useDateFormatting();
  return (
    <button
      type="button"
      onClick={onOpen}
      className="hover:bg-muted/30 flex w-full items-center gap-3 px-4 py-3 text-start transition-colors"
    >
      <PayeeAvatar payee={payee} className="size-8" />
      <span className="min-w-0 flex-1">
        <span dir="auto" className="block truncate text-sm font-medium rtl:text-right">
          {payee.name}
        </span>
        {usage && (
          <span className="text-muted-foreground block truncate text-xs">
            {t("spending:payees.transactionCount", { count: usage.transactionCount })}
            {" · "}
            {formatDate(usage.lastDate, { month: "short", day: "numeric", year: "numeric" })}
          </span>
        )}
      </span>
      {usage && (
        <span className="shrink-0 text-end text-sm tabular-nums">
          {usage.spent !== 0 && (
            <PrivacyAmount value={usage.spent} currency={currency} className="block" />
          )}
          {usage.income !== 0 && (
            <span className="text-success block">
              +<PrivacyAmount value={usage.income} currency={currency} />
            </span>
          )}
        </span>
      )}
      <Icons.ChevronRight
        className="text-muted-foreground/50 h-4 w-4 shrink-0 rtl:rotate-180"
        aria-hidden="true"
      />
    </button>
  );
}
