import { useIsMobileViewport } from "@/hooks/use-platform";
import type {
  DiagnosticAction,
  EngineActivityIssue,
  FixAction,
  HealthCategory,
  HealthDiagnostic,
  HealthIssue,
  HealthSeverity,
} from "@/lib/types";
import {
  ActionConfirm,
  Badge,
  Button,
  Icons,
  ScrollArea,
  Sheet,
  SheetContent,
  SheetHeader,
  SheetTitle,
  useDateFormatting,
  type ButtonProps,
  type FormattingApi,
  buttonVariants,
  Spinner,
  useNumberFormatting,
} from "@wealthfolio/ui";
import { cn } from "@wealthfolio/ui/lib/utils";
import type { TFunction } from "i18next";
import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";
import {
  translateActivityReason,
  translateDiagnosticText,
  translateHealthAction,
  translateIssueText,
} from "../translate-issue";

interface IssueDetailSheetProps {
  issue: HealthIssue | null;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onDismiss: () => void;
  /** The issue is dismissed: the sheet offers Restore instead of Dismiss. */
  isDismissed: boolean;
  onRestore: () => void;
  isRestoring: boolean;
  onFix: () => void;
  /** Runs a specific fix action from a diagnostic's "How to fix" list. */
  onRunFixAction: (action: FixAction) => void;
  isDismissing: boolean;
  isFixing: boolean;
}

/** Builds a route string from a diagnostic navigate action ({ route, query }). */
function buildDiagnosticRoute(action: Extract<DiagnosticAction, { kind: "navigate" }>): string {
  const query = new URLSearchParams(
    Object.entries(action.query ?? {}).map(([key, value]) => [key, String(value)]),
  ).toString();
  return `${action.route}${query ? `?${query}` : ""}`;
}

const SEVERITY_CONFIG: Record<HealthSeverity, { labelKey: string; color: string }> = {
  INFO: { labelKey: "severity.info", color: "text-muted-foreground" },
  WARNING: { labelKey: "severity.warning", color: "text-warning" },
  ERROR: { labelKey: "severity.error", color: "text-destructive" },
  CRITICAL: { labelKey: "severity.critical", color: "text-destructive" },
};

const CATEGORY_LABEL_KEYS: Record<HealthCategory, { labelKey: string; descriptionKey: string }> = {
  PRICE_STALENESS: {
    labelKey: "detail.categories.priceStaleness.label",
    descriptionKey: "detail.categories.priceStaleness.description",
  },
  FX_INTEGRITY: {
    labelKey: "detail.categories.fxIntegrity.label",
    descriptionKey: "detail.categories.fxIntegrity.description",
  },
  CLASSIFICATION: {
    labelKey: "detail.categories.classification.label",
    descriptionKey: "detail.categories.classification.description",
  },
  DATA_CONSISTENCY: {
    labelKey: "detail.categories.dataConsistency.label",
    descriptionKey: "detail.categories.dataConsistency.description",
  },
  ACCOUNT_CONFIGURATION: {
    labelKey: "detail.categories.accountConfiguration.label",
    descriptionKey: "detail.categories.accountConfiguration.description",
  },
  SETTINGS_CONFIGURATION: {
    labelKey: "detail.categories.settingsConfiguration.label",
    descriptionKey: "detail.categories.settingsConfiguration.description",
  },
};

function getCategoryConfigKeysForIssue(issue: HealthIssue): {
  labelKey: string;
  descriptionKey: string;
} {
  if (issue.category !== "SETTINGS_CONFIGURATION") {
    return CATEGORY_LABEL_KEYS[issue.category];
  }

  if (issue.id.startsWith("timezone_missing:")) {
    return {
      labelKey: "detail.categories.timezoneMissing.label",
      descriptionKey: "detail.categories.timezoneMissing.description",
    };
  }

  if (issue.id.startsWith("timezone_invalid:")) {
    return {
      labelKey: "detail.categories.timezoneInvalid.label",
      descriptionKey: "detail.categories.timezoneInvalid.description",
    };
  }

  if (issue.id.startsWith("timezone_mismatch:")) {
    return {
      labelKey: "detail.categories.timezoneMismatch.label",
      descriptionKey: "detail.categories.timezoneMismatch.description",
    };
  }

  return CATEGORY_LABEL_KEYS.SETTINGS_CONFIGURATION;
}

