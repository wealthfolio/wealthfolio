import { usePersistentState } from "@/hooks/use-persistent-state";
import { useSettingsContext } from "@/lib/settings-provider";
import { generateId } from "@/lib/id";
import { formatZonedDateKey } from "@/features/spending/lib/timezone";
import { parseLocalDate } from "@/lib/utils";
import { GoalFundingEditor } from "@/features/goals/components/goal-funding-editor";
import {
  DEFAULT_RETURN_SLIDER_MAX,
  RATE_SLIDER_INCREMENT,
  HIGH_RETURN_WARNING_THRESHOLD,
} from "@/features/goals/components/goal-lever-constants";
import {
  GoalLeverRow as LeverRow,
  rateSliderMaxFor,
  sliderMaxFor,
} from "@/features/goals/components/goal-lever-row";
import type { RetirementOverview } from "@/lib/types";
import {
  AnimatedToggleGroup,
  Button,
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  Input,
  useNumericDraft,
  useNumberFormatting,
} from "@wealthfolio/ui";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { Switch } from "@wealthfolio/ui/components/ui/switch";
import { Tooltip, TooltipContent, TooltipTrigger } from "@wealthfolio/ui/components/ui/tooltip";
import type { TFunction } from "i18next";
import { useCallback, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { DEFAULT_DC_PAYOUT_ESTIMATE_RATE } from "../lib/constants";
import {
  incomeAgeRangeLabel,
  incomeEndAge,
  incomeStreamMonthlyAmount,
  payoutPhaseReturn,
  planAccumulationReturn,
  type PlannerMode,
} from "../lib/dashboard-math";
import {
  createExpenseItem,
  countsWhileSaving,
  endsBeforeRetirement,
  expenseAgeRangeLabel,
  expenseItems,
  isOneTime,
  overBeforeRetirementLabel,
  withoutStaleSavingMarker,
  totalMonthlyExpenseAtAge,
} from "../lib/expense-items";
import {
  ageFromBirthYearMonth,
  inferBirthYearMonthFromAge,
  normalizeDashboardRetirementPlan,
  planCalendar,
  yearOfRow,
} from "../lib/plan-adapter";
import type {
  ExpenseItem,
  InvestmentAssumptions,
  PayoutMode,
  RetirementIncomeStream,
  RetirementPlan,
  TaxProfile,
} from "../types";
import { usePrivateAmountFormatting } from "../hooks/use-private-amount-formatting";

const DEFAULT_INFLATION_SLIDER_MAX = 0.06;
const DEFAULT_FEE_SLIDER_MAX = 0.03;
const DEFAULT_VOLATILITY_SLIDER_MAX = 0.5;
const DEFAULT_CONTRIBUTION_GROWTH_SLIDER_MAX = 0.1;
// Keep hard caps in sync with validate_retirement_plan in crates/core/src/goals/goals_service.rs.
const MIN_RETIREMENT_RETURN = -0.2;
const MAX_RETIREMENT_RETURN = 0.5;
const MAX_RETIREMENT_INFLATION = 0.2;
const MAX_RETIREMENT_FEE = 0.1;
const MAX_RETIREMENT_VOLATILITY = 1;
const MAX_RETIREMENT_CONTRIBUTION_GROWTH = 0.25;
const MAX_RETIREMENT_INCOME_GROWTH = 0.2;
const MAX_RETIREMENT_DC_PAYOUT_RATE = 0.25;
const FEE_SLIDER_INCREMENT = 0.01;
const VOLATILITY_SLIDER_INCREMENT = 0.1;
const CONTRIBUTION_GROWTH_SLIDER_INCREMENT = 0.05;
const DEFAULT_DC_PAYOUT_SLIDER_MAX = 0.1;
const HIGH_INFLATION_WARNING_THRESHOLD = DEFAULT_INFLATION_SLIDER_MAX;
const HIGH_FEE_WARNING_THRESHOLD = DEFAULT_FEE_SLIDER_MAX;
const HIGH_VOLATILITY_WARNING_THRESHOLD = DEFAULT_VOLATILITY_SLIDER_MAX;
const HIGH_CONTRIBUTION_GROWTH_WARNING_THRESHOLD = DEFAULT_CONTRIBUTION_GROWTH_SLIDER_MAX;

/** Read-only label:value row */
function InfoLabel({ label, children }: { label: string; children: React.ReactNode }) {
  const { t } = useTranslation();
  return (
    <span className="inline-flex items-center gap-1">
      <span>{label}</span>
      <Tooltip>
        <TooltipTrigger
          render={
            <button
              type="button"
              className="text-muted-foreground/70 hover:text-foreground inline-flex rounded-full transition-colors"
              aria-label={t("goals:sidebar.more_info_about", { label })}
            />
          }
        >
          <Icons.Info className="h-3 w-3" />
        </TooltipTrigger>
        <TooltipContent className="max-w-xs text-xs">{children}</TooltipContent>
      </Tooltip>
    </span>
  );
}

function ConfigRow({ label, children }: { label: React.ReactNode; children: React.ReactNode }) {
  return (
    <div className="flex items-center justify-between gap-2 py-2.5 first:pt-1 last:pb-1">
      <span className="text-foreground/85 text-sm">{label}</span>
      <span className="text-end text-sm font-semibold tabular-nums">{children}</span>
    </div>
  );
}

/** Sidebar monthly row: name + age-range meta on the left, big amount + /mo on the right. */
function SidebarMonthlyRow({
  label,
  meta,
  amount,
  currency,
  suffix,
}: {
  label: string;
  meta?: string;
  amount: number;
  currency: string;
  /** Replaces "/mo": the yearly suffix, or empty for a one-time amount. */
  suffix?: string;
}) {
  const formatting = usePrivateAmountFormatting();
  const { t } = useTranslation();
  return (
    <div className="flex items-center justify-between gap-3 py-3 first:pt-1 last:pb-1">
      <div className="min-w-0">
        <div className="text-foreground text-sm leading-tight font-semibold">{label}</div>
        {meta && <div className="text-muted-foreground mt-0.5 text-xs leading-tight">{meta}</div>}
      </div>
      <div className="whitespace-nowrap tabular-nums">
        <span className="text-foreground text-sm font-semibold">
          {formatting.formatAmount(amount, currency)}
        </span>
        <span className="text-muted-foreground text-xs">
          {suffix ?? t("goals:save_up.per_month_suffix")}
        </span>
      </div>
    </div>
  );
}

/** Sidebar totals row: uppercase tracked label on the left, amount + /mo on the right. */
function SidebarTotalRow({
  amount,
  currency,
  suffix,
}: {
  amount: number;
  currency: string;
  suffix?: string;
}) {
  const formatting = usePrivateAmountFormatting();
  const { t } = useTranslation();
  return (
    <div className="flex items-center justify-between gap-3 py-3">
      <span className="text-muted-foreground text-xs tracking-[0.15em] uppercase">
        {t("common:total")}
      </span>
      <div className="whitespace-nowrap tabular-nums">
        <span className="text-foreground text-sm font-semibold">
          {formatting.formatAmount(amount, currency)}
        </span>
        <span className="text-muted-foreground text-xs">
          {suffix ?? t("goals:save_up.per_month_suffix")}
        </span>
      </div>
    </div>
  );
}

function pctOfTotal(
  value: number,
  total: number,
  formatting: Pick<ReturnType<typeof useNumberFormatting>, "formatPercent">,
) {
  return formatting.formatPercent(total > 0 ? value / total : 0, { digits: 0 });
}

function highReturnWarning(value: number, t: TFunction) {
  return value > HIGH_RETURN_WARNING_THRESHOLD
    ? t("goals:sidebar.warnings.high_return")
    : undefined;
}

function highInflationWarning(value: number, t: TFunction) {
  return value > HIGH_INFLATION_WARNING_THRESHOLD
    ? t("goals:sidebar.warnings.high_inflation")
    : undefined;
}

function highFeeWarning(value: number, t: TFunction) {
  return value > HIGH_FEE_WARNING_THRESHOLD ? t("goals:sidebar.warnings.high_fee") : undefined;
}

function highVolatilityWarning(value: number, t: TFunction) {
  return value > HIGH_VOLATILITY_WARNING_THRESHOLD
    ? t("goals:sidebar.warnings.high_volatility")
    : undefined;
}

function highContributionGrowthWarning(value: number, t: TFunction) {
  return value > HIGH_CONTRIBUTION_GROWTH_WARNING_THRESHOLD
    ? t("goals:sidebar.warnings.high_contribution_growth")
    : undefined;
}

function AgeBoundInput({
  label,
  value,
  onCommit,
  onPendingChange,
  placeholder,
  min,
  max,
  showLastPayment,
  yearOf,
}: {
  label: string;
  value?: number;
  onCommit: () => void;
  onPendingChange: (age: number | undefined | null) => void;
  placeholder: string;
  min: number;
  max: number;
  showLastPayment?: boolean;
  /** The calendar year an age falls in, shown beside it. */
  yearOf: (age: number) => number;
}) {
  const { t } = useTranslation();
  const [draftValue, setDraftValue] = useState<string | null>(null);
  const savedValue = value === undefined ? "" : String(value);
  const displayValue = draftValue ?? savedValue;

  // null means untouched. An empty edit explicitly clears the optional age.
  const pendingAge = (raw: string) => {
    if (raw === savedValue) return null;
    return raw === "" ? undefined : Math.min(max, Math.max(min, Number(raw)));
  };

  // Update the hint while typing so blur cannot move the lower Save button mid-click.
  const pending = pendingAge(displayValue);
  const endAge = pending === null ? value : pending;
  // An end age is the first age no longer paid, so its year is the last paid one's.
  const visibleHint =
    showLastPayment && endAge !== undefined
      ? t("goals:sidebar.last_paid_age", { age: endAge - 1 })
      : undefined;
  const shownYear =
    endAge === undefined ? undefined : yearOf(showLastPayment ? endAge - 1 : endAge);

  // The year sits outside the label when it stands alone, so the field keeps its name.
  return (
    <div className="space-y-1.5">
      <label className="block space-y-1.5">
        <span className="text-muted-foreground text-xs font-medium">{label}</span>
        <input
          type="text"
          inputMode="numeric"
          value={displayValue}
          placeholder={placeholder}
          onFocus={() => {
            setDraftValue(savedValue);
          }}
          onChange={(e) => {
            const next = e.target.value;
            if (/^\d*$/.test(next)) {
              setDraftValue(next);
              onPendingChange(pendingAge(next));
            }
          }}
          onBlur={() => {
            onCommit();
            setDraftValue(null);
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              e.currentTarget.blur();
            }
            if (e.key === "Escape") {
              onPendingChange(null);
              setDraftValue(null);
            }
          }}
          className="bg-muted/70 text-foreground h-8 w-full rounded-md border px-2.5 text-end text-sm tabular-nums outline-none placeholder:text-start placeholder:text-xs"
        />
        {visibleHint && (
          <span className="text-muted-foreground text-2xs block leading-tight">
            {visibleHint}
            <span className="tabular-nums"> · {shownYear}</span>
          </span>
        )}
      </label>
      {!visibleHint && shownYear !== undefined && (
        <span className="text-muted-foreground text-2xs block leading-tight tabular-nums">
          {shownYear}
        </span>
      )}
    </div>
  );
}

