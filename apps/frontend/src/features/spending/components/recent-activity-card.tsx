import { useQueries } from "@tanstack/react-query";
import { activityTexts } from "@/lib/activity-utils";
import { useMemo } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";

import { DashboardCard } from "@/components/dashboard-card";
import { QueryKeys } from "@/lib/query-keys";
import { useSettingsContext } from "@/lib/settings-provider";
import { cn } from "@/lib/utils";
import { PrivacyAmount, useDateFormatting } from "@wealthfolio/ui";
import { Item, ItemActions, ItemContent, ItemTitle } from "@wealthfolio/ui/components/ui/item";

import { getActivityAssignments } from "../adapters/cash-activities";
import {
  getActivitySpendingAmount,
  getEffectiveCashActivityType,
  isCashActivityIncome,
} from "../lib/constants";
import { hasPayee, secondaryTexts } from "../lib/transactions-helpers";
import {
  addCalendarDays,
  formatZonedDateKey,
  getZonedDateParts,
  zonedCalendarDateBoundaryToDate,
} from "../lib/timezone";
import type { CashActivity } from "../types/cash-activity";
import { CategoryBadge, ReviewPill, type CategoryMetaMap } from "./category-chips";

const SPENDING_TAXONOMY = "spending_categories";

export function RecentActivityCard({
  activities,
  accountTypeById,
  categoriesMeta,
  toReviewCount = 0,
  toReviewHref,
}: {
  activities: CashActivity[];
  accountTypeById?: Map<string, string>;
  categoriesMeta: CategoryMetaMap;
  toReviewCount?: number;
  /** The transactions `toReviewCount` counts. */
  toReviewHref?: string;
}) {
  const formatting = useDateFormatting();
  const { t } = useTranslation();
  const { settings } = useSettingsContext();
  const timezone = settings?.timezone?.trim() || undefined;
  const recent = useMemo(() => {
    return activities
      .slice()
      .filter((activity) => {
        const accountType = accountTypeById?.get(activity.accountId);
        const activityType = getEffectiveCashActivityType(activity);
        return (
          (getActivitySpendingAmount(activity, accountType) !== 0 ||
            isCashActivityIncome(activityType, accountType, activity.subtype)) &&
          Number.isFinite(new Date(activity.activityDate).getTime())
        );
      })
      .sort((a, b) => b.activityDate.localeCompare(a.activityDate))
      .slice(0, 10);
  }, [activities, accountTypeById]);

  const assignmentQueries = useQueries({
    queries: recent.map((a) => ({
      queryKey: [QueryKeys.SPENDING_TRANSACTIONS, "assignments", a.id],
      queryFn: () => getActivityAssignments(a.id),
      staleTime: 30_000,
    })),
  });

  const badgeByActivityId = useMemo(() => {
    const out = new Map<
      string,
      { name: string; color: string | null; icon: string | null } | null
    >();
    recent.forEach((a, i) => {
      const assignments = assignmentQueries[i]?.data ?? [];
      const spending = assignments.find((x) => x.taxonomyId === SPENDING_TAXONOMY);
      if (!spending) {
        out.set(a.id, null);
        return;
      }
      const meta = categoriesMeta.get(spending.categoryId);
      const topId = meta?.parentId ?? spending.categoryId;
      const top = categoriesMeta.get(topId) ?? meta;
      if (!top) {
        out.set(a.id, null);
        return;
      }
      out.set(a.id, {
        name: top.name,
        color: top.color,
        icon: meta?.icon ?? top.icon,
      });
    });
    return out;
  }, [recent, assignmentQueries, categoriesMeta]);

  const grouped = useMemo(() => {
    const m = new Map<string, typeof recent>();
    for (const a of recent) {
      const dateKey = formatZonedDateKey(new Date(a.activityDate), timezone);
      const arr = m.get(dateKey) ?? [];
      arr.push(a);
      m.set(dateKey, arr);
    }
    return Array.from(m.entries());
  }, [recent, timezone]);

  const now = new Date();
  const todayKey = formatZonedDateKey(now, timezone);
  const yesterdayKey = formatZonedDateKey(
    zonedCalendarDateBoundaryToDate(
      addCalendarDays(getZonedDateParts(now, timezone), -1),
      "start",
      timezone,
    ),
    timezone,
  );
  const dayLabel = (key: string): string => {
    if (key === todayKey) return t("spending:dashboard.today");
    if (key === yesterdayKey) return t("spending:dashboard.yesterday");
    return formatting.formatCalendarDate(key, {
      weekday: "short",
      month: "short",
      day: "numeric",
    });
  };

  return (
    <DashboardCard
      title={t("spending:dashboard.recentActivity")}
      padded={false}
      className="overflow-hidden"
      action={
        <Link
          to={toReviewCount > 0 && toReviewHref ? toReviewHref : "/activities?tab=spending"}
          className="text-muted-foreground hover:text-foreground text-xs underline-offset-4 hover:underline"
        >
          {toReviewCount > 0
            ? t("spending:dashboard.reviewCount", { count: toReviewCount })
            : t("spending:dashboard.viewAll")}
        </Link>
      }
    >
      {recent.length === 0 ? (
        <div className="text-muted-foreground px-4 py-6 text-center text-xs md:px-5">
          {t("spending:dashboard.noRecentActivity")}
        </div>
      ) : (
        grouped.map(([dateKey, items], gi) => (
          <div
            key={dateKey}
            className={cn("px-4 py-3 md:px-5", gi > 0 && "border-border/60 border-t")}
          >
            <div className="text-muted-foreground/70 text-2xs font-semibold tracking-wide uppercase">
              {dayLabel(dateKey)}
            </div>
            {items.map((a) => {
              const texts = activityTexts(a.description, a.notes);
              const payee = hasPayee(a) ? a.payee : null;
              const text = texts.description ?? texts.note ?? "";
              const title = payee?.name ?? text;
              const secondary = secondaryTexts(a, payee);
              const spendingAmount = getActivitySpendingAmount(
                a,
                accountTypeById?.get(a.accountId),
              );
              const isOutflow = spendingAmount > 0;
              const amount =
                spendingAmount === 0 ? parseFloat(a.amount ?? "0") || 0 : Math.abs(spendingAmount);
              const badge = badgeByActivityId.get(a.id);
              const needsReview = a.needsReview || (isOutflow && !badge);

              return (
                // Single transaction row → activities page filtered to this
                // payee (or status=uncategorized when there's no payee +
                // it's flagged for review). Matches the clickable behavior
                // of every neighboring spending widget (ranked bar rows,
                // treemap cells, budget rings) so this row no longer feels
                // like a dead row sandwiched between live ones. An Item link: its
                // padding and rounded corners carry the hover, and the negative
                // margin keeps the payee under the date.
                <Item
                  key={a.id}
                  size="xs"
                  render={
                    <Link
                      to={
                        payee
                          ? `/activities?tab=spending&payees=${encodeURIComponent(payee.id)}`
                          : text
                            ? `/activities?tab=spending&q=${encodeURIComponent(text)}`
                            : needsReview
                              ? "/activities?tab=spending&status=uncategorized"
                              : "/activities?tab=spending"
                      }
                    />
                  }
                  className="-mx-2 flex-nowrap border-0 px-2 py-1.5"
                >
                  <ItemContent className="min-w-0">
                    <ItemTitle
                      dir="auto"
                      className="text-foreground/90 block w-full truncate text-xs font-medium rtl:text-right"
                    >
                      {title || (
                        <span className="text-muted-foreground italic">
                          {t("spending:dashboard.noPayee")}
                        </span>
                      )}
                    </ItemTitle>
                    {secondary && (
                      <span dir="auto" className="text-muted-foreground text-2xs block truncate">
                        {secondary}
                      </span>
                    )}
                  </ItemContent>
                  <ItemActions className="shrink-0 gap-2.5">
                    {badge ? (
                      <CategoryBadge name={badge.name} color={badge.color} icon={badge.icon} />
                    ) : needsReview ? (
                      <ReviewPill label={t("spending:dashboard.uncategorized")} />
                    ) : null}
                    <div
                      className={cn(
                        "shrink-0 text-xs font-semibold tabular-nums",
                        isOutflow ? "text-foreground" : "text-success",
                      )}
                    >
                      {isOutflow ? "−" : "+"}
                      <PrivacyAmount value={amount} currency={a.currency} />
                    </div>
                  </ItemActions>
                </Item>
              );
            })}
          </div>
        ))
      )}
    </DashboardCard>
  );
}
