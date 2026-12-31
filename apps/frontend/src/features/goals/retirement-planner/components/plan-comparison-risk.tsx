import { useQuery } from "@tanstack/react-query";
import { Button, cn, Icons, useNumberFormatting } from "@wealthfolio/ui";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { compareRetirementMarketRisk, replayRetirementMarketPath } from "@/adapters";
import { QueryKeys } from "@/lib/query-keys";
import type { MarketPathYear, MarketRiskSummary, RetirementProposal } from "@/lib/types";

/** The paths a proposal is tested on: the What If page's own simulation, by default. */
export const MARKET_TEST_PATHS = 5_000;

interface Props {
  goalId: string;
  proposal: RetirementProposal;
  /** What the comparison on screen was worked out from. A test belongs to one basis. */
  basisKey: string;
  /** Whether that comparison is on screen and up to date. */
  ready: boolean;
  money: (value: number) => string;
}

/**
 * The saved plan and the proposal on the same market paths, run when asked for. It
 * stands apart from the comparison above: a test that fails leaves that one as it is.
 */
export function PlanComparisonRisk({ goalId, proposal, basisKey, ready, money }: Props) {
  const { t } = useTranslation();
  const numbers = useNumberFormatting();
  const testKey = JSON.stringify([basisKey, proposal]);
  // The test that was asked for, and the path that is open, each for one proposal.
  const [asked, setAsked] = useState<string | null>(null);
  const [openPath, setOpenPath] = useState<{ test: string; path: number } | null>(null);
  const path = openPath?.test === testKey ? openPath.path : null;
  // What is being typed into the path number, until it is a path or the field is left.
  const [typedPath, setTypedPath] = useState<string | null>(null);

  // Never fetched on its own: only the button runs it, also after a failure.
  const risk = useQuery({
    queryKey: [QueryKeys.RETIREMENT_MARKET_RISK, goalId, testKey],
    queryFn: () => compareRetirementMarketRisk(goalId, proposal, MARKET_TEST_PATHS),
    enabled: false,
    retry: false,
  });
  const replay = useQuery({
    queryKey: [QueryKeys.RETIREMENT_MARKET_PATH, goalId, testKey, path],
    queryFn: () => replayRetirementMarketPath(goalId, proposal, path ?? 0),
    enabled: ready && path !== null,
    retry: false,
    staleTime: 5 * 60 * 1000,
    // While another path of the same test loads, the last one stays up, dimmed.
    placeholderData: (previous, previousQuery) =>
      previousQuery?.queryKey[2] === testKey ? previous : undefined,
  });

  const result = asked === testKey ? risk.data : undefined;
  const share = (count: number, summary: MarketRiskSummary) =>
    numbers.formatPercent(count / summary.paths, { digits: 1 });
  const count = (value: number) => numbers.formatDecimal(value);
  const none = t("goals:comparison.none");

  const row = (label: string, value: (summary: MarketRiskSummary) => string) =>
    result && (
      <tr className="border-border border-t">
        <th scope="row" className="py-1.5 text-start font-normal">
          {label}
        </th>
        <td className="py-1.5 text-end tabular-nums">{value(result.saved)}</td>
        <td className="py-1.5 text-end tabular-nums">{value(result.proposal)}</td>
      </tr>
    );
  const startsVary =
    !!result && [result.saved, result.proposal].some((summary) => summary.onTime !== summary.paths);

  const years = replay.data;
  const retiresAt = (rows: MarketPathYear[]) => rows.find((year) => year.retired)?.age;
  const lastYear = (rows: MarketPathYear[]) => rows[rows.length - 1];
  const showPath = (next: number) =>
    setOpenPath({ test: testKey, path: Math.min(Math.max(next, 0), MARKET_TEST_PATHS - 1) });
  // A plan saving through a year and one retired in it draw the same shock on
  // different expected returns, so their returns for that year differ.
  const returnsDiffer =
    !!years &&
    years.saved.some((year, index) => year.annualReturn !== years.proposal[index]?.annualReturn);

  return (
    <div className="border-border space-y-3 border-t pt-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h3 className="text-sm font-semibold">{t("goals:comparison.risk.heading")}</h3>
        <Button
          variant="outline"
          size="sm"
          onClick={() => {
            setAsked(testKey);
            void risk.refetch();
          }}
          disabled={!ready || risk.isFetching}
        >
          {risk.isFetching
            ? t("goals:comparison.risk.running")
            : risk.isError && asked === testKey
              ? t("goals:comparison.risk.retry")
              : t("goals:comparison.risk.run")}
        </Button>
      </div>
      <p className="text-muted-foreground text-xs">
        {t("goals:comparison.risk.description", { paths: count(MARKET_TEST_PATHS) })}
      </p>

      {risk.isError && asked === testKey && !risk.isFetching && (
        <p
          role="alert"
          className="bg-warning-subtle text-warning-subtle-foreground rounded-md px-2.5 py-1.5 text-xs leading-snug"
        >
          {t("goals:comparison.risk.error")}
        </p>
      )}

      {result && (
        <>
          <table className="w-full table-fixed text-sm">
            <thead>
              <tr>
                <th />
                <th
                  scope="col"
                  className="text-muted-foreground w-28 pb-1.5 text-end font-normal sm:w-36"
                >
                  {t("goals:comparison.saved_plan")}
                </th>
                <th
                  scope="col"
                  className="text-muted-foreground w-28 pb-1.5 text-end font-normal sm:w-36"
                >
                  {t("goals:comparison.proposal")}
                </th>
              </tr>
            </thead>
            <tbody>
              {row(t("goals:comparison.risk.paid_in_full"), (summary) =>
                share(summary.paidInFull, summary),
              )}
              {startsVary &&
                row(t("goals:comparison.risk.on_time"), (summary) =>
                  share(summary.onTime, summary),
                )}
              {startsVary &&
                row(t("goals:comparison.risk.delayed"), (summary) =>
                  share(summary.delayed, summary),
                )}
              {startsVary &&
                row(t("goals:comparison.risk.never_started"), (summary) =>
                  share(summary.neverStarted, summary),
                )}
              {row(t("goals:comparison.risk.with_unpaid"), (summary) =>
                share(summary.withUnpaid, summary),
              )}
              {row(t("goals:comparison.risk.first_unpaid_age"), (summary) =>
                summary.typicalFirstUnpaidAge == null
                  ? none
                  : t("goals:dashboard.age_label", { age: summary.typicalFirstUnpaidAge }),
              )}
              {row(t("goals:comparison.risk.unpaid_years"), (summary) =>
                summary.typicalUnpaidYears == null ? none : count(summary.typicalUnpaidYears),
              )}
              {row(t("goals:comparison.risk.unpaid_amount"), (summary) =>
                summary.typicalUnpaidToday == null ? none : money(summary.typicalUnpaidToday),
              )}
              {row(t("goals:comparison.risk.close"), (summary) => money(summary.closeToday.p50))}
            </tbody>
          </table>
          <p className="text-sm" aria-live="polite">
            {t("goals:comparison.risk.paired", {
              gained: count(result.gained),
              lost: count(result.lost),
              paths: count(result.saved.paths),
            })}
          </p>
          <p className="text-muted-foreground text-xs">{t("goals:comparison.risk.typical_note")}</p>

          {path === null ? (
            <Button
              variant="outline"
              size="sm"
              onClick={() => showPath(result.proposal.unpaidPath ?? result.saved.unpaidPath ?? 0)}
            >
              {t("goals:comparison.risk.show_path")}
            </Button>
          ) : (
            <div className="space-y-2">
              <div className="flex flex-wrap items-center gap-2">
                <label className="flex items-center gap-2 text-sm font-semibold">
                  {t("goals:comparison.risk.path")}
                  <input
                    type="number"
                    inputMode="numeric"
                    min={1}
                    max={MARKET_TEST_PATHS}
                    value={typedPath ?? path + 1}
                    onChange={(event) => {
                      const text = event.target.value;
                      const next = Number(text);
                      const isPath =
                        Number.isInteger(next) && next >= 1 && next <= MARKET_TEST_PATHS;
                      setTypedPath(isPath ? null : text);
                      if (isPath) showPath(next - 1);
                    }}
                    onBlur={() => setTypedPath(null)}
                    className="border-input bg-background h-8 w-20 rounded-md border px-2 text-end text-sm font-normal tabular-nums"
                  />
                </label>
                <span className="text-muted-foreground text-xs">
                  {t("goals:comparison.risk.path_of", { paths: count(MARKET_TEST_PATHS) })}
                </span>
                <div className="ms-auto flex items-center gap-1">
                  <Button
                    variant="ghost"
                    size="icon"
                    className="h-7 w-7"
                    aria-label={t("goals:comparison.risk.previous_path")}
                    disabled={path === 0}
                    onClick={() => showPath(path - 1)}
                  >
                    <Icons.ChevronLeft className="h-3.5 w-3.5 rtl:rotate-180" />
                  </Button>
                  <Button
                    variant="ghost"
                    size="icon"
                    className="h-7 w-7"
                    aria-label={t("goals:comparison.risk.next_path")}
                    disabled={path === MARKET_TEST_PATHS - 1}
                    onClick={() => showPath(path + 1)}
                  >
                    <Icons.ChevronRight className="h-3.5 w-3.5 rtl:rotate-180" />
                  </Button>
                  <Button variant="ghost" size="sm" onClick={() => setOpenPath(null)}>
                    {t("goals:comparison.risk.hide_path")}
                  </Button>
                </div>
              </div>

              {replay.isError && (
                <p
                  role="alert"
                  className="bg-warning-subtle text-warning-subtle-foreground rounded-md px-2.5 py-1.5 text-xs leading-snug"
                >
                  {t("goals:comparison.risk.path_error")}
                </p>
              )}
              {years && !replay.isError && (
                <>
                  <p className="text-muted-foreground text-xs">
                    {t("goals:comparison.risk.path_note")}
                  </p>
                  <div
                    className={cn(
                      "max-h-80 overflow-auto",
                      replay.isPlaceholderData && "opacity-50",
                    )}
                    tabIndex={0}
                  >
                    <table className="w-full text-sm">
                      <thead className="bg-card sticky top-0">
                        <tr className="text-muted-foreground text-xs">
                          <th scope="col" className="py-1.5 text-start font-normal">
                            {t("goals:comparison.risk.col_age")}
                          </th>
                          <th scope="col" className="py-1.5 ps-3 text-end font-normal">
                            {returnsDiffer
                              ? t("goals:comparison.risk.col_saved_return")
                              : t("goals:comparison.risk.col_return")}
                          </th>
                          <th scope="col" className="py-1.5 ps-3 text-end font-normal">
                            {t("goals:comparison.risk.col_saved_start")}
                          </th>
                          <th scope="col" className="py-1.5 ps-3 text-end font-normal">
                            {t("goals:comparison.risk.col_saved_unpaid")}
                          </th>
                          {returnsDiffer && (
                            <th scope="col" className="py-1.5 ps-3 text-end font-normal">
                              {t("goals:comparison.risk.col_proposal_return")}
                            </th>
                          )}
                          <th scope="col" className="py-1.5 ps-3 text-end font-normal">
                            {t("goals:comparison.risk.col_proposal_start")}
                          </th>
                          <th scope="col" className="py-1.5 ps-2 text-end font-normal">
                            {t("goals:comparison.risk.col_proposal_unpaid")}
                          </th>
                        </tr>
                      </thead>
                      <tbody>
                        {years.saved.map((saved, index) => {
                          const proposed = years.proposal[index];
                          const unpaid = (year: MarketPathYear | undefined) =>
                            year && year.unpaidToday > 0 ? (
                              <span className="text-destructive font-semibold">
                                {money(year.unpaidToday)}
                              </span>
                            ) : (
                              "—"
                            );
                          return (
                            <tr key={saved.age} className="border-border border-t tabular-nums">
                              <th scope="row" className="py-1 text-start font-normal">
                                {saved.age}
                              </th>
                              <td className="py-1 ps-3 text-end">
                                {numbers.formatPercent(saved.annualReturn, { digits: 1 })}
                              </td>
                              <td className="py-1 ps-3 text-end">{money(saved.openingToday)}</td>
                              <td className="py-1 ps-3 text-end">{unpaid(saved)}</td>
                              {returnsDiffer && (
                                <td className="py-1 ps-3 text-end">
                                  {proposed
                                    ? numbers.formatPercent(proposed.annualReturn, { digits: 1 })
                                    : "—"}
                                </td>
                              )}
                              <td className="py-1 ps-3 text-end">
                                {proposed ? money(proposed.openingToday) : "—"}
                              </td>
                              <td className="py-1 ps-2 text-end">{unpaid(proposed)}</td>
                            </tr>
                          );
                        })}
                      </tbody>
                    </table>
                  </div>
                  <table className="w-full table-fixed text-sm">
                    <tbody>
                      {(
                        [
                          [
                            t("goals:comparison.retirement_starts"),
                            (rows: MarketPathYear[]) => {
                              const age = retiresAt(rows);
                              return age === undefined
                                ? t("goals:comparison.never")
                                : t("goals:dashboard.age_label", { age });
                            },
                          ],
                          [
                            t("goals:comparison.risk.path_close"),
                            (rows: MarketPathYear[]) => money(lastYear(rows)?.closeToday ?? 0),
                          ],
                        ] as const
                      ).map(([label, value]) => (
                        <tr key={label} className="border-border border-t">
                          <th scope="row" className="py-1.5 text-start font-normal">
                            {label}
                          </th>
                          <td className="w-28 py-1.5 text-end tabular-nums sm:w-36">
                            {value(years.saved)}
                          </td>
                          <td className="w-28 py-1.5 text-end tabular-nums sm:w-36">
                            {value(years.proposal)}
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </>
              )}
            </div>
          )}
        </>
      )}
    </div>
  );
}