function PercentOverrideInput({
  value,
  placeholder,
  max,
  onChange,
}: {
  value?: number;
  placeholder: string;
  max: number;
  onChange: (value: number | undefined) => void;
}) {
  const draft = useNumericDraft(value === undefined ? undefined : value * 100, {
    acceptPercent: true,
    minimumFractionDigits: 1,
    maximumFractionDigits: 1,
  });

  return (
    <div className="bg-muted/70 flex h-8 w-full items-center gap-1 rounded-md border px-2.5">
      <input
        type="text"
        inputMode="decimal"
        {...draft.inputProps}
        placeholder={placeholder}
        onBlur={draft.reset}
        onChange={(event) => {
          const result = draft.setText(event.currentTarget.value);
          if (result.status === "empty") onChange(undefined);
          if (result.status === "valid")
            onChange(Math.min(max * 100, Math.max(0, result.value)) / 100);
        }}
        className="text-foreground min-w-0 flex-1 bg-transparent text-end text-sm tabular-nums outline-none placeholder:text-start placeholder:text-xs"
      />
      <span className="text-muted-foreground text-xs tabular-nums">%</span>
    </div>
  );
}

/** A single sidebar card: title + edit button → read rows or edit fields */
function SidebarCard({
  kicker,
  title,
  editing,
  onEdit,
  onSave,
  onCancel,
  dirty,
  readContent,
  editContent,
}: {
  kicker?: string;
  title: string;
  editing: boolean;
  onEdit: () => void;
  onSave: () => void;
  onCancel: () => void;
  dirty: boolean;
  readContent: React.ReactNode;
  editContent: React.ReactNode;
}) {
  const { t } = useTranslation();
  const renderEditActions = () => (
    <div className="flex items-center justify-end gap-1.5">
      <Button variant="ghost" size="sm" className="h-7 text-xs" onClick={onCancel}>
        {t("common:cancel")}
      </Button>
      <Button size="sm" className="h-7 text-xs" onClick={onSave} disabled={!dirty}>
        {t("common:save")}
      </Button>
    </div>
  );

  return (
    <Card>
      <CardHeader className="flex-row items-start justify-between pb-4">
        <div className="min-w-0">
          {kicker && (
            <div className="text-muted-foreground mb-1 text-xs font-medium tracking-[0.15em] uppercase">
              {kicker}
            </div>
          )}
          <CardTitle className="text-md leading-none tracking-tight">{title}</CardTitle>
        </div>
        {editing ? (
          renderEditActions()
        ) : (
          <button
            type="button"
            onClick={onEdit}
            aria-label={t("goals:sidebar.edit_section", { title })}
            className="text-muted-foreground hover:text-foreground inline-flex shrink-0 items-center gap-1.5 text-sm transition-colors"
          >
            <Icons.Pencil className="h-3.5 w-3.5" />
            {t("common:edit")}
          </button>
        )}
      </CardHeader>
      <CardContent>
        {editing ? (
          <div className="space-y-3">
            <div className="space-y-2.5">{editContent}</div>
            <div className="border-border flex justify-end border-t pt-3">
              {renderEditActions()}
            </div>
          </div>
        ) : (
          readContent
        )}
      </CardContent>
    </Card>
  );
}

type PlanEdit = (plan: RetirementPlan) => RetirementPlan;