function buildNavigateActionRoute(
  navigateAction: HealthIssue["navigateAction"],
  queryOverrides: Record<string, string> = {},
): string | null {
  if (!navigateAction) return null;

  const query = new URLSearchParams(
    Object.entries({ ...(navigateAction.query ?? {}), ...queryOverrides }).map(([key, value]) => [
      key,
      String(value),
    ]),
  ).toString();

  return `${navigateAction.route}${query ? `?${query}` : ""}`;
}

function getDetailDate(lines: string[]): string | null {
  const dateLine = lines.find((line) => line.startsWith("Date:"));
  const match = dateLine?.match(/^Date:\s*(\d{4}-\d{2}-\d{2})/);
  return match?.[1] ?? null;
}

function diagnosticCodeFromIssueId(id: string): string {
  const groupingKey = id.includes(":") ? id.slice(0, id.lastIndexOf(":")) : id;
  return groupingKey
    .split(/[^a-zA-Z0-9]+/)
    .filter(Boolean)
    .map((part) => part.toUpperCase())
    .join("_");
}

function isFallbackDiagnosticIssue(issue: HealthIssue, diagnostics: HealthDiagnostic[]): boolean {
  if (diagnostics.length !== 1) return false;
  const [diagnostic] = diagnostics;
  return (
    diagnostic.code === diagnosticCodeFromIssueId(issue.id) &&
    diagnostic.title === issue.title &&
    diagnostic.explanation === issue.message
  );
}

interface DiagnosticGroup {
  key: string;
  diagnostic: HealthDiagnostic;
  diagnostics: HealthDiagnostic[];
}

interface DiagnosticEvidenceRow {
  activityIssue?: EngineActivityIssue;
  key: string;
  label: string;
  value: string;
  detail?: string;
  route?: string;
}

interface PriceDiagnosticAssetGroup {
  key: string;
  label: string;
  dates: string[];
  route?: string;
}

interface DiagnosticActionEntry {
  key: string;
  action: DiagnosticAction;
}

const GENERIC_EVIDENCE_LABELS = new Set([
  "asset",
  "holding",
  "transaction",
  "transfer",
  "account",
  "item",
]);

function groupDiagnostics(diagnostics: HealthDiagnostic[]): DiagnosticGroup[] {
  const groups = new Map<string, DiagnosticGroup>();
  diagnostics.forEach((diagnostic) => {
    const key = JSON.stringify([
      diagnostic.code,
      diagnostic.title,
      diagnostic.explanation,
      diagnostic.messageKey,
      Object.entries(diagnostic.params ?? {}).sort(([a], [b]) => a.localeCompare(b)),
    ]);
    const existing = groups.get(key);
    if (existing) {
      existing.diagnostics.push(diagnostic);
      return;
    }
    groups.set(key, {
      key,
      diagnostic,
      diagnostics: [diagnostic],
    });
  });
  return Array.from(groups.values());
}

function getPrimaryDiagnosticAction(diagnostic: HealthDiagnostic): DiagnosticAction | undefined {
  return diagnostic.actions.find((action) => action.primary) ?? diagnostic.actions[0];
}

function getOrderedDiagnosticActions(diagnostic: HealthDiagnostic): DiagnosticAction[] {
  const primary = diagnostic.actions.filter((action) => action.primary);
  const secondary = diagnostic.actions.filter((action) => !action.primary);
  return [...primary, ...secondary];
}

function stringifyActionPart(value: unknown): string {
  try {
    return JSON.stringify(value ?? null);
  } catch {
    return String(value);
  }
}

function getDiagnosticActionSignature(action: DiagnosticAction): string {
  if (action.kind === "navigate") {
    return `navigate:${action.route}:${action.label}:${stringifyActionPart(action.query)}`;
  }
  return `fix:${action.id}:${action.label}:${stringifyActionPart(action.payload)}`;
}

