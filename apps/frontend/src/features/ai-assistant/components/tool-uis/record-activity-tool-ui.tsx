import { Alert, AlertDescription, AlertTitle } from "@wealthfolio/ui/components/ui/alert";
import { useBalancePrivacy } from "@/hooks/use-balance-privacy";
import { localizeActivitySubtypeName, localizeActivityTypeName } from "@/lib/activity-utils";
import { ActivityType, QuoteMode } from "@/lib/constants";
import { useSettingsContext } from "@/lib/settings-provider";
import type { ActivityDetails } from "@/lib/types";
import type { AccountSelectOption } from "@/pages/activity/components/forms/fields";
import type { NewActivityFormValues } from "@/pages/activity/components/forms/schemas";
import type { TransferFormValues } from "@/pages/activity/components/forms/transfer-form";
import {
  ACTIVITY_FORM_CONFIG,
  type ActivityFormValues,
  type PickerActivityType,
} from "@/pages/activity/config/activity-form-config";
import { useActivityMutations } from "@/pages/activity/hooks/use-activity-mutations";
import type { ToolCallMessagePartProps } from "@assistant-ui/react";
import { makeAssistantToolUI } from "@assistant-ui/react";
import {
  Badge,
  Button,
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Skeleton,
  useAmountFormatting,
  useDateFormatting,
  type FormattingApi,
  buttonVariants,
  Spinner,
} from "@wealthfolio/ui";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { parse as dateFnsParse } from "date-fns";
import type { TFunction } from "i18next";
import type { ReactNode } from "react";
import { memo, useCallback, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";
import { useToolResultMark } from "../../hooks/use-tool-result-mark";
import { ChatNotUpdated } from "./chat-not-updated";
import { estimateDraftAmount } from "./shared";

// ============================================================================
// Types
// ============================================================================

interface RecordActivityArgs {
  activity_type: string;
  symbol?: string;
  activity_date: string;
  quantity?: number;
  unit_price?: number;
  amount?: number;
  fee?: number;
  tax?: number;
  account?: string;
  /** Set when the AI stated the activity's currency. */
  currency?: string;
  subtype?: string;
  notes?: string;
}

interface ActivityDraft {
  activityType: string;
  activityDate: string;
  symbol?: string;
  assetId?: string;
  assetName?: string;
  exchangeMic?: string;
  quoteCcy?: string;
  instrumentType?: string;
  providerId?: string;
  providerSymbol?: string;
  quantity?: number;
  unitPrice?: number;
  amount?: number;
  fee?: number;
  tax?: number;
  currency: string;
  fxRate?: number;
  accountId?: string;
  accountName?: string;
  subtype?: string;
  notes?: string;
  /** Who was paid, saved as the transaction's imported payee name. */
  payee?: string;
  priceSource: string;
  quoteMode: string;
  isCustomAsset: boolean;
  assetKind?: string;
}

interface ValidationResult {
  isValid: boolean;
  missingFields: string[];
  errors: ValidationError[];
}

interface ValidationError {
  field: string;
  message: string;
}

interface AccountOption {
  id: string;
  name: string;
  currency: string;
}

interface SubtypeOption {
  value: string;
  label: string;
}

interface ResolvedAsset {
  assetId: string;
  symbol: string;
  name: string;
  currency: string;
  exchange?: string;
  exchangeMic?: string;
  instrumentType?: string;
  providerId?: string;
  providerSymbol?: string;
}

interface RecordActivityOutput {
  draft: ActivityDraft;
  validation: ValidationResult;
  availableAccounts: AccountOption[];
  resolvedAsset?: ResolvedAsset;
  availableSubtypes: SubtypeOption[];
  // Persisted state from DB updates
  submitted?: boolean;
  createdActivityId?: string;
  createdAt?: string;
  /** What was saved where it differs from the AI's draft. */
  recorded?: RecordedActivity;
}

/** The account and currency the user confirmed, which the draft may lack. */
interface RecordedActivity {
  accountId: string;
  accountName?: string;
  currency: string;
}

// ============================================================================
// Date Helper
// ============================================================================

/**
 * Parse an ISO date string preserving the date/time as-is (no timezone conversion).
 */
function parseActivityDateToLocal(dateString: string): Date | undefined {
  const value = dateString.trim();
  if (!value) return undefined;

  const parsed = value.includes("T")
    ? dateFnsParse(value.substring(0, 19), "yyyy-MM-dd'T'HH:mm:ss", new Date())
    : dateFnsParse(value.substring(0, 10), "yyyy-MM-dd", new Date());

  if (Number.isFinite(parsed.getTime())) {
    return parsed;
  }

  return undefined;
}

function stringValue(value: unknown): string | undefined {
  return typeof value === "string" && value.trim() ? value : undefined;
}

function finiteNumberValue(value: unknown): number | undefined {
  if (value == null) return undefined;
  const numberValue = Number(value);
  return Number.isFinite(numberValue) ? numberValue : undefined;
}

function formatActivityDate(
  dateString: string,
  t: TFunction,
  formatting: Pick<FormattingApi, "formatCalendarDate">,
): string {
  const date = parseActivityDateToLocal(dateString);
  return date
    ? formatting.formatCalendarDate({
        year: date.getFullYear(),
        month: date.getMonth() + 1,
        day: date.getDate(),
      })
    : t("ai:recordActivity.invalidDate");
}

function displayPart(value: string | undefined): string | undefined {
  const trimmed = value?.trim();
  return trimmed || undefined;
}

function hasSameDisplayValue(a: string | undefined, b: string | undefined): boolean {
  const left = displayPart(a)?.toLowerCase();
  const right = displayPart(b)?.toLowerCase();
  return Boolean(left && right && left === right);
}

function joinDisplayParts(parts: (string | undefined)[]): string | undefined {
  const visibleParts = parts.filter((part): part is string => Boolean(displayPart(part)));
  return visibleParts.length > 0 ? visibleParts.join(" \u00b7 ") : undefined;
}

function formatExchange(resolvedAsset: ResolvedAsset | undefined): string | undefined {
  const exchange = displayPart(resolvedAsset?.exchange);
  const exchangeMic = displayPart(resolvedAsset?.exchangeMic);

  if (exchange && exchangeMic && !hasSameDisplayValue(exchange, exchangeMic)) {
    return `${exchange} (${exchangeMic})`;
  }

  return exchange ?? exchangeMic;
}

interface AssetSummary {
  primary: string;
  secondary?: string;
}

function getAssetSummary(
  draft: ActivityDraft,
  resolvedAsset: ResolvedAsset | undefined,
  t: TFunction,
): AssetSummary | undefined {
  const symbol = displayPart(resolvedAsset?.symbol) ?? displayPart(draft.symbol);
  const name = displayPart(resolvedAsset?.name) ?? displayPart(draft.assetName);
  const exchange = formatExchange(resolvedAsset);
  const currency = displayPart(resolvedAsset?.currency) ?? displayPart(draft.currency);

  if (!symbol && !name) {
    if (
      draft.activityType === ActivityType.DEPOSIT ||
      draft.activityType === ActivityType.WITHDRAWAL
    ) {
      return { primary: t("ai:recordActivity.cash"), secondary: currency };
    }
    return undefined;
  }

  return {
    primary: symbol ?? name ?? "",
    secondary: joinDisplayParts([
      hasSameDisplayValue(symbol, name) ? undefined : name,
      exchange,
      currency,
    ]),
  };
}

// ============================================================================
// Normalizer
// ============================================================================

function normalizeResult(result: unknown, fallbackCurrency: string): RecordActivityOutput | null {
  if (!result) return null;

  if (typeof result === "string") {
    try {
      return normalizeResult(JSON.parse(result), fallbackCurrency);
    } catch {
      return null;
    }
  }

  if (typeof result !== "object" || result === null) return null;

  const candidate = result as Record<string, unknown>;

  if ("data" in candidate && typeof candidate.data === "object") {
    return normalizeResult(candidate.data, fallbackCurrency);
  }

  const draftRaw = (candidate.draft ?? candidate) as Record<string, unknown>;
  const activityDate =
    stringValue(draftRaw.activityDate) ??
    stringValue(draftRaw.activity_date) ??
    new Date().toISOString();
  const draft: ActivityDraft = {
    activityType: (draftRaw.activityType as string) ?? (draftRaw.activity_type as string) ?? "",
    activityDate,
    symbol: (draftRaw.symbol as string) ?? undefined,
    assetId: (draftRaw.assetId as string) ?? (draftRaw.asset_id as string) ?? undefined,
    assetName: (draftRaw.assetName as string) ?? (draftRaw.asset_name as string) ?? undefined,
    exchangeMic: (draftRaw.exchangeMic as string) ?? (draftRaw.exchange_mic as string) ?? undefined,
    quoteCcy: (draftRaw.quoteCcy as string) ?? (draftRaw.quote_ccy as string) ?? undefined,
    instrumentType:
      (draftRaw.instrumentType as string) ?? (draftRaw.instrument_type as string) ?? undefined,
    providerId: (draftRaw.providerId as string) ?? (draftRaw.provider_id as string) ?? undefined,
    providerSymbol:
      (draftRaw.providerSymbol as string) ?? (draftRaw.provider_symbol as string) ?? undefined,
    quantity: finiteNumberValue(draftRaw.quantity),
    unitPrice: finiteNumberValue(draftRaw.unitPrice ?? draftRaw.unit_price),
    amount: finiteNumberValue(draftRaw.amount),
    fee: finiteNumberValue(draftRaw.fee),
    tax: finiteNumberValue(draftRaw.tax),
    currency: (draftRaw.currency as string) ?? fallbackCurrency,
    fxRate: finiteNumberValue(draftRaw.fxRate ?? draftRaw.fx_rate),
    accountId: (draftRaw.accountId as string) ?? (draftRaw.account_id as string) ?? undefined,
    accountName: (draftRaw.accountName as string) ?? (draftRaw.account_name as string) ?? undefined,
    subtype: (draftRaw.subtype as string) ?? undefined,
    notes: (draftRaw.notes as string) ?? undefined,
    payee: (draftRaw.payee as string) ?? undefined,
    priceSource: (draftRaw.priceSource as string) ?? (draftRaw.price_source as string) ?? "none",
    quoteMode:
      (draftRaw.quoteMode as string) ??
      (draftRaw.quote_mode as string) ??
      (draftRaw.pricingMode as string) ??
      (draftRaw.pricing_mode as string) ??
      "MARKET",
    isCustomAsset: Boolean(draftRaw.isCustomAsset ?? draftRaw.is_custom_asset ?? false),
    assetKind: (draftRaw.assetKind as string) ?? (draftRaw.asset_kind as string) ?? undefined,
  };

  const validationRaw = (candidate.validation ?? {}) as Record<string, unknown>;
  const validation: ValidationResult = {
    isValid: Boolean(validationRaw.isValid ?? validationRaw.is_valid ?? false),
    missingFields: Array.isArray(validationRaw.missingFields)
      ? validationRaw.missingFields
      : Array.isArray(validationRaw.missing_fields)
        ? validationRaw.missing_fields
        : [],
    errors: Array.isArray(validationRaw.errors) ? (validationRaw.errors as ValidationError[]) : [],
  };

  const accountsRaw = Array.isArray(candidate.availableAccounts)
    ? candidate.availableAccounts
    : Array.isArray(candidate.available_accounts)
      ? candidate.available_accounts
      : [];
  const availableAccounts: AccountOption[] = accountsRaw.map((acc: Record<string, unknown>) => ({
    id: (acc.id as string) ?? "",
    name: (acc.name as string) ?? "",
    currency: (acc.currency as string) ?? fallbackCurrency,
  }));

  const assetRaw = (candidate.resolvedAsset ?? candidate.resolved_asset) as
    | Record<string, unknown>
    | undefined;
  const resolvedAsset: ResolvedAsset | undefined = assetRaw
    ? {
        assetId: (assetRaw.assetId as string) ?? (assetRaw.asset_id as string) ?? "",
        symbol: (assetRaw.symbol as string) ?? "",
        name: (assetRaw.name as string) ?? "",
        currency: (assetRaw.currency as string) ?? fallbackCurrency,
        exchange: (assetRaw.exchange as string) ?? undefined,
        exchangeMic:
          (assetRaw.exchangeMic as string) ?? (assetRaw.exchange_mic as string) ?? undefined,
        instrumentType:
          (assetRaw.instrumentType as string) ?? (assetRaw.instrument_type as string) ?? undefined,
        providerId:
          (assetRaw.providerId as string) ?? (assetRaw.provider_id as string) ?? undefined,
        providerSymbol:
          (assetRaw.providerSymbol as string) ?? (assetRaw.provider_symbol as string) ?? undefined,
      }
    : undefined;

  const subtypesRaw = Array.isArray(candidate.availableSubtypes)
    ? candidate.availableSubtypes
    : Array.isArray(candidate.available_subtypes)
      ? candidate.available_subtypes
      : [];
  const availableSubtypes: SubtypeOption[] = subtypesRaw.map((st: Record<string, unknown>) => ({
    value: (st.value as string) ?? "",
    label: (st.label as string) ?? (st.value as string) ?? "",
  }));

  return {
    draft,
    validation,
    availableAccounts,
    resolvedAsset,
    availableSubtypes,
    submitted: candidate.submitted as boolean | undefined,
    createdActivityId:
      (candidate.createdActivityId as string) ??
      (candidate.created_activity_id as string) ??
      undefined,
    createdAt: (candidate.createdAt as string) ?? (candidate.created_at as string) ?? undefined,
    recorded: recordedActivity(candidate.recorded),
  };
}

function recordedActivity(value: unknown): RecordedActivity | undefined {
  if (typeof value !== "object" || value === null) return undefined;
  const raw = value as Record<string, unknown>;
  const accountId = stringValue(raw.accountId);
  const currency = stringValue(raw.currency);
  if (!accountId || !currency) return undefined;
  return { accountId, accountName: stringValue(raw.accountName), currency };
}

// ============================================================================
// Loading Skeleton
// ============================================================================

function RecordActivityLoadingSkeleton() {
  return (
    <Card className="bg-muted/40 border-primary/10">
      <CardHeader className="pb-3">
        <div className="flex items-center gap-2">
          <Skeleton className="h-5 w-32" />
          <Skeleton className="h-5 w-20" />
        </div>
      </CardHeader>
      <CardContent className="space-y-4">
        <div className="grid grid-cols-2 gap-4">
          <div className="space-y-2">
            <Skeleton className="h-4 w-16" />
            <Skeleton className="h-10 w-full" />
          </div>
          <div className="space-y-2">
            <Skeleton className="h-4 w-12" />
            <Skeleton className="h-10 w-full" />
          </div>
        </div>
        <div className="grid grid-cols-2 gap-4">
          <div className="space-y-2">
            <Skeleton className="h-4 w-16" />
            <Skeleton className="h-10 w-full" />
          </div>
          <div className="space-y-2">
            <Skeleton className="h-4 w-12" />
            <Skeleton className="h-10 w-full" />
          </div>
        </div>
        <div className="flex justify-end gap-2">
          <Skeleton className="h-9 w-20" />
          <Skeleton className="h-9 w-24" />
        </div>
      </CardContent>
    </Card>
  );
}

// ============================================================================
// Success State
// ============================================================================

interface SuccessStateProps {
  draft: ActivityDraft;
  createdActivityId?: string;
  currency: string;
  /** Shown under the link, such as a chat that couldn't be updated. */
  children?: ReactNode;
}

function SuccessState({ draft, createdActivityId, currency, children }: SuccessStateProps) {
  const amountFormatting = useAmountFormatting();
  const { t } = useTranslation();
  const { isBalanceHidden } = useBalancePrivacy();
  const dateFormatting = useDateFormatting();

  const formatting = { ...dateFormatting, ...amountFormatting };

  const { formatAmount: formatLocalizedAmount } = formatting;

  const formatAmount = useCallback(
    (value: number | undefined) => {
      if (value === undefined) return "-";
      if (isBalanceHidden) return "\u2022\u2022\u2022\u2022\u2022";
      return formatLocalizedAmount(value, currency);
    },
    [currency, formatLocalizedAmount, isBalanceHidden],
  );

  const activityTypeDisplay = localizeActivityTypeName(t, draft.activityType);

  return (
    <Card className="bg-muted/40 border-success/30">
      <CardHeader className="pb-3">
        <div className="flex items-center gap-2">
          <Icons.CheckCircle className="text-success h-5 w-5" />
          <CardTitle className="text-base">{t("ai:recordActivity.activityRecorded")}</CardTitle>
        </div>
      </CardHeader>
      <CardContent className="space-y-3">
        <div className="grid grid-cols-2 gap-x-4 gap-y-2 text-sm">
          <div>
            <span className="text-muted-foreground">{t("ai:recordActivity.typeLabel")}</span>{" "}
            <span className="font-medium">{activityTypeDisplay}</span>
          </div>
          <div>
            <span className="text-muted-foreground">{t("ai:recordActivity.dateLabel")}</span>{" "}
            <span className="font-medium">
              {formatActivityDate(draft.activityDate, t, dateFormatting)}
            </span>
          </div>
          {draft.symbol && (
            <div>
              <span className="text-muted-foreground">{t("ai:recordActivity.assetLabel")}</span>{" "}
              <span className="font-medium">{draft.symbol}</span>
            </div>
          )}
          {draft.quantity !== undefined && (
            <div>
              <span className="text-muted-foreground">{t("ai:recordActivity.quantityLabel")}</span>{" "}
              <span className="font-medium">{draft.quantity}</span>
            </div>
          )}
          {draft.amount !== undefined && (
            <div>
              <span className="text-muted-foreground">{t("ai:recordActivity.amountLabel")}</span>{" "}
              <span className="font-medium">{formatAmount(draft.amount)}</span>
            </div>
          )}
          {draft.accountName && (
            <div>
              <span className="text-muted-foreground">{t("ai:recordActivity.accountLabel")}</span>{" "}
              <span className="font-medium">{draft.accountName}</span>
            </div>
          )}
        </div>
        <div className="pt-2">
          <Link
            to={createdActivityId ? `/activities?id=${createdActivityId}` : "/activities"}
            className={buttonVariants({ variant: "outline", size: "sm" })}
          >
            <Icons.ArrowRight className="me-2 h-4 w-4 rtl:rotate-180" />
            {t("ai:recordActivity.viewInActivities")}
          </Link>
        </div>
        {children}
      </CardContent>
    </Card>
  );
}

// ============================================================================
// Helpers — bridge AI draft → per-type form config
// ============================================================================

/** Map the AI's activity type string to the picker key used by ACTIVITY_FORM_CONFIG. */
function toPickerActivityType(activityType: string): PickerActivityType | undefined {
  switch (activityType) {
    case ActivityType.BUY:
      return "BUY";
    case ActivityType.SELL:
      return "SELL";
    case ActivityType.DEPOSIT:
      return "DEPOSIT";
    case ActivityType.WITHDRAWAL:
      return "WITHDRAWAL";
    case ActivityType.DIVIDEND:
      return "DIVIDEND";
    case ActivityType.SPLIT:
      return "SPLIT";
    case ActivityType.FEE:
      return "FEE";
    case ActivityType.INTEREST:
      return "INTEREST";
    case ActivityType.TAX:
      return "TAX";
    case ActivityType.TRANSFER_IN:
    case ActivityType.TRANSFER_OUT:
      return "TRANSFER";
    default:
      return undefined;
  }
}

/**
 * Build a `Partial<ActivityDetails>` from the AI's draft so that
 * `ACTIVITY_FORM_CONFIG[type].getDefaults` can populate the per-type form.
 * Leaves `id` undefined so the form treats this as a create, not an edit.
 */
function draftToPseudoActivity(
  draft: ActivityDraft,
  resolvedAsset: ResolvedAsset | undefined,
): Partial<ActivityDetails> {
  const isTransfer =
    draft.activityType === ActivityType.TRANSFER_IN ||
    draft.activityType === ActivityType.TRANSFER_OUT;

  return {
    activityType: draft.activityType as ActivityType,
    date: parseActivityDateToLocal(draft.activityDate)?.toISOString(),
    accountId: draft.accountId ?? "",
    assetId: resolvedAsset?.assetId ?? draft.assetId ?? "",
    assetSymbol: resolvedAsset?.symbol ?? draft.symbol ?? "",
    assetName: resolvedAsset?.name ?? draft.assetName,
    quantity: draft.quantity != null ? String(draft.quantity) : null,
    unitPrice: draft.unitPrice != null ? String(draft.unitPrice) : null,
    amount: draft.amount != null ? String(draft.amount) : null,
    fee: draft.fee != null ? String(draft.fee) : null,
    tax: draft.tax != null ? String(draft.tax) : null,
    currency: draft.currency,
    fxRate: draft.fxRate != null ? String(draft.fxRate) : null,
    comment: draft.notes,
    subtype: draft.subtype,
    exchangeMic: resolvedAsset?.exchangeMic ?? draft.exchangeMic,
    instrumentType: resolvedAsset?.instrumentType ?? draft.instrumentType,
    assetQuoteMode: draft.quoteMode === "MANUAL" ? QuoteMode.MANUAL : QuoteMode.MARKET,
    // metadata.flow.is_external is what TransferForm uses to derive isExternal=true
    metadata: isTransfer ? { flow: { is_external: true } } : undefined,
  };
}

/**
 * Layer AI-specific fields on top of config defaults. The config can't infer
 * resolver-only form fields for a draft (they aren't on ActivityDetails).
 */
function aiSpecificDefaultOverrides(
  draft: ActivityDraft,
  resolvedAsset: ResolvedAsset | undefined,
): Record<string, unknown> {
  const overrides: Record<string, unknown> = {};

  // Authoritative quote currency from the AI's symbol resolver, when present.
  if (draft.quoteCcy ?? resolvedAsset?.currency) {
    overrides.symbolQuoteCcy = draft.quoteCcy ?? resolvedAsset?.currency;
  }
  if (resolvedAsset?.assetId) {
    overrides.existingAssetId = resolvedAsset.assetId;
  }
  if (draft.instrumentType ?? resolvedAsset?.instrumentType) {
    overrides.symbolInstrumentType = draft.instrumentType ?? resolvedAsset?.instrumentType;
  }
  // For AI-flagged custom assets, fall back to the activity currency the user
  // already approved. Safe because the asset is being created fresh — there is
  // no canonical quote currency to conflict with.
  if (draft.isCustomAsset && draft.currency && !draft.quoteCcy && !resolvedAsset?.currency) {
    overrides.symbolQuoteCcy = draft.currency;
  }

  // Asset metadata for the create-on-save path inside BuyForm/SellForm/DividendForm.
  const providerId = draft.providerId ?? resolvedAsset?.providerId;
  const providerSymbol = draft.providerSymbol ?? resolvedAsset?.providerSymbol;
  const exchangeMic = draft.exchangeMic ?? resolvedAsset?.exchangeMic;
  if (draft.isCustomAsset || providerId || providerSymbol || exchangeMic) {
    overrides.assetMetadata = {
      name: draft.assetName ?? draft.symbol,
      kind: draft.assetKind,
      exchangeMic,
      providerId,
      providerSymbol,
    };
  }

  return overrides;
}

/** The draft's field names, as the backend reports a missing one. */
const MISSING_FIELD_KEYS: Record<string, string> = {
  account_id: "ai:recordActivity.account",
  symbol: "ai:recordActivity.symbol",
  quantity: "ai:recordActivity.quantity",
  unit_price: "ai:recordActivity.unitPrice",
  amount: "ai:recordActivity.amount",
};

function missingFieldLabel(field: string, t: TFunction): string {
  const key = MISSING_FIELD_KEYS[field];
  return key ? t(key) : field;
}

/** The draft's validation once the user has picked the missing account. */
function withAccountPicked(validation: ValidationResult): ValidationResult {
  const missingFields = validation.missingFields.filter((field) => field !== "account_id");
  return {
    ...validation,
    missingFields,
    isValid: missingFields.length === 0 && validation.errors.length === 0,
  };
}

interface ValidationHintsProps {
  validation: ValidationResult;
}

function ValidationHints({ validation }: ValidationHintsProps) {
  const { t } = useTranslation();
  if (validation.errors.length === 0 && validation.missingFields.length === 0) {
    return null;
  }

  return (
    <Alert variant="warning" className="p-2 text-xs">
      <Icons.AlertTriangle />
      <AlertTitle>{t("ai:recordActivity.flaggedIssues")}</AlertTitle>
      <AlertDescription>
        <ul className="list-disc ps-4">
          {validation.errors.map((e, i) => (
            <li key={`err-${i}`}>
              <span className="font-medium">{e.field}:</span> {e.message}
            </li>
          ))}
          {validation.missingFields.map((f) => (
            <li key={`missing-${f}`}>
              {t("ai:recordActivity.missing", { field: missingFieldLabel(f, t) })}
            </li>
          ))}
        </ul>
      </AlertDescription>
    </Alert>
  );
}

interface DraftReviewProps {
  draft: ActivityDraft;
  validation: ValidationResult;
  resolvedAsset?: ResolvedAsset;
  activityTypeDisplay: string;
  isLoading: boolean;
  canConfirm: boolean;
  /** Offered as a picker when the draft came without an account. */
  accountChoices?: AccountOption[];
  pickedAccountId?: string;
  onPickAccount: (accountId: string) => void;
  onConfirm: () => void;
  onEdit: () => void;
}

interface AccountPickerProps {
  accounts: AccountOption[];
  value?: string;
  onChange: (accountId: string) => void;
  disabled: boolean;
}

/** The draft's account, chosen in place when the draft came without one. */
function AccountPicker({ accounts, value, onChange, disabled }: AccountPickerProps) {
  const { t } = useTranslation();
  const label = t("ai:recordActivity.account");
  const name = (account: AccountOption) => (
    <>
      {account.name} <span className="text-muted-foreground font-light">({account.currency})</span>
    </>
  );
  return (
    <div className="col-span-2">
      <div className="text-muted-foreground text-xs font-medium">{label}</div>
      <Select
        items={accounts.map((account) => ({ value: account.id, label: name(account) }))}
        value={value ?? ""}
        onValueChange={(next) => {
          if (typeof next === "string" && next) onChange(next);
        }}
        disabled={disabled}
      >
        <SelectTrigger aria-label={label} className="mt-1 h-8" data-testid="draft-account-select">
          <SelectValue placeholder={t("activity:select_account_placeholder")} />
        </SelectTrigger>
        <SelectContent className="max-h-[min(31.25rem,var(--available-height))] overflow-y-auto">
          {accounts.map((account) => (
            <SelectItem key={account.id} value={account.id}>
              {name(account)}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    </div>
  );
}

interface ReviewFieldProps {
  label: string;
  value: string;
  className?: string;
}

function ReviewField({ label, value, className }: ReviewFieldProps) {
  return (
    <div className={className}>
      <div className="text-muted-foreground text-xs font-medium">{label}</div>
      <div className="mt-1 truncate text-sm font-semibold">{value}</div>
    </div>
  );
}

function DraftReview({
  draft,
  validation,
  resolvedAsset,
  activityTypeDisplay,
  isLoading,
  canConfirm,
  accountChoices,
  pickedAccountId,
  onPickAccount,
  onConfirm,
  onEdit,
}: DraftReviewProps) {
  const amountFormatting = useAmountFormatting();
  const { t } = useTranslation();
  const { isBalanceHidden } = useBalancePrivacy();
  const dateFormatting = useDateFormatting();

  const formatting = { ...dateFormatting, ...amountFormatting };

  const { formatAmount: formatLocalizedAmount } = formatting;
  const formatAmount = useCallback(
    (value: number | undefined) => {
      if (value === undefined) return "-";
      if (isBalanceHidden) return "\u2022\u2022\u2022\u2022\u2022";
      return formatLocalizedAmount(value, draft.currency);
    },
    [draft.currency, formatLocalizedAmount, isBalanceHidden],
  );

  const assetSummary = getAssetSummary(draft, resolvedAsset, t);
  // Drafts state only user-provided amounts; trades preview the mirror calc.
  const estimatedAmount = estimateDraftAmount(draft, resolvedAsset?.instrumentType);

  return (
    <CardContent className="space-y-5">
      {assetSummary && (
        <div className="border-border/70 bg-background/60 flex min-w-0 items-start gap-3 rounded-lg border px-3 py-2.5">
          <div className="bg-muted flex size-9 shrink-0 items-center justify-center rounded-md">
            <Icons.ReceiptText className="text-muted-foreground size-4" />
          </div>
          <div className="min-w-0 flex-1">
            <div className="truncate text-base font-semibold">{assetSummary.primary}</div>
            {assetSummary.secondary && (
              <div className="text-muted-foreground mt-0.5 truncate text-xs font-medium">
                {assetSummary.secondary}
              </div>
            )}
          </div>
        </div>
      )}

      <div className="grid grid-cols-2 gap-x-6 gap-y-4 sm:grid-cols-4">
        <ReviewField label={t("ai:recordActivity.type")} value={activityTypeDisplay} />
        <ReviewField
          label={t("ai:recordActivity.date")}
          value={formatActivityDate(draft.activityDate, t, dateFormatting)}
        />
        {accountChoices ? (
          <AccountPicker
            accounts={accountChoices}
            value={pickedAccountId}
            onChange={onPickAccount}
            disabled={isLoading}
          />
        ) : (
          <ReviewField
            label={t("ai:recordActivity.account")}
            value={draft.accountName ?? draft.accountId ?? "-"}
          />
        )}
        {draft.quantity !== undefined && (
          <ReviewField label={t("ai:recordActivity.quantity")} value={String(draft.quantity)} />
        )}
        {draft.unitPrice !== undefined && (
          <ReviewField
            label={t("ai:recordActivity.unitPrice")}
            value={
              isBalanceHidden
                ? "\u2022\u2022\u2022\u2022\u2022"
                : amountFormatting.formatPrice(draft.unitPrice, draft.currency)
            }
          />
        )}
        {estimatedAmount !== undefined && (
          <ReviewField
            label={t("ai:recordActivity.amount")}
            value={formatAmount(estimatedAmount)}
          />
        )}
        {draft.fee !== undefined && (
          <ReviewField label={t("ai:recordActivity.fee")} value={formatAmount(draft.fee)} />
        )}
        {draft.tax !== undefined && (
          <ReviewField label={t("ai:recordActivity.tax")} value={formatAmount(draft.tax)} />
        )}
        {draft.subtype && (
          <ReviewField
            label={t("ai:recordActivity.subtype")}
            value={localizeActivitySubtypeName(t, draft.subtype)}
          />
        )}
        {draft.payee && <ReviewField label={t("ai:createRule.payee")} value={draft.payee} />}
      </div>

      {draft.notes && (
        <div className="border-border/70 rounded-lg border px-3 py-2.5 text-sm">
          <div className="text-muted-foreground text-xs font-medium">
            {t("ai:recordActivity.notes")}
          </div>
          <div className="mt-1 font-medium">{draft.notes}</div>
        </div>
      )}

      <ValidationHints validation={validation} />

      <div className="border-border/60 flex justify-end gap-2 border-t pt-4">
        <Button type="button" variant="ghost" size="sm" onClick={onEdit} disabled={isLoading}>
          {t("ai:recordActivity.edit")}
        </Button>
        <Button type="button" size="sm" onClick={onConfirm} disabled={isLoading || !canConfirm}>
          {isLoading && <Spinner className="me-2 h-4 w-4" />}
          {t("ai:recordActivity.confirm")}
        </Button>
      </div>
    </CardContent>
  );
}

// ============================================================================
// Draft Form — dispatcher
// ============================================================================

interface DraftFormProps {
  draft: ActivityDraft;
  validation: ValidationResult;
  availableAccounts: AccountOption[];
  resolvedAsset?: ResolvedAsset;
  /** Records the created activity in the chat. */
  mark: (resultPatch: Record<string, unknown>) => Promise<boolean>;
  /** The card's message is still streaming: nothing can be saved yet. */
  isStreaming: boolean;
  /** Whether the AI passed a currency, rather than the draft taking a default. */
  currencyStated: boolean;
  onSuccess: (createdActivityId: string, recorded: RecordedActivity) => void;
}

function DraftForm({
  draft: aiDraft,
  validation: aiValidation,
  availableAccounts,
  resolvedAsset,
  mark,
  isStreaming,
  currencyStated,
  onSuccess,
}: DraftFormProps) {
  const { t } = useTranslation();
  const { isBalanceHidden } = useBalancePrivacy();
  const { formatAmount } = useAmountFormatting();
  const [isEditing, setIsEditing] = useState(false);

  // A draft without an account offers the accounts in place; the one the user
  // picks fills the draft that Confirm and Edit use.
  const [pickedAccountId, setPickedAccountId] = useState<string>();
  const accountChoices =
    !aiDraft.accountId && availableAccounts.length > 0 ? availableAccounts : undefined;
  const pickedAccount = accountChoices?.find((account) => account.id === pickedAccountId);
  // Without an account, a cash draft took the base currency. It follows the
  // picked account unless the AI stated a currency; trades keep the asset's.
  const currencyFollowsAccount = !currencyStated && !aiDraft.symbol && !resolvedAsset;
  const draft = useMemo(
    () =>
      pickedAccount
        ? {
            ...aiDraft,
            accountId: pickedAccount.id,
            accountName: pickedAccount.name,
            ...(currencyFollowsAccount && pickedAccount.currency !== aiDraft.currency
              ? { currency: pickedAccount.currency, fxRate: undefined }
              : {}),
          }
        : aiDraft,
    [aiDraft, pickedAccount, currencyFollowsAccount],
  );
  const validation = useMemo(
    () => (pickedAccount ? withAccountPicked(aiValidation) : aiValidation),
    [aiValidation, pickedAccount],
  );

  const pickerType = useMemo(() => toPickerActivityType(draft.activityType), [draft.activityType]);
  const config = pickerType ? ACTIVITY_FORM_CONFIG[pickerType] : undefined;

  // Convert AI's account list into the per-type form's expected shape.
  const accountOptions: AccountSelectOption[] = useMemo(
    () =>
      availableAccounts.map((a) => ({
        value: a.id,
        label: a.name,
        currency: a.currency,
      })),
    [availableAccounts],
  );

  const pseudoActivity = useMemo(
    () => draftToPseudoActivity(draft, resolvedAsset),
    [draft, resolvedAsset],
  );

  const defaultValues = useMemo(() => {
    if (!config) return undefined;
    const base = config.getDefaults(pseudoActivity, accountOptions);
    const dateOverride = parseActivityDateToLocal(draft.activityDate)
      ? {}
      : { activityDate: undefined };
    return { ...base, ...aiSpecificDefaultOverrides(draft, resolvedAsset), ...dateOverride };
  }, [config, pseudoActivity, accountOptions, draft, resolvedAsset]);
  const canConfirm = Boolean(
    defaultValues && validation.isValid && parseActivityDateToLocal(draft.activityDate),
  );

  // Reuse the existing add-activity mutation — it already handles symbol
  // nesting (id, symbol, exchangeMic, quoteCcy, instrumentType, etc.),
  // numeric coercion, query invalidation, and error toasting.
  const { addActivityMutation } = useActivityMutations();

  const handleFormSubmit = useCallback(
    async (formData: ActivityFormValues) => {
      if (!config) return;
      try {
        const basePayload = config.toPayload(formData);
        // Charge forms omit untouched rates when editing stored activities.
        // This editor creates an activity, so retain the draft's rate; null clears win.
        if ((pickerType === "FEE" || pickerType === "TAX") && basePayload.fxRate === undefined) {
          basePayload.fxRate = draft.fxRate;
        }
        let activityType = config.activityType as NewActivityFormValues["activityType"];
        // TransferForm uses "in"/"out" direction; map it back to the actual
        // ActivityType for the create payload.
        if (pickerType === "TRANSFER") {
          const direction = (formData as TransferFormValues).direction;
          activityType = (
            direction === "in" ? ActivityType.TRANSFER_IN : ActivityType.TRANSFER_OUT
          ) as NewActivityFormValues["activityType"];
        }
        const submitData = {
          ...basePayload,
          activityType,
          payee: draft.payee,
          // A confirm or form save is the user's review of the shown draft;
          // AI-recorded activities never enter the review queue.
          needsReview: false,
        } as unknown as NewActivityFormValues;

        const created = await addActivityMutation.mutateAsync(submitData);
        // The account picked or edited in the card, which the AI's draft lacks.
        const accountId = created.accountId ?? submitData.accountId;
        const recorded: RecordedActivity = {
          accountId,
          accountName: availableAccounts.find((account) => account.id === accountId)?.name,
          currency: created.currency ?? submitData.currency ?? draft.currency,
        };
        // Saved: show it now, so the draft can't be confirmed again while
        // the chat is updated.
        onSuccess(created.id, recorded);

        // Persist that this draft was acted on so the tool card flips to
        // "submitted" state next time the thread is loaded.
        await mark({
          submitted: true,
          createdActivityId: created.id,
          createdAt: new Date().toISOString(),
          recorded,
        });
      } catch {
        // Error already surfaced via the mutation hook's toast handler.
      }
    },
    [
      config,
      pickerType,
      draft.fxRate,
      draft.currency,
      mark,
      onSuccess,
      addActivityMutation,
      availableAccounts,
    ],
  );

  const handleConfirm = useCallback(() => {
    if (!defaultValues || !canConfirm) return;
    // Confirming the card - with its amount visible - is the user's review of
    // the total, so attest it instead of letting the backend queue it again.
    void handleFormSubmit({ ...defaultValues, needsReview: false } as ActivityFormValues & {
      needsReview?: boolean;
    });
  }, [canConfirm, defaultValues, handleFormSubmit]);

  if (!config) {
    return (
      <Alert variant="destructive">
        <Icons.AlertCircle />
        <AlertTitle>
          {t("ai:recordActivity.unsupportedType", { type: draft.activityType })}
        </AlertTitle>
      </Alert>
    );
  }

  const FormComponent = config.component;
  const activityTypeDisplay = localizeActivityTypeName(t, draft.activityType);
  const cardTitle = isEditing
    ? t("ai:recordActivity.editActivity", { type: activityTypeDisplay })
    : t("ai:recordActivity.reviewActivity", { type: activityTypeDisplay });
  const headerAmount = estimateDraftAmount(draft, resolvedAsset?.instrumentType);
  const headerAmountLabel =
    headerAmount !== undefined
      ? isBalanceHidden
        ? "\u2022\u2022\u2022\u2022\u2022"
        : formatAmount(headerAmount, draft.currency)
      : undefined;

  return (
    <Card className="bg-muted/40 border-primary/10">
      <CardHeader className="pb-3">
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div className="min-w-0">
            <div className="flex flex-wrap items-center gap-2">
              <CardTitle className="text-base">{cardTitle}</CardTitle>
              {draft.isCustomAsset && (
                <Badge variant="warning" className="text-xs">
                  {t("ai:recordActivity.customAsset")}
                </Badge>
              )}
            </div>
            {draft.isCustomAsset && draft.symbol && (
              <p className="text-warning mt-1 text-xs">
                {t("ai:recordActivity.customAssetHint", { symbol: draft.symbol })}
              </p>
            )}
          </div>
          {headerAmountLabel && (
            <div className="text-end">
              <div className="text-muted-foreground text-xs font-medium">
                {t("ai:recordActivity.estimatedTotal")}
              </div>
              <div className="text-lg font-semibold tabular-nums">{headerAmountLabel}</div>
            </div>
          )}
        </div>
      </CardHeader>
      {!isEditing ? (
        <DraftReview
          draft={draft}
          validation={validation}
          resolvedAsset={resolvedAsset}
          activityTypeDisplay={activityTypeDisplay}
          isLoading={addActivityMutation.isPending}
          canConfirm={canConfirm && !isStreaming}
          accountChoices={accountChoices}
          pickedAccountId={pickedAccountId}
          onPickAccount={setPickedAccountId}
          onConfirm={handleConfirm}
          onEdit={() => setIsEditing(true)}
        />
      ) : (
        <CardContent>
          <ValidationHints validation={validation} />
          {/* The form has no payee field; the drafted payee is saved as shown. */}
          {draft.payee && (
            <ReviewField className="mb-4" label={t("ai:createRule.payee")} value={draft.payee} />
          )}
          <FormComponent
            accounts={accountOptions}
            defaultValues={defaultValues}
            onSubmit={handleFormSubmit}
            onCancel={() => setIsEditing(false)}
            isLoading={addActivityMutation.isPending || isStreaming}
            isEditing
          />
        </CardContent>
      )}
    </Card>
  );
}

// ============================================================================
// Main Component
// ============================================================================

type RecordActivityToolUIContentProps = ToolCallMessagePartProps<
  RecordActivityArgs,
  RecordActivityOutput
>;

function RecordActivityToolUIContentImpl({
  args,
  result,
  status,
  toolCallId,
}: RecordActivityToolUIContentProps) {
  const { t } = useTranslation();
  const { settings } = useSettingsContext();
  const baseCurrency = settings?.baseCurrency ?? "USD";
  const parsed = useMemo(() => normalizeResult(result, baseCurrency), [baseCurrency, result]);
  const { mark, retryMark, markFailed, isRetrying, isStreaming } = useToolResultMark(toolCallId);
  const [successState, setSuccessState] = useState<{
    submitted: boolean;
    createdActivityId?: string;
    recorded?: RecordedActivity;
  }>({ submitted: false });

  const isLoading = status?.type === "running";
  const isIncomplete = status?.type === "incomplete";

  const wasSubmitted = parsed?.submitted || successState.submitted;

  if (isLoading) {
    return <RecordActivityLoadingSkeleton />;
  }

  if (isIncomplete) {
    return (
      <Alert variant="destructive">
        <Icons.AlertCircle />
        <AlertTitle>{t("ai:recordActivity.failedPrepare")}</AlertTitle>
        <AlertDescription className="text-xs">
          {t("ai:recordActivity.interrupted")}
        </AlertDescription>
      </Alert>
    );
  }

  if (!parsed) {
    return (
      <Alert variant="destructive">
        <Icons.AlertCircle />
        <AlertTitle>{t("ai:recordActivity.noData")}</AlertTitle>
      </Alert>
    );
  }

  if (wasSubmitted) {
    const recorded = successState.recorded ?? parsed.recorded;
    const draft = recorded
      ? {
          ...parsed.draft,
          ...recorded,
          accountName:
            recorded.accountName ??
            (recorded.accountId === parsed.draft.accountId ? parsed.draft.accountName : undefined),
        }
      : parsed.draft;
    return (
      <SuccessState
        draft={draft}
        createdActivityId={parsed.createdActivityId ?? successState.createdActivityId}
        currency={draft.currency}
      >
        {markFailed ? (
          <ChatNotUpdated onRetry={() => void retryMark()} isRetrying={isRetrying} />
        ) : null}
      </SuccessState>
    );
  }

  return (
    <DraftForm
      draft={parsed.draft}
      validation={parsed.validation}
      availableAccounts={parsed.availableAccounts}
      resolvedAsset={parsed.resolvedAsset}
      mark={mark}
      isStreaming={isStreaming}
      currencyStated={Boolean(args?.currency?.trim())}
      onSuccess={(createdActivityId, recorded) => {
        setSuccessState({ submitted: true, createdActivityId, recorded });
      }}
    />
  );
}

// ============================================================================
// Export
// ============================================================================

const RecordActivityToolUIContent = memo(RecordActivityToolUIContentImpl);

export const RecordActivityToolUI = makeAssistantToolUI<RecordActivityArgs, RecordActivityOutput>({
  toolName: "record_activity",
  render: (props) => {
    return <RecordActivityToolUIContent {...props} />;
  },
});