/** Complete sidebar configurator — each section is its own card */
export function SidebarConfigurator({
  plan,
  currency,
  plannerMode,
  onSavePlan,
  retirementOverview,
  goalId,
  dcLinkedAccountIds,
  fundingReviewOpen,
  onCloseFundingReview,
}: {
  plan: RetirementPlan;
  currency: string;
  plannerMode: PlannerMode;
  onSavePlan?: (plan: RetirementPlan, plannerMode?: PlannerMode) => Promise<unknown> | void;
  retirementOverview?: RetirementOverview;
  goalId?: string;
  dcLinkedAccountIds?: string[];
  fundingReviewOpen?: boolean;
  onCloseFundingReview?: () => void;
}) {
  const { settings } = useSettingsContext();
  const todayISO = formatZonedDateKey(new Date(), settings?.timezone);
  const today = useMemo(() => parseLocalDate(todayISO), [todayISO]);
  const amountFormatting = usePrivateAmountFormatting();
  const numberFormatting = useNumberFormatting();
  const formatRate = (value: number, digits = 1) =>
    numberFormatting.formatDecimal(value * 100, {
      minimumFractionDigits: digits,
      maximumFractionDigits: digits,
      useGrouping: false,
    });

  const { t } = useTranslation();
  const [draft, setDraft] = useState<RetirementPlan>(() => structuredClone(plan));
  const [draftMode, setDraftMode] = useState<PlannerMode>(plannerMode);
  const calendar = planCalendar(draft.personal, today);
  const yearOf = (age: number) => yearOfRow(calendar, age, today);
  const [dirty, setDirty] = useState(false);
  const [pendingAgeEdit, setPendingAgeEdit] = useState<PlanEdit | null>(null);
  const [saving, setSaving] = useState(false);
  const [editingSection, setEditingSection] = useState<string | null>(null);
  const [expandedExpenseId, setExpandedExpenseId] = useState<string | null>(null);
  const [expandedIncomeId, setExpandedIncomeId] = useState<string | null>(null);
  const moneyPrefix = amountFormatting.formatCurrencySymbol(currency);
  // Amounts are saved per month. This only picks the unit they are typed and shown in.
  const [storedAmountPeriod, storeAmountPeriod] = usePersistentState<"month" | "year">(
    "retirement-planner-amount-period",
    "month",
  );
  // The unit follows this page's own switch while it is open. A change made in another
  // tab is picked up the next time the page opens, so it cannot swap the unit under an
  // amount that is being typed.
  const [amountPeriod, setOpenAmountPeriod] = useState(storedAmountPeriod);
  const setAmountPeriod = (period: "month" | "year") => {
    setOpenAmountPeriod(period);
    storeAmountPeriod(period);
  };
  const perYear = amountPeriod === "year";
  const periodFactor = perYear ? 12 : 1;
  const periodSuffix = perYear
    ? t("goals:save_up.per_year_suffix")
    : t("goals:save_up.per_month_suffix");
  const amountPeriodToggle = (
    <div className="flex items-center justify-between gap-3">
      <span className="text-muted-foreground text-xs">{t("goals:sidebar.amounts_per")}</span>
      <AnimatedToggleGroup<"month" | "year">
        variant="secondary"
        size="xs"
        items={[
          { value: "month", label: t("goals:sidebar.period_month") },
          { value: "year", label: t("goals:sidebar.period_year") },
        ]}
        value={amountPeriod}
        onValueChange={setAmountPeriod}
      />
    </div>
  );
  const frequencyToggle = (once: boolean, onChange: (once: boolean) => void) => (
    <div className="flex items-center justify-between gap-3">
      <span className="text-foreground text-xs font-semibold">{t("goals:sidebar.frequency")}</span>
      <AnimatedToggleGroup<"repeats" | "once">
        variant="secondary"
        size="xs"
        items={[
          { value: "repeats", label: t("goals:sidebar.frequency_repeats") },
          { value: "once", label: t("goals:sidebar.frequency_once") },
        ]}
        value={once ? "once" : "repeats"}
        onValueChange={(value) => {
          if ((value === "once") !== once) onChange(value === "once");
        }}
      />
    </div>
  );
  // A one-time amount is counted while saving only when the plan says so. Making an
  // amount one-time says so; a row saved before that could be said stays off until
  // the switch is turned on. Each position states what it does. An age already past
  // is counted in neither.
  const countWhileSavingSwitch = (
    kind: "spending" | "income",
    on: boolean,
    age: number,
    onChange: (on: boolean) => void,
  ) => (
    <div className="bg-muted/20 flex items-start justify-between gap-3 rounded-lg border p-3">
      <div className="min-w-0">
        <div className="text-foreground text-xs font-semibold">
          {t("goals:sidebar.count_while_saving")}
        </div>
        <div className="text-muted-foreground text-2xs mt-0.5 leading-tight">
          {age < calendar.firstAge
            ? t("goals:sidebar.count_while_saving_past", { age })
            : !on
              ? t("goals:sidebar.count_while_saving_off", { age })
              : kind === "spending"
                ? t("goals:sidebar.count_while_saving_on_spending", { age })
                : t("goals:sidebar.count_while_saving_on_income", { age })}
        </div>
      </div>
      <Switch
        size="sm"
        checked={on}
        onCheckedChange={onChange}
        aria-label={t("goals:sidebar.count_while_saving")}
      />
    </div>
  );
  // Savings goals plan their own monthly amounts; say so where the retirement
  // contribution is entered, so the same money isn't counted twice.
  // The age the saved plan actually retires at, which a FIRE plan can reach late.
  const retirementStartsAt =
    retirementOverview?.retirementStartAge ?? draft.personal.targetRetirementAge;
  const goalsMonthly = retirementOverview?.savingsGoalsMonthlyContribution ?? 0;
  const goalsMonthlyAmount =
    goalsMonthly > 0 ? amountFormatting.formatAmount(goalsMonthly, currency) : null;

  // A tap can edit another field before the age blurs. Queue both edits in input order.
  const update = (edit?: PlanEdit) => {
    if (!pendingAgeEdit && !edit) return;
    if (pendingAgeEdit) {
      setDraft(pendingAgeEdit);
      setPendingAgeEdit(null);
    }
    if (edit) setDraft(edit);
    setDirty(true);
  };

  // Dependent controls and Save must see the same age, even before blur.
  const draftWithPendingAge = pendingAgeEdit?.(draft) ?? draft;
  const saveDraft = useCallback(async () => {
    setSaving(true);
    try {
      const submitted = normalizeDashboardRetirementPlan(draftWithPendingAge, today);
      await onSavePlan?.(submitted, draftMode);
      setDraft(submitted);
    } catch {
      // The save reports its own error. Stay in the editor so the changes aren't lost.
      return;
    } finally {
      setSaving(false);
    }
    setPendingAgeEdit(null);
    setDirty(false);
    setEditingSection(null);
    setExpandedExpenseId(null);
    setExpandedIncomeId(null);
  }, [draftWithPendingAge, draftMode, onSavePlan, today]);

  const cancelEdit = useCallback(() => {
    setDraft(structuredClone(plan));
    setDraftMode(plannerMode);
    setPendingAgeEdit(null);
    setDirty(false);
    setEditingSection(null);
    setExpandedExpenseId(null);
    setExpandedIncomeId(null);
  }, [plan, plannerMode]);

  // Shorthand updaters
  const setPersonal = <K extends keyof RetirementPlan["personal"]>(
    key: K,
    val: RetirementPlan["personal"][K],
  ) => update((d) => ({ ...d, personal: { ...d.personal, [key]: val } }));

  const setInvestment = <K extends keyof InvestmentAssumptions>(
    key: K,
    val: InvestmentAssumptions[K],
  ) => update((d) => ({ ...d, investment: { ...d.investment, [key]: val } }));

  const setPlannerModeDraft = (mode: PlannerMode) => {
    setDraftMode(mode);
    setDirty(true);
  };

  const setTax = <K extends keyof TaxProfile>(key: K, val: TaxProfile[K]) =>
    update((d) => ({
      ...d,
      tax: {
        taxableWithdrawalRate: 0,
        taxDeferredWithdrawalRate: 0,
        taxFreeWithdrawalRate: 0,
        ...d.tax,
        [key]: val,
      },
    }));

  const patchExpenseItem = (id: string, patch: Partial<ExpenseItem>) => (d: RetirementPlan) => ({
    ...d,
    expenses: {
      items: expenseItems(d.expenses).map((item) => {
        if (item.id !== id) return item;
        const next = { ...item, ...patch };
        return withoutStaleSavingMarker(next, isOneTime(next));
      }),
    },
  });
  const updateExpenseItem = (id: string, patch: Partial<ExpenseItem>) =>
    update(patchExpenseItem(id, patch));

  const addExpenseItem = (label: string) => {
    const item = createExpenseItem(label, 0);
    update((d) => ({
      ...d,
      expenses: {
        items: [...expenseItems(d.expenses), item],
      },
    }));
    setExpandedExpenseId(item.id);
  };

  const removeExpenseItem = (id: string) => {
    update((d) => ({
      ...d,
      expenses: { items: expenseItems(d.expenses).filter((item) => item.id !== id) },
    }));
    setExpandedExpenseId((current) => (current === id ? null : current));
  };

  const addStream = (preset?: Partial<RetirementIncomeStream>) => {
    const id = generateId();
    update((d) => ({
      ...d,
      incomeStreams: [
        ...d.incomeStreams,
        {
          id,
          label:
            preset?.label ??
            t("goals:sidebar.income.default_label", { n: d.incomeStreams.length + 1 }),
          streamType: "db" as const,
          startAge: preset?.startAge ?? d.personal.targetRetirementAge,
          adjustForInflation: preset?.adjustForInflation ?? true,
          monthlyAmount: preset?.monthlyAmount ?? 0,
          ...preset,
        },
      ],
    }));
    setEditingSection("income");
    setExpandedIncomeId(id);
  };

  const patchStream =
    (id: string, patch: Partial<RetirementIncomeStream>) => (d: RetirementPlan) => ({
      ...d,
      incomeStreams: d.incomeStreams.map((s) => {
        if (s.id !== id) return s;
        const next = { ...s, ...patch };
        return withoutStaleSavingMarker(
          next,
          isOneTime({ startAge: next.startAge, endAge: incomeEndAge(next) }),
        );
      }),
    });
  const updateStream = (id: string, patch: Partial<RetirementIncomeStream>) =>
    update(patchStream(id, patch));

  const ageEdit = (patch: (age: number | undefined) => PlanEdit) => ({
    onPendingChange: (age: number | undefined | null) =>
      setPendingAgeEdit(() => (age === null ? null : patch(age))),
    onCommit: () => update(),
  });

  const removeStream = (id: string) => {
    update((d) => ({ ...d, incomeStreams: d.incomeStreams.filter((s) => s.id !== id) }));
    setExpandedIncomeId((current) => (current === id ? null : current));
  };

  // The total leaves out a one-time receipt and income that is over before retirement.
  const totalledIncomeStreams = draft.incomeStreams.filter((s) => {
    const endAge = incomeEndAge(s);
    return (
      !isOneTime({ startAge: s.startAge, endAge }) &&
      !endsBeforeRetirement({ endAge }, retirementStartsAt)
    );
  });

  const taxBucketBalances = retirementOverview?.taxBucketBalances;
  const taxBucketTotal = taxBucketBalances
    ? taxBucketBalances.taxable + taxBucketBalances.taxDeferred + taxBucketBalances.taxFree
    : 0;
  const averageWithdrawalTaxRate =
    taxBucketBalances && taxBucketTotal > 0
      ? (taxBucketBalances.taxable * (draft.tax?.taxableWithdrawalRate ?? 0) +
          taxBucketBalances.taxDeferred * (draft.tax?.taxDeferredWithdrawalRate ?? 0) +
          taxBucketBalances.taxFree * (draft.tax?.taxFreeWithdrawalRate ?? 0)) /
        taxBucketTotal
      : 0;
  const effectivePreRetirementReturn =
    draft.investment.preRetirementAnnualReturn - draft.investment.annualInvestmentFeeRate;
  const effectiveRetirementReturn =
    draft.investment.retirementAnnualReturn - draft.investment.annualInvestmentFeeRate;
  const allTaxRatesZero =
    (draft.tax?.taxableWithdrawalRate ?? 0) === 0 &&
    (draft.tax?.taxDeferredWithdrawalRate ?? 0) === 0 &&
    (draft.tax?.taxFreeWithdrawalRate ?? 0) === 0;

  const birthYearMonth =
    draft.personal.birthYearMonth ?? inferBirthYearMonthFromAge(draft.personal.currentAge, today);
  const maxBirthYearMonth = inferBirthYearMonthFromAge(0, today);
  const updateBirthYearMonth = (nextBirthYearMonth: string) => {
    if (!nextBirthYearMonth) return;
    const nextAge = ageFromBirthYearMonth(nextBirthYearMonth, today) ?? draft.personal.currentAge;
    const { firstAge } = planCalendar(
      { birthYearMonth: nextBirthYearMonth, currentAge: nextAge },
      today,
    );
    update((d) => {
      // A target age that falls this year or earlier means retiring now.
      const targetRetirementAge = Math.max(firstAge, d.personal.targetRetirementAge);
      const planningHorizonAge = Math.max(targetRetirementAge + 1, d.personal.planningHorizonAge);
      return {
        ...d,
        personal: {
          ...d.personal,
          birthYearMonth: nextBirthYearMonth,
          currentAge: nextAge,
          targetRetirementAge,
          planningHorizonAge,
        },
      };
    });
  };

  return (
    <fieldset disabled={saving} className="min-w-0 space-y-4">
      {/* ── Plan ── */}
      <SidebarCard
        kicker={t("goals:sidebar.plan.kicker")}
        title={t("goals:sidebar.plan.title")}
        editing={editingSection === "plan"}
        onEdit={() => setEditingSection("plan")}
        onSave={saveDraft}
        onCancel={cancelEdit}
        dirty={dirty}
        readContent={
          <div className="divide-border divide-y">
            <ConfigRow label={t("goals:sidebar.plan.plan_type")}>
              {draftMode === "fire" ? "FIRE" : t("goals:sidebar.plan.traditional")}
            </ConfigRow>
            <ConfigRow label={t("goals:sidebar.plan.current_age")}>
              {draft.personal.currentAge}
            </ConfigRow>
            <ConfigRow
              label={
                draftMode === "fire"
                  ? t("goals:sidebar.plan.desired_retirement_age")
                  : t("goals:sidebar.plan.retirement_age")
              }
            >
              {draft.personal.targetRetirementAge}
            </ConfigRow>
            <ConfigRow
              label={
                draftMode === "fire"
                  ? t("goals:sidebar.plan.horizon_age_fire")
                  : t("goals:sidebar.plan.horizon_age_traditional")
              }
            >
              {draft.personal.planningHorizonAge}
            </ConfigRow>
            <ConfigRow
              label={
                <>
                  {t("goals:sidebar.plan.monthly_contribution_until_retirement")}
                  {goalsMonthlyAmount && (
                    <span className="text-muted-foreground mt-0.5 block text-xs">
                      {t("goals:sidebar.plan.savings_goals_contribution", {
                        amount: goalsMonthlyAmount,
                      })}
                    </span>
                  )}
                </>
              }
            >
              {amountFormatting.formatAmount(draft.investment.monthlyContribution, currency)}
            </ConfigRow>
            <ConfigRow label={t("goals:sidebar.assumptions.contribution_growth_per_year")}>
              {numberFormatting.formatPercent(draft.investment.contributionGrowthRate)}
            </ConfigRow>
          </div>
        }
        editContent={
          <div className="divide-border -my-1 divide-y">
            <div className="space-y-3 py-4 first:pt-0">
              <div className="flex items-start justify-between gap-3">
                <div>
                  <p className="text-sm font-semibold">{t("goals:sidebar.plan.plan_type")}</p>
                  <p className="text-muted-foreground mt-1 max-w-65 text-xs leading-snug">
                    {t("goals:sidebar.plan.plan_type_help")}
                  </p>
                </div>
                <AnimatedToggleGroup<PlannerMode>
                  value={draftMode}
                  onValueChange={setPlannerModeDraft}
                  items={[
                    { value: "fire", label: "FIRE" },
                    { value: "traditional", label: t("goals:sidebar.plan.traditional") },
                  ]}
                  size="xs"
                  rounded="md"
                  className="bg-muted/30 shrink-0 border"
                />
              </div>
              {draftMode !== plannerMode && (
                <p className="bg-warning-subtle text-warning-subtle-foreground rounded-md px-3 py-2 text-xs leading-relaxed">
                  {t("goals:sidebar.plan.mode_change_prefix")}{" "}
                  {draftMode === "traditional"
                    ? t("goals:sidebar.plan.mode_change_traditional")
                    : t("goals:sidebar.plan.mode_change_fire")}
                </p>
              )}
            </div>
            <div className="py-4 first:pt-1 last:pb-1">
              <div className="flex items-start justify-between gap-3">
                <div className="min-w-0">
                  <div className="text-foreground text-sm leading-tight font-semibold">
                    {t("goals:sidebar.plan.birth_month")}
                  </div>
                  <div className="text-muted-foreground mt-1 max-w-60 text-xs leading-tight">
                    {t("goals:sidebar.plan.birth_month_help")}
                  </div>
                </div>
                <div className="flex shrink-0 flex-col items-end gap-1.5">
                  <input
                    type="month"
                    aria-label={t("goals:sidebar.plan.birth_month")}
                    value={birthYearMonth}
                    max={maxBirthYearMonth}
                    onChange={(e) => updateBirthYearMonth(e.target.value)}
                    className="bg-muted/70 text-foreground h-8 w-36 rounded-md border px-2.5 text-end text-sm tabular-nums outline-none"
                  />
                  <span className="text-muted-foreground text-xs">
                    {t("goals:sidebar.plan.current_age_value", { age: draft.personal.currentAge })}
                  </span>
                </div>
              </div>
            </div>
            <LeverRow
              label={
                draftMode === "fire"
                  ? t("goals:sidebar.plan.desired_retirement_age")
                  : t("goals:sidebar.plan.retirement_age")
              }
              hint={
                draftMode === "fire"
                  ? t("goals:sidebar.plan.desired_retirement_age_hint")
                  : t("goals:sidebar.plan.retirement_age_hint")
              }
              value={draft.personal.targetRetirementAge}
              onChange={(v) => {
                const targetRetirementAge = Math.round(v);
                update((d) => ({
                  ...d,
                  personal: {
                    ...d.personal,
                    targetRetirementAge: Math.min(
                      targetRetirementAge,
                      d.personal.planningHorizonAge - 1,
                    ),
                  },
                }));
              }}
              min={calendar.firstAge}
              max={110}
              step={1}
              format={(v) => String(Math.round(v))}
            />
            <LeverRow
              label={
                draftMode === "fire"
                  ? t("goals:sidebar.plan.horizon_age_fire")
                  : t("goals:sidebar.plan.horizon_age_traditional")
              }
              hint={t("goals:sidebar.plan.horizon_hint")}
              value={draft.personal.planningHorizonAge}
              onChange={(v) =>
                setPersonal(
                  "planningHorizonAge",
                  Math.max(Math.round(v), draft.personal.targetRetirementAge + 1),
                )
              }
              min={calendar.firstAge + 1}
              max={110}
              step={1}
              format={(v) => String(Math.round(v))}
            />
            <LeverRow
              label={t("goals:sidebar.plan.monthly_contribution")}
              hint={
                goalsMonthlyAmount
                  ? `${t("goals:sidebar.plan.monthly_contribution_hint")} ${t(
                      "goals:sidebar.plan.savings_goals_contribution_hint",
                      { amount: goalsMonthlyAmount },
                    )}`
                  : t("goals:sidebar.plan.monthly_contribution_hint")
              }
              kind="money"
              value={draft.investment.monthlyContribution}
              onChange={(v) => setInvestment("monthlyContribution", v)}
              min={0}
              max={sliderMaxFor(draft.investment.monthlyContribution, 20000, 5000)}
              step={100}
              prefix={moneyPrefix}
              format={(v) => String(Math.round(v))}
              inputWidthClassName="w-56"
            />
            <LeverRow
              label={t("goals:sidebar.assumptions.contribution_growth_per_year")}
              value={draft.investment.contributionGrowthRate}
              onChange={(v) => setInvestment("contributionGrowthRate", v)}
              min={0}
              max={rateSliderMaxFor(
                draft.investment.contributionGrowthRate,
                DEFAULT_CONTRIBUTION_GROWTH_SLIDER_MAX,
                CONTRIBUTION_GROWTH_SLIDER_INCREMENT,
                MAX_RETIREMENT_CONTRIBUTION_GROWTH,
              )}
              inputMax={MAX_RETIREMENT_CONTRIBUTION_GROWTH}
              step={0.001}
              suffix="%"
              format={formatRate}
              warning={highContributionGrowthWarning(draft.investment.contributionGrowthRate, t)}
            />
            <LeverRow
              label={t("goals:sidebar.assumptions.return_before_retirement")}
              hint={t("goals:sidebar.plan.return_before_hint")}
              value={draft.investment.preRetirementAnnualReturn}
              onChange={(v) => setInvestment("preRetirementAnnualReturn", v)}
              min={0}
              max={rateSliderMaxFor(
                draft.investment.preRetirementAnnualReturn,
                DEFAULT_RETURN_SLIDER_MAX,
                RATE_SLIDER_INCREMENT,
                MAX_RETIREMENT_RETURN,
              )}
              inputMax={MAX_RETIREMENT_RETURN}
              step={0.001}
              suffix="%"
              format={formatRate}
              warning={highReturnWarning(draft.investment.preRetirementAnnualReturn, t)}
            />
            <LeverRow
              label={t("goals:sidebar.assumptions.return_during_retirement")}
              hint={t("goals:sidebar.plan.return_during_hint")}
              value={draft.investment.retirementAnnualReturn}
              onChange={(v) => setInvestment("retirementAnnualReturn", v)}
              min={0}
              max={rateSliderMaxFor(
                draft.investment.retirementAnnualReturn,
                DEFAULT_RETURN_SLIDER_MAX,
                RATE_SLIDER_INCREMENT,
                MAX_RETIREMENT_RETURN,
              )}
              inputMax={MAX_RETIREMENT_RETURN}
              step={0.001}
              suffix="%"
              format={formatRate}
              warning={highReturnWarning(draft.investment.retirementAnnualReturn, t)}
            />
            <LeverRow
              label={t("goals:sidebar.assumptions.annual_investment_fee")}
              hint={t("goals:sidebar.plan.annual_fee_hint")}
              value={draft.investment.annualInvestmentFeeRate}
              onChange={(v) => setInvestment("annualInvestmentFeeRate", v)}
              min={0}
              max={rateSliderMaxFor(
                draft.investment.annualInvestmentFeeRate,
                DEFAULT_FEE_SLIDER_MAX,
                FEE_SLIDER_INCREMENT,
                MAX_RETIREMENT_FEE,
              )}
              inputMax={MAX_RETIREMENT_FEE}
              step={0.0005}
              suffix="%"
              format={(v) => formatRate(v, 2)}
              warning={highFeeWarning(draft.investment.annualInvestmentFeeRate, t)}
            />
            <LeverRow
              label={t("goals:sidebar.assumptions.inflation")}
              hint={t("goals:sidebar.plan.inflation_hint")}
              value={draft.investment.inflationRate}
              onChange={(v) => setInvestment("inflationRate", v)}
              min={0}
              max={rateSliderMaxFor(
                draft.investment.inflationRate,
                DEFAULT_INFLATION_SLIDER_MAX,
                RATE_SLIDER_INCREMENT,
                MAX_RETIREMENT_INFLATION,
              )}
              inputMax={MAX_RETIREMENT_INFLATION}
              step={0.001}
              suffix="%"
              format={formatRate}
              warning={highInflationWarning(draft.investment.inflationRate, t)}
            />
          </div>
        }
      />

      {/* ── Expenses ── */}
      <SidebarCard
        kicker={t("goals:sidebar.spending.kicker")}
        title={t("goals:sidebar.spending.title")}
        editing={editingSection === "expenses"}
        onEdit={() => {
          setEditingSection("expenses");
          setExpandedExpenseId(null);
        }}
        onSave={saveDraft}
        onCancel={cancelEdit}
        dirty={dirty || pendingAgeEdit !== null}
        readContent={(() => {
          const retireAge = draft.personal.targetRetirementAge;
          const horizonAge = draft.personal.planningHorizonAge;
          const items = expenseItems(draft.expenses);
          // The total leaves out a one-time bill and spending that is over before retirement.
          const recurring = items.filter(
            (it) => !isOneTime(it) && !endsBeforeRetirement(it, retirementStartsAt),
          );
          const total = totalMonthlyExpenseAtAge({ items: recurring }, retireAge);
          if (items.length === 0) {
            return (
              <div className="space-y-2">
                <p className="text-muted-foreground text-xs">
                  {t("goals:sidebar.spending.none_configured")}
                </p>
                <SidebarTotalRow amount={0} currency={currency} />
              </div>
            );
          }
          return (
            <div className="divide-border divide-y">
              {items.map((it) => (
                <SidebarMonthlyRow
                  key={it.id}
                  label={it.label}
                  meta={[
                    expenseAgeRangeLabel(it, horizonAge),
                    it.inflationRate !== undefined
                      ? t("goals:sidebar.spending.inflation_meta", {
                          pct: numberFormatting.formatPercent(it.inflationRate, { digits: 1 }),
                        })
                      : undefined,
                    endsBeforeRetirement(it, retirementStartsAt)
                      ? overBeforeRetirementLabel(countsWhileSaving(it, calendar.firstAge), t)
                      : undefined,
                  ]
                    .filter(Boolean)
                    .join(" · ")}
                  amount={it.monthlyAmount * (isOneTime(it) ? 12 : periodFactor)}
                  currency={currency}
                  suffix={isOneTime(it) ? "" : periodSuffix}
                />
              ))}
              {recurring.length > 0 && (
                <SidebarTotalRow
                  amount={total * periodFactor}
                  currency={currency}
                  suffix={periodSuffix}
                />
              )}
            </div>
          );
        })()}
        editContent={
          <div className="space-y-3">
            {amountPeriodToggle}
            {expenseItems(draft.expenses).map((item) => {
              const expanded = expandedExpenseId === item.id;
              const once = isOneTime(item);
              const factor = once ? 12 : periodFactor;
              const toAgeMin = (item.startAge ?? calendar.firstAge) + 2;
              const meta = [
                expenseAgeRangeLabel(item, draft.personal.planningHorizonAge),
                item.inflationRate !== undefined
                  ? t("goals:sidebar.spending.inflation_meta", {
                      pct: numberFormatting.formatPercent(item.inflationRate, { digits: 1 }),
                    })
                  : undefined,
              ]
                .filter(Boolean)
                .join(" · ");

              return (
                <div
                  key={item.id}
                  className={`overflow-hidden rounded-lg border transition-colors ${
                    expanded ? "bg-muted/20" : "bg-transparent"
                  }`}
                >
                  <div className="flex items-center gap-2">
                    <button
                      type="button"
                      onClick={() => setExpandedExpenseId(expanded ? null : item.id)}
                      className="hover:bg-muted/30 flex min-w-0 flex-1 items-center gap-2 px-3 py-2.5 text-start transition-colors"
                      aria-expanded={expanded}
                    >
                      <Icons.ChevronDown
                        className={`text-muted-foreground h-3.5 w-3.5 shrink-0 transition-transform ${
                          expanded ? "rotate-180" : ""
                        }`}
                      />
                      <span className="min-w-0 flex-1">
                        <span className="text-foreground block truncate text-sm font-semibold">
                          {item.label || t("goals:sidebar.spending.default_label")}
                        </span>
                        <span className="text-muted-foreground text-2xs mt-0.5 block truncate">
                          {meta}
                        </span>
                      </span>
                      <span className="text-foreground shrink-0 text-sm font-semibold tabular-nums">
                        {amountFormatting.formatAmount(item.monthlyAmount * factor, currency)}
                        {!once && (
                          <span className="text-muted-foreground text-xs font-normal">
                            {periodSuffix}
                          </span>
                        )}
                      </span>
                    </button>
                    <button
                      type="button"
                      onClick={() => removeExpenseItem(item.id)}
                      className="text-muted-foreground hover:text-foreground disabled:hover:text-muted-foreground me-2 rounded-md p-1 transition-colors disabled:cursor-not-allowed disabled:opacity-40"
                      aria-label={t("goals:sidebar.spending.remove", {
                        label: item.label || t("goals:sidebar.spending.item_fallback"),
                      })}
                    >
                      <Icons.X className="h-3.5 w-3.5" />
                    </button>
                  </div>

                  {expanded && (
                    <div className="space-y-4 border-t px-3 pt-3 pb-3">
                      <Input
                        value={item.label}
                        onChange={(e) => updateExpenseItem(item.id, { label: e.target.value })}
                        placeholder={t("goals:sidebar.spending.name_placeholder")}
                        className="bg-muted/70 h-8 px-2 text-sm font-semibold shadow-none"
                      />
                      {frequencyToggle(once, (next) => {
                        const current = expenseItems(draftWithPendingAge.expenses).find(
                          (row) => row.id === item.id,
                        );
                        // An age already past is moved to this year.
                        const at = Math.max(
                          current?.startAge ?? draft.personal.targetRetirementAge,
                          calendar.firstAge,
                        );
                        updateExpenseItem(item.id, {
                          // A new one-time amount is counted at its age, retired or not.
                          ...(next
                            ? { startAge: at, endAge: at + 1, appliesWhileSaving: true }
                            : { endAge: undefined }),
                          // The number in the box stays the one that was typed.
                          monthlyAmount: (item.monthlyAmount * factor) / (next ? 12 : periodFactor),
                        });
                      })}
                      <LeverRow
                        label={
                          once
                            ? t("goals:sidebar.amount")
                            : perYear
                              ? t("goals:sidebar.spending.yearly_spending")
                              : t("goals:sidebar.spending.monthly_spending")
                        }
                        kind="money"
                        value={item.monthlyAmount * factor}
                        onChange={(v) => updateExpenseItem(item.id, { monthlyAmount: v / factor })}
                        min={0}
                        max={sliderMaxFor(item.monthlyAmount, 20000, 5000) * factor}
                        step={factor === 1 ? 100 : 1000}
                        prefix={moneyPrefix}
                        suffix={once ? undefined : periodSuffix}
                        format={(v) => String(Math.round(v))}
                      />
                      {once ? (
                        <>
                          <AgeBoundInput
                            yearOf={yearOf}
                            label={t("goals:sidebar.at_age")}
                            value={item.startAge}
                            {...ageEdit((v) => {
                              const at = v ?? draft.personal.targetRetirementAge;
                              return patchExpenseItem(item.id, { startAge: at, endAge: at + 1 });
                            })}
                            placeholder={`${draft.personal.targetRetirementAge}`}
                            // Any age ahead: the switch below says whether it is counted.
                            min={calendar.firstAge}
                            max={draft.personal.planningHorizonAge}
                          />
                          {countWhileSavingSwitch(
                            "spending",
                            item.appliesWhileSaving === true,
                            item.startAge ?? draft.personal.targetRetirementAge,
                            (on) =>
                              updateExpenseItem(item.id, {
                                appliesWhileSaving: on ? true : undefined,
                              }),
                          )}
                        </>
                      ) : (
                        <div className="grid grid-cols-2 gap-3">
                          <AgeBoundInput
                            yearOf={yearOf}
                            label={t("goals:sidebar.spending.from_age")}
                            value={item.startAge}
                            {...ageEdit((v) => patchExpenseItem(item.id, { startAge: v }))}
                            placeholder={t("goals:sidebar.spending.from_age_placeholder")}
                            min={calendar.firstAge}
                            // Spending that repeats covers two years or more. One year is
                            // a one-time amount, which has its own switch and age rule.
                            max={
                              item.endAge === undefined
                                ? draft.personal.planningHorizonAge
                                : Math.max(calendar.firstAge, item.endAge - 2)
                            }
                          />
                          <AgeBoundInput
                            yearOf={yearOf}
                            label={t("goals:sidebar.spending.to_age")}
                            value={item.endAge}
                            {...ageEdit((v) => patchExpenseItem(item.id, { endAge: v }))}
                            placeholder={`${draft.personal.planningHorizonAge}`}
                            min={toAgeMin}
                            max={Math.max(draft.personal.planningHorizonAge, toAgeMin)}
                            showLastPayment
                          />
                        </div>
                      )}
                      <div className="bg-muted/20 grid gap-3 rounded-lg border p-3">
                        <div className="grid gap-2 sm:grid-cols-[1fr_8rem] sm:items-center sm:gap-3">
                          <div className="min-w-0">
                            <div className="text-foreground text-xs font-semibold">
                              {t("goals:sidebar.spending.inflation_override")}
                            </div>
                            <div className="text-muted-foreground text-2xs mt-0.5 leading-tight">
                              {t("goals:sidebar.spending.inflation_override_help")}
                            </div>
                          </div>
                          <PercentOverrideInput
                            value={item.inflationRate}
                            placeholder={t("goals:sidebar.spending.plan_inflation_placeholder", {
                              pct: numberFormatting.formatDecimal(
                                draft.investment.inflationRate * 100,
                                { minimumFractionDigits: 1, maximumFractionDigits: 1 },
                              ),
                            })}
                            max={MAX_RETIREMENT_INFLATION}
                            onChange={(value) =>
                              updateExpenseItem(item.id, { inflationRate: value })
                            }
                          />
                        </div>
                      </div>
                    </div>
                  )}
                </div>
              );
            })}
            {expenseItems(draft.expenses).length === 0 && (
              <p className="text-muted-foreground rounded-md border border-dashed px-3 py-2 text-xs leading-relaxed">
                {t("goals:sidebar.spending.empty_hint")}
              </p>
            )}
            <div className="grid grid-cols-2 gap-2 pt-3">
              <button
                className="text-muted-foreground hover:text-foreground rounded-md border border-dashed py-1.5 text-xs transition-colors"
                onClick={() => addExpenseItem(t("goals:sidebar.spending.preset_living"))}
              >
                {t("goals:sidebar.spending.add_living")}
              </button>
              <button
                className="text-muted-foreground hover:text-foreground rounded-md border border-dashed py-1.5 text-xs transition-colors"
                onClick={() => addExpenseItem(t("goals:sidebar.spending.preset_healthcare"))}
              >
                {t("goals:sidebar.spending.add_healthcare")}
              </button>
              <button
                className="text-muted-foreground hover:text-foreground rounded-md border border-dashed py-1.5 text-xs transition-colors"
                onClick={() => addExpenseItem(t("goals:sidebar.spending.preset_housing"))}
              >
                {t("goals:sidebar.spending.add_housing")}
              </button>
              <button
                className="text-muted-foreground hover:text-foreground rounded-md border border-dashed py-1.5 text-xs transition-colors"
                onClick={() => addExpenseItem(t("goals:sidebar.spending.preset_travel"))}
              >
                {t("goals:sidebar.spending.add_travel")}
              </button>
              <button
                className="text-muted-foreground hover:text-foreground col-span-2 rounded-md border border-dashed py-1.5 text-xs transition-colors"
                onClick={() => addExpenseItem(t("goals:sidebar.spending.preset_other"))}
              >
                {t("goals:sidebar.spending.add_other")}
              </button>
            </div>
          </div>
        }
      />

      {/* ── Income Streams ── */}
      <SidebarCard
        kicker={t("goals:sidebar.income.kicker")}
        title={t("goals:sidebar.income.title")}
        editing={editingSection === "income"}
        onEdit={() => {
          setEditingSection("income");
          setExpandedIncomeId(null);
        }}
        onSave={saveDraft}
        onCancel={cancelEdit}
        dirty={dirty || pendingAgeEdit !== null}
        readContent={
          draft.incomeStreams.length > 0 ? (
            <div className="space-y-2.5">
              <div className="divide-border divide-y">
                {draft.incomeStreams.map((s) => {
                  const once = isOneTime({ startAge: s.startAge, endAge: incomeEndAge(s) });
                  return (
                    <SidebarMonthlyRow
                      key={s.id}
                      label={s.label || t("goals:sidebar.income.stream_fallback")}
                      meta={[
                        once
                          ? incomeAgeRangeLabel(s, draft.personal.planningHorizonAge, t)
                          : t("goals:sidebar.income.read_meta", {
                              type:
                                s.streamType === "dc"
                                  ? t("goals:sidebar.income.pension_fund")
                                  : t("goals:sidebar.income.income"),
                              start: s.startAge,
                              end: incomeEndAge(s) ?? draft.personal.planningHorizonAge,
                            }),
                        endsBeforeRetirement({ endAge: incomeEndAge(s) }, retirementStartsAt)
                          ? overBeforeRetirementLabel(
                              countsWhileSaving(
                                { ...s, endAge: incomeEndAge(s) },
                                calendar.firstAge,
                              ),
                              t,
                            )
                          : undefined,
                      ]
                        .filter(Boolean)
                        .join(" · ")}
                      amount={
                        incomeStreamMonthlyAmount(draft, s, calendar) * (once ? 12 : periodFactor)
                      }
                      currency={currency}
                      suffix={once ? "" : periodSuffix}
                    />
                  );
                })}
                {totalledIncomeStreams.length > 0 && (
                  <SidebarTotalRow
                    amount={
                      totalledIncomeStreams.reduce(
                        (sum, s) => sum + incomeStreamMonthlyAmount(draft, s, calendar),
                        0,
                      ) * periodFactor
                    }
                    currency={currency}
                    suffix={periodSuffix}
                  />
                )}
              </div>
            </div>
          ) : (
            <div className="space-y-2">
              <p className="text-muted-foreground text-xs">
                {t("goals:sidebar.income.none_configured")}
              </p>
              <p className="text-muted-foreground rounded-md border border-dashed px-2.5 py-2 text-xs leading-relaxed">
                {t("goals:sidebar.income.public_pensions_note")}
              </p>
            </div>
          )
        }
        editContent={
          <div className="space-y-3">
            {draft.incomeStreams.length > 0 && amountPeriodToggle}
            {draft.incomeStreams.map((s, index) => {
              const expanded = expandedIncomeId === s.id;
              const amount = incomeStreamMonthlyAmount(draft, s, calendar);
              const untilAge = incomeEndAge(draftWithPendingAge.incomeStreams[index]);
              const once = isOneTime({ startAge: s.startAge, endAge: untilAge });
              const factor = once ? 12 : periodFactor;
              // Once a fund pays out, nothing more goes into it, and an entered payout
              // replaces the estimate. Only a drawdown fund still needs its balance then.
              const alreadyPaying = s.startAge <= calendar.firstAge;
              const payoutEntered = alreadyPaying && s.monthlyAmount != null;
              const usesBalance = !payoutEntered || s.payoutMode === "drawdown";
              const growthMeta =
                s.annualGrowthRate !== undefined
                  ? t("goals:sidebar.income.growth_meta", {
                      pct: numberFormatting.formatPercent(s.annualGrowthRate, { digits: 1 }),
                    })
                  : s.adjustForInflation
                    ? t("goals:sidebar.income.inflation_indexed")
                    : t("goals:sidebar.income.fixed_nominal");
              const meta = [
                once
                  ? incomeAgeRangeLabel(s, draft.personal.planningHorizonAge, t)
                  : t("goals:sidebar.income.age_range", {
                      start: s.startAge,
                      end: incomeEndAge(s) ?? draft.personal.planningHorizonAge,
                    }),
                growthMeta,
                ...(s.streamType === "dc" && !payoutEntered
                  ? [t("goals:sidebar.income.balance_derived_payout")]
                  : []),
              ].join(" · ");

              return (
                <div
                  key={s.id}
                  className={`overflow-hidden rounded-lg border transition-colors ${
                    expanded ? "bg-muted/20" : "bg-transparent"
                  }`}
                >
                  <div className="flex items-center gap-2">
                    <button
                      type="button"
                      onClick={() => setExpandedIncomeId(expanded ? null : s.id)}
                      className="hover:bg-muted/30 flex min-w-0 flex-1 items-center gap-2 px-3 py-2.5 text-start transition-colors"
                      aria-expanded={expanded}
                    >
                      <Icons.ChevronDown
                        className={`text-muted-foreground h-3.5 w-3.5 shrink-0 transition-transform ${
                          expanded ? "rotate-180" : ""
                        }`}
                      />
                      <span className="min-w-0 flex-1">
                        <span className="text-foreground block truncate text-sm font-semibold">
                          {s.label || t("goals:sidebar.income.income")}
                        </span>
                        <span className="text-muted-foreground text-2xs mt-0.5 block truncate">
                          {meta}
                        </span>
                      </span>
                      <span className="text-foreground shrink-0 text-sm font-semibold tabular-nums">
                        {amountFormatting.formatAmount(amount * factor, currency)}
                        {!once && (
                          <span className="text-muted-foreground text-xs font-normal">
                            {periodSuffix}
                          </span>
                        )}
                      </span>
                    </button>
                    <button
                      type="button"
                      onClick={() => removeStream(s.id)}
                      className="text-muted-foreground hover:text-foreground me-2 rounded-md p-1 transition-colors"
                      aria-label={t("goals:sidebar.income.remove", {
                        label: s.label || t("goals:sidebar.income.item_fallback"),
                      })}
                    >
                      <Icons.X className="h-3.5 w-3.5" />
                    </button>
                  </div>

                  {expanded && (
                    <div className="space-y-4 border-t px-3 pt-3 pb-3">
                      <Input
                        value={s.label}
                        onChange={(e) => updateStream(s.id, { label: e.target.value })}
                        placeholder={t("goals:sidebar.income.name_placeholder")}
                        className="bg-muted/70 h-8 px-2 text-sm font-semibold shadow-none"
                      />
                      <div className="grid gap-2 sm:grid-cols-[1fr_auto] sm:items-center sm:gap-3">
                        <div className="min-w-0">
                          <div className="text-foreground text-xs font-semibold">
                            {t("goals:sidebar.income.income_type")}
                          </div>
                          <div className="text-muted-foreground text-2xs mt-0.5 leading-tight">
                            {t("goals:sidebar.income.income_type_help")}
                          </div>
                        </div>
                        <AnimatedToggleGroup<"db" | "dc">
                          variant="secondary"
                          size="xs"
                          items={[
                            { value: "db", label: t("goals:sidebar.income.income") },
                            { value: "dc", label: t("goals:sidebar.income.fund") },
                          ]}
                          value={s.streamType}
                          onValueChange={(value) => {
                            if (value === s.streamType) return;
                            updateStream(
                              s.id,
                              value === "dc"
                                ? {
                                    streamType: value,
                                    currentValue: s.currentValue ?? 0,
                                    monthlyContribution: s.monthlyContribution ?? 0,
                                    // An income amount would override the fund's payout.
                                    monthlyAmount: undefined,
                                    endAge: undefined,
                                  }
                                : { streamType: value },
                            );
                          }}
                        />
                      </div>
                      {s.streamType !== "dc" &&
                        frequencyToggle(once, (next) => {
                          // An age already past is moved to this year.
                          const at = Math.max(s.startAge, calendar.firstAge);
                          updateStream(s.id, {
                            // A new one-time amount is counted at its age, retired or not.
                            ...(next
                              ? { startAge: at, endAge: at + 1, appliesWhileSaving: true }
                              : { endAge: undefined }),
                            // The number in the box stays the one that was typed.
                            ...(s.monthlyAmount != null && {
                              monthlyAmount:
                                (s.monthlyAmount * factor) / (next ? 12 : periodFactor),
                            }),
                          });
                        })}
                      <div className="divide-border divide-y">
                        {s.streamType !== "dc" && (
                          <LeverRow
                            label={
                              once
                                ? t("goals:sidebar.income.amount_after_tax")
                                : perYear
                                  ? t("goals:sidebar.income.yearly_income_after_tax")
                                  : t("goals:sidebar.income.monthly_income_after_tax")
                            }
                            kind="money"
                            value={(s.monthlyAmount ?? 0) * factor}
                            onChange={(v) => updateStream(s.id, { monthlyAmount: v / factor })}
                            min={0}
                            max={sliderMaxFor(amount, 10000, 2500) * factor}
                            step={factor === 1 ? 50 : 500}
                            prefix={moneyPrefix}
                            suffix={once ? undefined : periodSuffix}
                            format={(v) => String(Math.round(v))}
                          />
                        )}
                        {s.streamType === "dc" && (
                          <>
                            {usesBalance && (
                              <LeverRow
                                label={t("goals:sidebar.income.current_fund_balance")}
                                kind="money"
                                value={s.currentValue ?? 0}
                                onChange={(v) => updateStream(s.id, { currentValue: v })}
                                min={0}
                                max={sliderMaxFor(s.currentValue ?? 0, 2_000_000, 250_000)}
                                step={1000}
                                prefix={moneyPrefix}
                                format={(v) => String(Math.round(v))}
                              />
                            )}
                            {!alreadyPaying && (
                              <LeverRow
                                label={t("goals:sidebar.income.monthly_fund_contribution")}
                                kind="money"
                                value={s.monthlyContribution ?? 0}
                                onChange={(v) => updateStream(s.id, { monthlyContribution: v })}
                                min={0}
                                max={sliderMaxFor(s.monthlyContribution ?? 0, 10000, 2500)}
                                step={50}
                                prefix={moneyPrefix}
                                suffix={t("goals:save_up.per_month_suffix")}
                                format={(v) => String(Math.round(v))}
                              />
                            )}
                            {!alreadyPaying && (
                              <LeverRow
                                label={t("goals:sidebar.income.fund_return_before_payout")}
                                hint={t("goals:sidebar.income.fund_return_hint")}
                                value={s.accumulationReturn ?? planAccumulationReturn(draft)}
                                onChange={(v) => updateStream(s.id, { accumulationReturn: v })}
                                onReset={() =>
                                  updateStream(s.id, { accumulationReturn: undefined })
                                }
                                canReset={s.accumulationReturn != null}
                                min={MIN_RETIREMENT_RETURN}
                                max={rateSliderMaxFor(
                                  s.accumulationReturn ?? planAccumulationReturn(draft),
                                  DEFAULT_RETURN_SLIDER_MAX,
                                  RATE_SLIDER_INCREMENT,
                                  MAX_RETIREMENT_RETURN,
                                )}
                                inputMax={MAX_RETIREMENT_RETURN}
                                step={0.001}
                                suffix="%"
                                format={formatRate}
                                warning={highReturnWarning(
                                  s.accumulationReturn ?? planAccumulationReturn(draft),
                                  t,
                                )}
                              />
                            )}
                            {!payoutEntered && (
                              <LeverRow
                                label={t("goals:sidebar.income.fund_payout_rate")}
                                value={s.payoutRate ?? DEFAULT_DC_PAYOUT_ESTIMATE_RATE}
                                onChange={(v) => updateStream(s.id, { payoutRate: v })}
                                min={0}
                                max={rateSliderMaxFor(
                                  s.payoutRate ?? DEFAULT_DC_PAYOUT_ESTIMATE_RATE,
                                  DEFAULT_DC_PAYOUT_SLIDER_MAX,
                                  RATE_SLIDER_INCREMENT,
                                  MAX_RETIREMENT_DC_PAYOUT_RATE,
                                )}
                                inputMax={MAX_RETIREMENT_DC_PAYOUT_RATE}
                                step={0.001}
                                suffix="%"
                                format={formatRate}
                              />
                            )}
                            <div className="grid gap-2 px-1 py-3 sm:grid-cols-[1fr_auto] sm:items-center sm:gap-3">
                              <div className="min-w-0">
                                <div className="text-foreground text-xs font-semibold">
                                  {t("goals:sidebar.income.fund_payout_mode")}
                                </div>
                                <div className="text-muted-foreground text-2xs mt-0.5 leading-tight">
                                  {t("goals:sidebar.income.fund_payout_mode_help")}
                                </div>
                              </div>
                              <AnimatedToggleGroup<PayoutMode>
                                variant="secondary"
                                size="xs"
                                items={[
                                  { value: "annuity", label: t("goals:sidebar.income.annuity") },
                                  { value: "drawdown", label: t("goals:sidebar.income.drawdown") },
                                ]}
                                value={s.payoutMode ?? "annuity"}
                                onValueChange={(value) => updateStream(s.id, { payoutMode: value })}
                              />
                            </div>
                            {s.payoutMode === "drawdown" && (
                              <LeverRow
                                label={t("goals:sidebar.income.fund_return_during_payout")}
                                hint={t("goals:sidebar.income.fund_return_hint")}
                                value={payoutPhaseReturn(s, draft)}
                                onChange={(v) => updateStream(s.id, { postPayoutReturn: v })}
                                onReset={() => updateStream(s.id, { postPayoutReturn: undefined })}
                                canReset={s.postPayoutReturn != null}
                                min={MIN_RETIREMENT_RETURN}
                                max={rateSliderMaxFor(
                                  payoutPhaseReturn(s, draft),
                                  DEFAULT_RETURN_SLIDER_MAX,
                                  RATE_SLIDER_INCREMENT,
                                  MAX_RETIREMENT_RETURN,
                                )}
                                inputMax={MAX_RETIREMENT_RETURN}
                                step={0.001}
                                suffix="%"
                                format={formatRate}
                                warning={highReturnWarning(payoutPhaseReturn(s, draft), t)}
                              />
                            )}
                            {alreadyPaying && (
                              <LeverRow
                                label={t("goals:sidebar.income.monthly_payout_after_tax")}
                                kind="money"
                                value={s.monthlyAmount ?? amount}
                                onChange={(v) => updateStream(s.id, { monthlyAmount: v })}
                                onReset={() => updateStream(s.id, { monthlyAmount: undefined })}
                                canReset={s.monthlyAmount != null}
                                min={0}
                                max={sliderMaxFor(s.monthlyAmount ?? amount, 10000, 2500)}
                                step={50}
                                prefix={moneyPrefix}
                                suffix={t("goals:save_up.per_month_suffix")}
                                format={(v) => String(Math.round(v))}
                              />
                            )}
                            {usesBalance && (
                              <p className="text-muted-foreground text-2xs px-1 leading-relaxed">
                                {t(
                                  s.payoutMode === "drawdown"
                                    ? "goals:sidebar.income.drawdown_note"
                                    : "goals:sidebar.income.payout_estimate_note",
                                  {
                                    pct: numberFormatting.formatPercent(
                                      s.payoutRate ?? DEFAULT_DC_PAYOUT_ESTIMATE_RATE,
                                      { digits: 1 },
                                    ),
                                  },
                                )}
                              </p>
                            )}
                          </>
                        )}
                        <LeverRow
                          label={
                            once ? t("goals:sidebar.at_age") : t("goals:sidebar.income.start_age")
                          }
                          hint={String(yearOf(s.startAge))}
                          value={s.startAge}
                          onChange={(v) => {
                            const startAge = Math.round(v);
                            updateStream(
                              s.id,
                              once ? { startAge, endAge: startAge + 1 } : { startAge },
                            );
                          }}
                          min={calendar.firstAge}
                          // Income that repeats keeps two paid years, so moving its start
                          // never turns it into a one-time amount or drops its end.
                          max={
                            once || untilAge === undefined
                              ? draft.personal.planningHorizonAge
                              : Math.max(s.startAge, untilAge - 2)
                          }
                          step={1}
                          format={(v) => String(Math.round(v))}
                        />
                      </div>
                      {s.streamType !== "dc" &&
                        once &&
                        countWhileSavingSwitch(
                          "income",
                          s.appliesWhileSaving === true,
                          s.startAge,
                          (on) => updateStream(s.id, { appliesWhileSaving: on ? true : undefined }),
                        )}
                      {s.streamType !== "dc" && !once && (
                        <AgeBoundInput
                          yearOf={yearOf}
                          label={t("goals:sidebar.income.until_age")}
                          value={s.endAge}
                          {...ageEdit((v) => patchStream(s.id, { endAge: v }))}
                          placeholder={t("goals:sidebar.income.until_age_placeholder")}
                          // Two paid years or more: one year is a one-time amount.
                          min={s.startAge + 2}
                          max={Math.max(draft.personal.planningHorizonAge, s.startAge + 2)}
                          showLastPayment
                        />
                      )}
                      <div className="bg-muted/20 grid gap-3 rounded-lg border p-3">
                        <div className="grid gap-2 sm:grid-cols-[1fr_auto] sm:items-center sm:gap-3">
                          <div className="min-w-0">
                            <div className="text-foreground text-xs font-semibold">
                              {t("goals:sidebar.income.income_growth")}
                            </div>
                            <div className="text-muted-foreground text-2xs mt-0.5 leading-tight">
                              {t("goals:sidebar.income.income_growth_help")}
                            </div>
                          </div>
                          <AnimatedToggleGroup<"indexed" | "fixed">
                            variant="secondary"
                            size="xs"
                            items={[
                              { value: "indexed", label: t("goals:sidebar.income.indexed") },
                              { value: "fixed", label: t("goals:sidebar.income.fixed") },
                            ]}
                            value={s.adjustForInflation ? "indexed" : "fixed"}
                            onValueChange={(value) =>
                              updateStream(s.id, {
                                adjustForInflation: value === "indexed",
                                annualGrowthRate: undefined,
                              })
                            }
                          />
                        </div>
                        <div className="border-border grid gap-2 border-t pt-3 sm:grid-cols-[1fr_8rem] sm:items-center sm:gap-3">
                          <div className="min-w-0">
                            <div className="text-foreground text-xs font-semibold">
                              {t("goals:sidebar.income.custom_annual_growth")}
                            </div>
                            <div className="text-muted-foreground text-2xs mt-0.5 leading-tight">
                              {t("goals:sidebar.income.custom_annual_growth_help")}
                            </div>
                          </div>
                          <PercentOverrideInput
                            value={s.annualGrowthRate}
                            placeholder={
                              s.adjustForInflation
                                ? t("goals:sidebar.income.growth_placeholder_inflation", {
                                    pct: numberFormatting.formatDecimal(
                                      draft.investment.inflationRate * 100,
                                      { minimumFractionDigits: 1, maximumFractionDigits: 1 },
                                    ),
                                  })
                                : t("goals:sidebar.income.growth_placeholder_fixed")
                            }
                            max={MAX_RETIREMENT_INCOME_GROWTH}
                            onChange={(value) => updateStream(s.id, { annualGrowthRate: value })}
                          />
                        </div>
                      </div>
                    </div>
                  )}
                </div>
              );
            })}
            <button
              className="text-muted-foreground hover:text-foreground flex w-full items-center justify-center gap-1 rounded-md border border-dashed py-1.5 text-xs transition-colors"
              onClick={() => addStream()}
            >
              <Icons.Plus className="h-3 w-3" /> {t("goals:sidebar.income.add_income")}
            </button>
            <button
              className="text-muted-foreground hover:text-foreground flex w-full items-center justify-center gap-1 rounded-md border border-dashed py-1.5 text-xs transition-colors"
              onClick={() =>
                addStream({
                  label: t("goals:sidebar.income.pension_fund"),
                  streamType: "dc",
                  startAge: draft.personal.targetRetirementAge,
                  monthlyAmount: undefined,
                  currentValue: 0,
                  monthlyContribution: 0,
                  adjustForInflation: false,
                })
              }
            >
              <Icons.Plus className="h-3 w-3" /> {t("goals:sidebar.income.add_pension_fund")}
            </button>
          </div>
        }
      />

      {/* ── Investment ── */}
      <SidebarCard
        kicker={t("goals:sidebar.assumptions.kicker")}
        title={t("goals:sidebar.assumptions.title")}
        editing={editingSection === "investment"}
        onEdit={() => setEditingSection("investment")}
        onSave={saveDraft}
        onCancel={cancelEdit}
        dirty={dirty}
        readContent={
          <div className="divide-border divide-y">
            <ConfigRow label={t("goals:sidebar.assumptions.return_before_retirement")}>
              {numberFormatting.formatPercent(draft.investment.preRetirementAnnualReturn)}
            </ConfigRow>
            <ConfigRow label={t("goals:sidebar.assumptions.return_during_retirement")}>
              {numberFormatting.formatPercent(draft.investment.retirementAnnualReturn)}
            </ConfigRow>
            <ConfigRow label={t("goals:sidebar.assumptions.annual_investment_fee")}>
              {numberFormatting.formatPercent(draft.investment.annualInvestmentFeeRate)}
            </ConfigRow>
            <ConfigRow label={t("goals:sidebar.assumptions.effective_before_return")}>
              {numberFormatting.formatPercent(effectivePreRetirementReturn)}
            </ConfigRow>
            <ConfigRow label={t("goals:sidebar.assumptions.effective_retirement_return")}>
              {numberFormatting.formatPercent(effectiveRetirementReturn)}
            </ConfigRow>
            <ConfigRow
              label={
                <InfoLabel label={t("goals:sidebar.assumptions.annual_volatility")}>
                  {t("goals:sidebar.assumptions.annual_volatility_tip")}
                </InfoLabel>
              }
            >
              {numberFormatting.formatPercent(draft.investment.annualVolatility)}
            </ConfigRow>
            <ConfigRow label={t("goals:sidebar.assumptions.inflation")}>
              {numberFormatting.formatPercent(draft.investment.inflationRate)}
            </ConfigRow>
          </div>
        }
        editContent={
          <div className="divide-border -my-1 divide-y">
            <LeverRow
              label={t("goals:sidebar.assumptions.return_before_retirement")}
              hint={t("goals:sidebar.plan.return_before_hint")}
              value={draft.investment.preRetirementAnnualReturn}
              onChange={(v) => setInvestment("preRetirementAnnualReturn", v)}
              min={0}
              max={rateSliderMaxFor(
                draft.investment.preRetirementAnnualReturn,
                DEFAULT_RETURN_SLIDER_MAX,
                RATE_SLIDER_INCREMENT,
                MAX_RETIREMENT_RETURN,
              )}
              inputMax={MAX_RETIREMENT_RETURN}
              step={0.001}
              suffix="%"
              format={formatRate}
              warning={highReturnWarning(draft.investment.preRetirementAnnualReturn, t)}
            />
            <LeverRow
              label={t("goals:sidebar.assumptions.return_during_retirement")}
              hint={t("goals:sidebar.plan.return_during_hint")}
              value={draft.investment.retirementAnnualReturn}
              onChange={(v) => setInvestment("retirementAnnualReturn", v)}
              min={0}
              max={rateSliderMaxFor(
                draft.investment.retirementAnnualReturn,
                DEFAULT_RETURN_SLIDER_MAX,
                RATE_SLIDER_INCREMENT,
                MAX_RETIREMENT_RETURN,
              )}
              inputMax={MAX_RETIREMENT_RETURN}
              step={0.001}
              suffix="%"
              format={formatRate}
              warning={highReturnWarning(draft.investment.retirementAnnualReturn, t)}
            />
            <LeverRow
              label={t("goals:sidebar.assumptions.annual_investment_fee")}
              value={draft.investment.annualInvestmentFeeRate}
              onChange={(v) => setInvestment("annualInvestmentFeeRate", v)}
              min={0}
              max={rateSliderMaxFor(
                draft.investment.annualInvestmentFeeRate,
                DEFAULT_FEE_SLIDER_MAX,
                FEE_SLIDER_INCREMENT,
                MAX_RETIREMENT_FEE,
              )}
              inputMax={MAX_RETIREMENT_FEE}
              step={0.0005}
              suffix="%"
              format={(v) => formatRate(v, 2)}
              warning={highFeeWarning(draft.investment.annualInvestmentFeeRate, t)}
            />
            <LeverRow
              label={
                <InfoLabel label={t("goals:sidebar.assumptions.annual_volatility")}>
                  {t("goals:sidebar.assumptions.annual_volatility_tip")}
                </InfoLabel>
              }
              value={draft.investment.annualVolatility}
              onChange={(v) => setInvestment("annualVolatility", v)}
              min={0}
              max={rateSliderMaxFor(
                draft.investment.annualVolatility,
                DEFAULT_VOLATILITY_SLIDER_MAX,
                VOLATILITY_SLIDER_INCREMENT,
                MAX_RETIREMENT_VOLATILITY,
              )}
              inputMax={MAX_RETIREMENT_VOLATILITY}
              step={0.005}
              suffix="%"
              format={formatRate}
              warning={highVolatilityWarning(draft.investment.annualVolatility, t)}
            />
            <LeverRow
              label={t("goals:sidebar.assumptions.inflation")}
              value={draft.investment.inflationRate}
              onChange={(v) => setInvestment("inflationRate", v)}
              min={0}
              max={rateSliderMaxFor(
                draft.investment.inflationRate,
                DEFAULT_INFLATION_SLIDER_MAX,
                RATE_SLIDER_INCREMENT,
                MAX_RETIREMENT_INFLATION,
              )}
              inputMax={MAX_RETIREMENT_INFLATION}
              step={0.001}
              suffix="%"
              format={formatRate}
              warning={highInflationWarning(draft.investment.inflationRate, t)}
            />
          </div>
        }
      />

      {/* ── Tax ── */}
      <SidebarCard
        kicker={t("goals:sidebar.taxes.kicker")}
        title={t("goals:sidebar.taxes.title")}
        editing={editingSection === "tax"}
        onEdit={() => setEditingSection("tax")}
        onSave={saveDraft}
        onCancel={cancelEdit}
        dirty={dirty}
        readContent={
          <div className="space-y-3">
            <div className="divide-border divide-y">
              <ConfigRow
                label={
                  <InfoLabel label={t("goals:sidebar.taxes.taxable_account_rate")}>
                    {t("goals:sidebar.taxes.taxable_account_rate_tip")}
                  </InfoLabel>
                }
              >
                {numberFormatting.formatPercent(draft.tax?.taxableWithdrawalRate ?? 0)}
              </ConfigRow>
              <ConfigRow
                label={
                  <InfoLabel label={t("goals:sidebar.taxes.tax_deferred_account_rate")}>
                    {t("goals:sidebar.taxes.tax_deferred_account_rate_tip")}
                  </InfoLabel>
                }
              >
                {numberFormatting.formatPercent(draft.tax?.taxDeferredWithdrawalRate ?? 0)}
              </ConfigRow>
              <ConfigRow
                label={
                  <InfoLabel label={t("goals:sidebar.taxes.tax_free_account_rate")}>
                    {t("goals:sidebar.taxes.tax_free_account_rate_tip")}
                  </InfoLabel>
                }
              >
                {numberFormatting.formatPercent(draft.tax?.taxFreeWithdrawalRate ?? 0)}
              </ConfigRow>
              <ConfigRow
                label={
                  <InfoLabel label={t("goals:sidebar.taxes.early_withdrawal_penalty")}>
                    {t("goals:sidebar.taxes.early_withdrawal_penalty_tip")}
                  </InfoLabel>
                }
              >
                {numberFormatting.formatPercent(draft.tax?.earlyWithdrawalPenaltyRate ?? 0)}
              </ConfigRow>
              {(draft.tax?.earlyWithdrawalPenaltyRate ?? 0) > 0 && (
                <ConfigRow
                  label={
                    <InfoLabel label={t("goals:sidebar.taxes.penalty_cutoff_age")}>
                      {t("goals:sidebar.taxes.penalty_cutoff_age_tip_read")}
                    </InfoLabel>
                  }
                >
                  {draft.tax?.earlyWithdrawalPenaltyAge ?? 59}
                </ConfigRow>
              )}
              {averageWithdrawalTaxRate > 0 && (
                <ConfigRow
                  label={
                    <InfoLabel label={t("goals:sidebar.taxes.estimated_avg_withdrawal_tax")}>
                      {t("goals:sidebar.taxes.estimated_avg_withdrawal_tax_tip")}
                    </InfoLabel>
                  }
                >
                  {numberFormatting.formatPercent(averageWithdrawalTaxRate, { digits: 1 })}
                </ConfigRow>
              )}
            </div>

            {taxBucketBalances && taxBucketTotal > 0 && (
              <div className="border-t pt-3">
                <p className="text-muted-foreground text-2xs mb-1.5 flex items-center gap-1 tracking-wider uppercase">
                  {t("goals:sidebar.taxes.account_buckets")}
                  <Tooltip>
                    <TooltipTrigger
                      render={
                        <button
                          type="button"
                          className="text-muted-foreground/70 hover:text-foreground rounded-full transition-colors"
                          aria-label={t("goals:sidebar.taxes.account_buckets_aria")}
                        />
                      }
                    >
                      <Icons.Info className="h-3 w-3" />
                    </TooltipTrigger>
                    <TooltipContent className="max-w-xs text-xs">
                      {t("goals:sidebar.taxes.account_buckets_tip")}
                    </TooltipContent>
                  </Tooltip>
                </p>
                <div className="divide-border divide-y">
                  <ConfigRow
                    label={
                      <InfoLabel label={t("goals:sidebar.taxes.taxable_bucket")}>
                        {t("goals:sidebar.taxes.taxable_bucket_tip")}
                      </InfoLabel>
                    }
                  >
                    {amountFormatting.formatAmount(taxBucketBalances.taxable, currency)}{" "}
                    <span className="text-muted-foreground ms-1 font-normal">
                      {pctOfTotal(taxBucketBalances.taxable, taxBucketTotal, numberFormatting)}
                    </span>
                  </ConfigRow>
                  <ConfigRow
                    label={
                      <InfoLabel label={t("goals:sidebar.taxes.tax_deferred_bucket")}>
                        {t("goals:sidebar.taxes.tax_deferred_bucket_tip")}
                      </InfoLabel>
                    }
                  >
                    {amountFormatting.formatAmount(taxBucketBalances.taxDeferred, currency)}{" "}
                    <span className="text-muted-foreground ms-1 font-normal">
                      {pctOfTotal(taxBucketBalances.taxDeferred, taxBucketTotal, numberFormatting)}
                    </span>
                  </ConfigRow>
                  <ConfigRow
                    label={
                      <InfoLabel label={t("goals:sidebar.taxes.tax_free_bucket")}>
                        {t("goals:sidebar.taxes.tax_free_bucket_tip")}
                      </InfoLabel>
                    }
                  >
                    {amountFormatting.formatAmount(taxBucketBalances.taxFree, currency)}{" "}
                    <span className="text-muted-foreground ms-1 font-normal">
                      {pctOfTotal(taxBucketBalances.taxFree, taxBucketTotal, numberFormatting)}
                    </span>
                  </ConfigRow>
                </div>
              </div>
            )}

            {allTaxRatesZero && taxBucketTotal > 0 && (
              <p className="text-muted-foreground text-2xs">
                {t("goals:sidebar.taxes.zero_rates_note")}
              </p>
            )}
          </div>
        }
        editContent={
          <div className="divide-border -my-1 divide-y">
            <LeverRow
              label={
                <InfoLabel label={t("goals:sidebar.taxes.taxable_account_rate")}>
                  {t("goals:sidebar.taxes.taxable_account_rate_edit_tip")}
                </InfoLabel>
              }
              value={draft.tax?.taxableWithdrawalRate ?? 0}
              onChange={(v) => setTax("taxableWithdrawalRate", v)}
              min={0}
              max={0.6}
              step={0.005}
              suffix="%"
              format={formatRate}
            />
            <LeverRow
              label={
                <InfoLabel label={t("goals:sidebar.taxes.tax_deferred_account_rate")}>
                  {t("goals:sidebar.taxes.tax_deferred_account_rate_edit_tip")}
                </InfoLabel>
              }
              value={draft.tax?.taxDeferredWithdrawalRate ?? 0}
              onChange={(v) => setTax("taxDeferredWithdrawalRate", v)}
              min={0}
              max={0.6}
              step={0.005}
              suffix="%"
              format={formatRate}
            />
            <LeverRow
              label={
                <InfoLabel label={t("goals:sidebar.taxes.tax_free_account_rate")}>
                  {t("goals:sidebar.taxes.tax_free_account_rate_edit_tip")}
                </InfoLabel>
              }
              value={draft.tax?.taxFreeWithdrawalRate ?? 0}
              onChange={(v) => setTax("taxFreeWithdrawalRate", v)}
              min={0}
              max={0.3}
              step={0.005}
              suffix="%"
              format={formatRate}
            />
            <LeverRow
              label={
                <InfoLabel label={t("goals:sidebar.taxes.early_withdrawal_penalty")}>
                  {t("goals:sidebar.taxes.early_withdrawal_penalty_edit_tip")}
                </InfoLabel>
              }
              hint={t("goals:sidebar.taxes.early_withdrawal_penalty_hint")}
              value={draft.tax?.earlyWithdrawalPenaltyRate ?? 0}
              onChange={(v) => setTax("earlyWithdrawalPenaltyRate", v)}
              min={0}
              max={0.3}
              step={0.005}
              suffix="%"
              format={formatRate}
            />
            <LeverRow
              label={
                <InfoLabel label={t("goals:sidebar.taxes.penalty_cutoff_age")}>
                  {t("goals:sidebar.taxes.penalty_cutoff_age_edit_tip")}
                </InfoLabel>
              }
              value={draft.tax?.earlyWithdrawalPenaltyAge ?? 59}
              onChange={(v) => setTax("earlyWithdrawalPenaltyAge", Math.round(v))}
              min={calendar.firstAge}
              max={draft.personal.planningHorizonAge}
              step={1}
              format={(v) => String(Math.round(v))}
            />
          </div>
        }
      />

      {/* ── Eligible Accounts ── */}
      {goalId && (
        <GoalFundingEditor
          goalId={goalId}
          goalType="retirement"
          dcLinkedAccountIds={dcLinkedAccountIds}
          fundingReviewOpen={fundingReviewOpen}
          onCloseFundingReview={onCloseFundingReview}
          editing={editingSection === "funding"}
          onEditingChange={(next) => setEditingSection(next ? "funding" : null)}
        />
      )}
    </fieldset>
  );
}