function getDiagnosticActionEntries(
  diagnostics: HealthDiagnostic[],
  includePrimary: boolean,
): DiagnosticActionEntry[] {
  const seen = new Set<string>();
  return diagnostics.flatMap((diagnostic) =>
    getOrderedDiagnosticActions(diagnostic).flatMap((action) => {
      if (!includePrimary && action.primary) return [];
      const signature = getDiagnosticActionSignature(action);
      if (seen.has(signature)) return [];
      seen.add(signature);
      return [{ key: `${diagnostic.fingerprint}:${signature}`, action }];
    }),
  );
}

function isPriceDateDiagnostic(diagnostic: HealthDiagnostic): boolean {
  return (
    diagnostic.code === "MISSING_MARKET_QUOTE" || diagnostic.code === "MISSING_MANUAL_VALUATION"
  );
}

// The date labels the backend sends. Other labels can be user-entered asset names,
// which may contain the word "date", so match exactly.
const DATE_EVIDENCE_LABELS = new Set(["Date", "Trade date"]);

function isDateEvidence(label: string): boolean {
  return DATE_EVIDENCE_LABELS.has(label);
}

function getEvidenceDisplay(row: HealthDiagnostic["evidence"][number]): {
  label: string;
  value: string;
} {
  if (GENERIC_EVIDENCE_LABELS.has(row.label.toLowerCase())) {
    return { label: row.value, value: row.label };
  }
  return { label: row.label, value: row.value };
}

function buildDiagnosticRows(diagnostic: HealthDiagnostic, t: TFunction): DiagnosticEvidenceRow[] {
  const dateRow = diagnostic.evidence.find((row) => isDateEvidence(row.label));
  const objectRows = diagnostic.evidence.filter((row) => !isDateEvidence(row.label));
  const sourceRows = objectRows.length > 0 ? objectRows : diagnostic.evidence;
  // A diagnostic covering several dates (a holding with no cost basis in
  // several holdings entries) shows the span, not only its first date.
  // It does not depend on the evidence carrying a date row.
  const range = diagnostic.dateRange;
  const span = range && range.start !== range.end ? `${range.start} – ${range.end}` : undefined;

  if (sourceRows.length === 0) {
    const entity = diagnostic.entities[0];
    return [
      {
        key: `${diagnostic.fingerprint}:diagnostic`,
        label: entity?.label ?? translateDiagnosticText(t, diagnostic, "title"),
        value: entity?.kind ?? "",
        detail: span ?? diagnostic.date,
        route: entity?.route,
      },
    ];
  }

  return sourceRows.map((row, index) => {
    const display = getEvidenceDisplay(row);
    return {
      key: `${diagnostic.fingerprint}:${index}:${row.label}:${row.value}`,
      label: display.label,
      value: display.value,
      detail: span ?? (dateRow && dateRow !== row ? dateRow.value : undefined),
      route: row.route,
      activityIssue: row.activityIssue,
    };
  });
}

function compactHealthDate(value: string, formatting: Pick<FormattingApi, "formatDate">): string {
  const date = new Date(`${value}T00:00:00Z`);
  if (Number.isNaN(date.getTime())) return value;
  return formatting.formatDate(date, {
    month: "short",
    day: "numeric",
    year: "numeric",
    timeZone: "UTC",
  });
}

function stripGroupedDateParam(route: string, dates: string[]): string {
  if (dates.length <= 1) return route;
  try {
    const url = new URL(route, "http://localhost");
    url.searchParams.delete("date");
    return `${url.pathname}${url.search}`;
  } catch {
    return route;
  }
}

function summarizePriceDates(
  dates: string[],
  t: TFunction,
  formatting: Pick<FormattingApi, "formatDate">,
): string {
  const uniqueDates = Array.from(new Set(dates)).sort();
  if (uniqueDates.length === 0) return t("health:sheet.priceHistoryNeedsReview");

  if (uniqueDates.length === 1) {
    return t("health:sheet.missingTradingDay", {
      count: 1,
      dates: compactHealthDate(uniqueDates[0], formatting),
    });
  }

  if (uniqueDates.length <= 3) {
    return t("health:sheet.missingTradingDay", {
      count: uniqueDates.length,
      dates: uniqueDates.map((date) => compactHealthDate(date, formatting)).join(", "),
    });
  }

  return t("health:sheet.missingTradingDay", {
    count: uniqueDates.length,
    dates: t("health:sheet.dateRange", {
      from: compactHealthDate(uniqueDates[0], formatting),
      to: compactHealthDate(uniqueDates[uniqueDates.length - 1], formatting),
    }),
  });
}

function buildPriceAssetGroups(
  diagnostics: HealthDiagnostic[],
  t: TFunction,
): PriceDiagnosticAssetGroup[] {
  const groups = new Map<string, PriceDiagnosticAssetGroup>();

  diagnostics.forEach((diagnostic) => {
    const assetEvidence = diagnostic.evidence.find((row) => !isDateEvidence(row.label));
    const dateEvidence = diagnostic.evidence.find((row) => isDateEvidence(row.label));
    const label =
      assetEvidence?.value ??
      diagnostic.entities[0]?.label ??
      translateDiagnosticText(t, diagnostic, "title");
    const route = assetEvidence?.route ?? diagnostic.entities[0]?.route;
    const key = diagnostic.entities.find((entity) => entity.kind === "asset")?.id ?? route ?? label;
    const date = diagnostic.date ?? dateEvidence?.value;
    const existing = groups.get(key);

    if (existing) {
      if (date) existing.dates.push(date);
      if (!existing.route && route) existing.route = route;
      return;
    }

    groups.set(key, {
      key,
      label,
      dates: date ? [date] : [],
      route,
    });
  });

  return Array.from(groups.values()).map((group) => ({
    ...group,
    dates: Array.from(new Set(group.dates)).sort(),
    route: group.route ? stripGroupedDateParam(group.route, group.dates) : undefined,
  }));
}

function isGroupedPriceIssue(diagnosticGroups: DiagnosticGroup[]): boolean {
  return (
    diagnosticGroups.length === 1 &&
    diagnosticGroups[0].diagnostics.length > 1 &&
    diagnosticGroups[0].diagnostics.every(isPriceDateDiagnostic)
  );
}

function priceIssueSummary(diagnosticCount: number, assetCount: number, t: TFunction): string {
  return t("health:sheet.priceIssueSummary", {
    diagnosticCount,
    assetCount,
    dateWord: t("health:sheet.priceDate", { count: diagnosticCount }),
    assetWord: t("health:sheet.investment", { count: assetCount }),
  });
}

interface FixActionButtonProps {
  action: FixAction;
  isFixing: boolean;
  onRun: () => void;
  variant?: ButtonProps["variant"];
  size?: ButtonProps["size"];
  className?: string;
  children: ReactNode;
}

/** A fix button that asks for confirmation first when the action carries a `confirm` message. */
function FixActionButton({
  action,
  isFixing,
  onRun,
  variant,
  size,
  className,
  children,
}: FixActionButtonProps) {
  const { t } = useTranslation();
  const button = (
    <Button
      type="button"
      variant={variant}
      size={size}
      className={className}
      disabled={isFixing}
      onClick={action.confirm ? undefined : onRun}
    >
      {children}
    </Button>
  );
  if (!action.confirm) return button;

  return (
    <ActionConfirm
      confirmTitle={translateHealthAction(t, action)}
      confirmMessage={
        <span className="block max-h-72 overflow-y-auto whitespace-pre-line">{action.confirm}</span>
      }
      confirmButtonText={t("common:confirm")}
      cancelButtonText={t("common:cancel")}
      confirmButtonVariant="default"
      handleConfirm={onRun}
      isPending={isFixing}
      pendingText={t("health:detail.fixConfirm.pendingText")}
      button={button}
    />
  );
}

export function IssueDetailSheet({
  issue,
  open,
  onOpenChange,
  onDismiss,
  isDismissed,
  onRestore,
  isRestoring,
  onFix,
  onRunFixAction,
  isDismissing,
  isFixing,
}: IssueDetailSheetProps) {
  const dateFormatting = useDateFormatting();

  const { t } = useTranslation();
  const isMobile = useIsMobileViewport();
  const numbers = useNumberFormatting();

  if (!issue) return null;

  const severityConfig = SEVERITY_CONFIG[issue.severity];
  const categoryConfigKeys = getCategoryConfigKeysForIssue(issue);
  const navigateActionRoute = buildNavigateActionRoute(issue.navigateAction);
  const diagnostics = issue.diagnostics ?? [];
  const hasDiagnostics = diagnostics.length > 0;
  const diagnosticGroups = groupDiagnostics(diagnostics);
  const isGroupedPrice = isGroupedPriceIssue(diagnosticGroups);
  const hasDiagnosticActions = diagnostics.some((diagnostic) => diagnostic.actions.length > 0);
  const hasActivityEvidence = diagnostics.some((diagnostic) =>
    diagnostic.evidence.some((evidence) => evidence.activityIssue),
  );
  const hasFallbackDiagnostic = isFallbackDiagnosticIssue(issue, diagnostics);
  const shouldRenderDetails = !hasActivityEvidence && (!hasDiagnostics || hasFallbackDiagnostic);
  // With one section, its actions sit in the footer, where a long list of
  // affected items cannot push them out of view.
  const footerActionEntries =
    diagnosticGroups.length === 1 && !isGroupedPrice
      ? getDiagnosticActionEntries(
          diagnosticGroups[0].diagnostics,
          diagnosticGroups[0].diagnostics.length === 1,
        )
      : [];
  const renderDiagnosticAction = ({ key, action }: DiagnosticActionEntry, inFooter: boolean) =>
    action.kind === "navigate" ? (
      <Link
        to={buildDiagnosticRoute(action)}
        key={key}
        className={cn(
          buttonVariants({
            variant: action.primary ? "default" : "outline",
            size: inFooter ? "default" : "sm",
          }),
          inFooter && "w-full",
        )}
      >
        <Icons.ArrowRight className="me-2 h-4 w-4 rtl:rotate-180" />
        {translateHealthAction(t, action)}
      </Link>
    ) : (
      <FixActionButton
        key={key}
        action={action}
        variant={action.primary ? "default" : "outline"}
        size={inFooter ? "default" : "sm"}
        className={inFooter ? "w-full" : undefined}
        isFixing={isFixing}
        onRun={() =>
          onRunFixAction({
            id: action.id,
            label: action.label,
            payload: action.payload,
            confirm: action.confirm,
          })
        }
      >
        {isFixing ? <Spinner className="me-2 h-4 w-4" /> : <Icons.Wand2 className="me-2 h-4 w-4" />}
        {translateHealthAction(t, action)}
      </FixActionButton>
    );
  const detailItems =
    issue.details
      ?.split(/\n\s*\n/)
      .map((detail) => detail.trim())
      .filter(Boolean) ?? [];

  return (
    <Sheet open={open} onOpenChange={onOpenChange}>
      <SheetContent
        side={isMobile ? "bottom" : "inline-end"}
        className={cn(
          "flex flex-col",
          isMobile
            ? "mx-1 h-full rounded-t-4xl [--overlay-max-height:90dvh]"
            : "w-full sm:max-w-xl lg:max-w-2xl",
        )}
      >
        <SheetHeader className="shrink-0 space-y-3 pb-6">
          <div className="flex items-center gap-2 text-xs">
            <span className={cn("font-medium", severityConfig.color)}>
              {t(`health:${severityConfig.labelKey}`)}
            </span>
            <span className="text-muted-foreground">·</span>
            <span className="text-muted-foreground">
              {t(`health:${categoryConfigKeys.labelKey}`)}
            </span>
          </div>
          <SheetTitle className="text-xl leading-tight">
            {translateIssueText(t, issue, "title")}
          </SheetTitle>
          <p className="text-muted-foreground text-sm leading-relaxed">
            {translateIssueText(t, issue, "message")}
          </p>
        </SheetHeader>

        {/* The content fits the sheet, so long evidence rows wrap instead of widening it. */}
        <ScrollArea className="min-h-0 flex-1 [&_[data-slot=scroll-area-content]]:w-full [&_[data-slot=scroll-area-content]]:min-w-0!">
          <div className={cn("space-y-6", !isMobile && "pe-4")}>
            {!hasDiagnostics && issue.affectedItems && issue.affectedItems.length > 0 && (
              <div className="space-y-3">
                <h4 className="text-muted-foreground text-xs font-medium tracking-wide uppercase">
                  {t("health:detail.affectedItems", { count: issue.affectedItems.length })}
                </h4>
                <div className="rounded-md border p-1">
                  {issue.affectedItems.map((item) => (
                    <div key={item.id} className="group">
                      {item.route ? (
                        <Link
                          to={item.route}
                          className="hover:bg-muted flex items-center justify-between gap-2 rounded-md px-2 py-2 transition-colors"
                        >
                          <div className="flex min-w-0 flex-1 items-center gap-2">
                            {item.symbol && (
                              <Badge variant="secondary" className="shrink-0 font-mono text-xs">
                                {item.symbol}
                              </Badge>
                            )}
                            <span className="truncate text-sm">{item.name}</span>
                          </div>
                          <Icons.ChevronRight className="text-muted-foreground h-4 w-4 shrink-0 opacity-0 transition-opacity group-hover:opacity-100 rtl:rotate-180" />
                        </Link>
                      ) : (
                        <div className="flex items-center gap-2 px-2 py-2">
                          {item.symbol && (
                            <Badge variant="secondary" className="shrink-0 font-mono text-xs">
                              {item.symbol}
                            </Badge>
                          )}
                          <span className="truncate text-sm">{item.name}</span>
                        </div>
                      )}
                    </div>
                  ))}
                </div>
              </div>
            )}

            {(issue.affectedCount > 0 ||
              (issue.affectedMvPct != null && issue.affectedMvPct > 0)) &&
              !issue.affectedItems &&
              !isGroupedPrice && (
                <div className="space-y-3">
                  <h4 className="text-muted-foreground text-xs font-medium tracking-wide uppercase">
                    {t("health:detail.impact")}
                  </h4>
                  <div className="grid grid-cols-2 gap-4">
                    {issue.affectedCount > 0 && (
                      <div>
                        <p className="text-2xl font-semibold tabular-nums">{issue.affectedCount}</p>
                        <p className="text-muted-foreground text-xs">
                          {t("health:detail.affectedItemsCount")}
                        </p>
                      </div>
                    )}
                    {issue.affectedMvPct != null && issue.affectedMvPct > 0 && (
                      <div>
                        <p className="text-2xl font-semibold tabular-nums">
                          {numbers.formatPercent(issue.affectedMvPct, { digits: 1 })}
                        </p>
                        <p className="text-muted-foreground text-xs">
                          {t("health:detail.portfolioImpact")}
                        </p>
                      </div>
                    )}
                  </div>
                </div>
              )}

            {hasDiagnostics && (
              <div className="space-y-4">
                {diagnosticGroups.map((group) => {
                  const shouldGroupByAsset =
                    group.diagnostics.length > 1 && group.diagnostics.every(isPriceDateDiagnostic);
                  const priceAssetGroups = shouldGroupByAsset
                    ? buildPriceAssetGroups(group.diagnostics, t)
                    : [];
                  const actionEntries =
                    shouldGroupByAsset || footerActionEntries.length > 0
                      ? []
                      : getDiagnosticActionEntries(
                          group.diagnostics,
                          group.diagnostics.length === 1,
                        );

                  return (
                    <div key={group.key} className="space-y-3">
                      <div className="space-y-1">
                        <div className="flex flex-wrap items-baseline justify-between gap-2">
                          <p className="text-sm font-medium">
                            {shouldGroupByAsset
                              ? t("health:sheet.pricesByInvestment")
                              : hasActivityEvidence && hasFallbackDiagnostic
                                ? translateIssueText(t, issue, "title")
                                : translateDiagnosticText(t, group.diagnostic, "title")}
                          </p>
                          {shouldGroupByAsset && (
                            <p className="text-muted-foreground text-xs">
                              {priceIssueSummary(
                                group.diagnostics.length,
                                priceAssetGroups.length,
                                t,
                              )}
                            </p>
                          )}
                        </div>
                        {!shouldGroupByAsset && (
                          <p className="text-muted-foreground text-xs leading-relaxed">
                            {hasActivityEvidence && hasFallbackDiagnostic
                              ? translateIssueText(t, issue, "message")
                              : translateDiagnosticText(t, group.diagnostic, "explanation")}
                          </p>
                        )}
                        {shouldGroupByAsset && (
                          <p className="text-muted-foreground text-xs leading-relaxed">
                            {t("health:sheet.pricesByInvestmentHint")}
                          </p>
                        )}
                      </div>

                      <div className="divide-y overflow-hidden rounded-md border">
                        {shouldGroupByAsset
                          ? priceAssetGroups.map((assetGroup) => {
                              const row = (
                                <div className="flex items-center justify-between gap-3 px-3 py-2">
                                  <div className="min-w-0">
                                    <p className="truncate text-sm">{assetGroup.label}</p>
                                    <p className="text-muted-foreground mt-0.5 truncate text-xs">
                                      {summarizePriceDates(assetGroup.dates, t, dateFormatting)}
                                    </p>
                                  </div>
                                  {assetGroup.route && (
                                    <Icons.ChevronRight className="text-muted-foreground h-4 w-4 shrink-0 rtl:rotate-180" />
                                  )}
                                </div>
                              );

                              return assetGroup.route ? (
                                <Link
                                  key={assetGroup.key}
                                  to={assetGroup.route}
                                  className="hover:bg-muted/40 block transition-colors"
                                >
                                  {row}
                                </Link>
                              ) : (
                                <div key={assetGroup.key}>{row}</div>
                              );
                            })
                          : group.diagnostics.flatMap((diagnostic) => {
                              const action = getPrimaryDiagnosticAction(diagnostic);
                              const rows = buildDiagnosticRows(diagnostic, t);
                              return rows.map((evidenceRow) => {
                                // An asset row whose provider is off still opens the
                                // asset; Market data settings stay in the footer.
                                const rowRoute =
                                  action?.kind === "navigate" &&
                                  rows.length === 1 &&
                                  diagnostic.code !== "PREFERRED_PROVIDER_TURNED_OFF"
                                    ? buildDiagnosticRoute(action)
                                    : evidenceRow.route;
                                const row = (
                                  <div className="flex items-center justify-between gap-3 px-3 py-2">
                                    <div className="min-w-0">
                                      <p className="text-sm break-words whitespace-normal">
                                        {evidenceRow.label}
                                      </p>
                                      <div className="text-muted-foreground mt-0.5 flex min-w-0 flex-wrap items-center gap-x-2 gap-y-0.5 text-xs">
                                        {evidenceRow.activityIssue ? (
                                          <span className="break-all">
                                            {t("health:activityReasons.activity_id", {
                                              id: evidenceRow.activityIssue.activityId,
                                            })}
                                          </span>
                                        ) : (
                                          evidenceRow.value && (
                                            <span className="min-w-0 break-words">
                                              {evidenceRow.value}
                                            </span>
                                          )
                                        )}
                                        {evidenceRow.detail && (
                                          <span className="font-mono tabular-nums">
                                            {evidenceRow.detail}
                                          </span>
                                        )}
                                      </div>
                                      {evidenceRow.activityIssue && (
                                        <p className="text-muted-foreground mt-1 text-sm break-words whitespace-normal">
                                          {translateActivityReason(t, evidenceRow.activityIssue, {
                                            ...dateFormatting,
                                            ...numbers,
                                          })}
                                        </p>
                                      )}
                                    </div>
                                    {rowRoute && (
                                      <Icons.ChevronRight className="text-muted-foreground h-4 w-4 shrink-0 rtl:rotate-180" />
                                    )}
                                  </div>
                                );

                                return rowRoute ? (
                                  <Link
                                    key={evidenceRow.key}
                                    to={rowRoute}
                                    className="hover:bg-muted/40 block transition-colors"
                                  >
                                    {row}
                                  </Link>
                                ) : (
                                  <div key={evidenceRow.key}>{row}</div>
                                );
                              });
                            })}
                      </div>

                      {actionEntries.length > 0 && (
                        <div className="flex flex-wrap gap-2">
                          {actionEntries.map((entry) => renderDiagnosticAction(entry, false))}
                        </div>
                      )}
                    </div>
                  );
                })}
              </div>
            )}

            {shouldRenderDetails && detailItems.length > 0 && (
              <div className="space-y-2">
                <h4 className="text-muted-foreground text-xs font-medium tracking-wide uppercase">
                  {t("health:detail.details")}
                </h4>
                <div className="space-y-2">
                  {detailItems.map((detail, index) => {
                    const lines = detail.split("\n").filter(Boolean);
                    const [title, ...body] = lines;
                    const detailDate = getDetailDate(lines);
                    const detailRoute =
                      detailDate && issue.navigateAction?.route === "/activities"
                        ? buildNavigateActionRoute(issue.navigateAction, {
                            from: detailDate,
                            to: detailDate,
                          })
                        : null;
                    const detailContent = (
                      <div
                        className={cn(
                          "bg-muted/20 rounded-md border px-3 py-2",
                          detailRoute && "hover:bg-muted/40 transition-colors",
                        )}
                      >
                        <div className="flex items-start justify-between gap-3">
                          <div>
                            {title && <p className="text-sm font-medium">{title}</p>}
                            {body.map((line, lineIndex) => {
                              const isDateLine = line.startsWith("Date:");
                              return (
                                <p
                                  key={`${line}-${lineIndex}`}
                                  className={cn(
                                    "mt-1 text-sm",
                                    isDateLine
                                      ? "text-foreground font-mono tabular-nums"
                                      : "text-muted-foreground",
                                  )}
                                >
                                  {line}
                                </p>
                              );
                            })}
                          </div>
                          {detailRoute && (
                            <Icons.ChevronRight className="text-muted-foreground mt-1 h-4 w-4 shrink-0 rtl:rotate-180" />
                          )}
                        </div>
                      </div>
                    );
                    return detailRoute ? (
                      <Link key={`${title}-${index}`} to={detailRoute} className="block">
                        {detailContent}
                      </Link>
                    ) : (
                      <div key={`${title}-${index}`}>{detailContent}</div>
                    );
                  })}
                </div>
              </div>
            )}

            {!isGroupedPrice && (
              <div className="space-y-2 border-t pt-6">
                <h4 className="text-muted-foreground text-xs font-medium tracking-wide uppercase">
                  {t("health:detail.aboutThisIssue")}
                </h4>
                <p className="text-muted-foreground text-sm">
                  {t(`health:${categoryConfigKeys.descriptionKey}`)}
                </p>
              </div>
            )}
          </div>
        </ScrollArea>

        <div className="shrink-0 space-y-2 border-t pt-4">
          {footerActionEntries.map((entry) => renderDiagnosticAction(entry, true))}

          {issue.fixAction && !hasDiagnosticActions && (
            <FixActionButton
              action={issue.fixAction}
              isFixing={isFixing}
              onRun={onFix}
              className="w-full"
            >
              {isFixing ? (
                <Spinner className="me-2 h-4 w-4" />
              ) : (
                <Icons.Wand2 className="me-2 h-4 w-4" />
              )}
              {translateHealthAction(t, issue.fixAction)}
            </FixActionButton>
          )}

          {issue.navigateAction && !hasDiagnosticActions && (
            <Link
              to={navigateActionRoute ?? issue.navigateAction.route}
              className={cn(buttonVariants({ variant: "outline" }), "w-full")}
            >
              <Icons.ArrowRight className="me-2 h-4 w-4 rtl:rotate-180" />
              {translateHealthAction(t, issue.navigateAction)}
            </Link>
          )}

          {isDismissed ? (
            <>
              <p className="text-muted-foreground text-center text-xs">
                {t("health:dismissed.note")}
              </p>
              <Button
                variant="ghost"
                className="text-muted-foreground w-full"
                onClick={onRestore}
                disabled={isRestoring}
              >
                {isRestoring ? (
                  <Spinner className="me-2 h-4 w-4" />
                ) : (
                  <Icons.Undo className="me-2 h-4 w-4" />
                )}
                {t("health:actions.restore")}
              </Button>
            </>
          ) : (
            <ActionConfirm
              confirmTitle={t("health:detail.dismissConfirm.title")}
              confirmMessage={t("health:detail.dismissConfirm.message")}
              confirmButtonText={t("health:detail.dismiss")}
              confirmButtonVariant="default"
              handleConfirm={onDismiss}
              isPending={isDismissing}
              pendingText={t("health:detail.dismissConfirm.pendingText")}
              button={
                <Button variant="ghost" className="text-muted-foreground w-full">
                  <Icons.EyeOff className="me-2 h-4 w-4" />
                  {t("health:detail.dismiss")}
                </Button>
              }
            />
          )}
        </div>
      </SheetContent>
    </Sheet>
  );
}
