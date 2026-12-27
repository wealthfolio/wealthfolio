import { fromDate, getLocalTimeZone, toCalendarDateTime, toZoned } from "@internationalized/date";
import { useMemo, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import {
  Button,
  CurrencyInput,
  DatePickerInput,
  FormRowGroup,
  FormRowLabel,
  Icons,
  Input,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Sheet,
  SheetContent,
  SheetDescription,
  SheetFooter,
  SheetHeader,
  SheetTitle,
  Switch,
  Textarea,
  formRowClassName,
  formRowValueClassName,
  localizeDecimalString,
  parseLocalizedDecimalString,
  useLocalizationSettings,
  useNumberFormatting,
  type SymbolSearchResult,
} from "@wealthfolio/ui";

import TickerSearchInput from "@/components/ticker-search";
import {
  isAssetIdentityRequired,
  localizeActivitySubtypeName,
  localizeActivityTypeName,
  supportsPerformanceBoundary,
} from "@/lib/activity-utils";
import { INSTRUMENT_TYPE_OPTIONS, SUBTYPES_BY_ACTIVITY_TYPE } from "@/lib/constants";
import { cn } from "@/lib/utils";
import { useSettingsContext } from "@/lib/settings-provider";
import type { DraftActivity } from "../context";
import type { ActivityImportProfile } from "../utils/activity-import-profile";
import { formatDraftErrors } from "../utils/draft-validation-messages";
import {
  buildSymbolSelectionUpdates,
  getDraftGeneralReasons,
  getDraftLineNumber,
  type ReviewReason,
} from "./import-review-list-utils";

// ─────────────────────────────────────────────────────────────────────────────
// Shared sheet pieces (also used by the holdings review on phones)
// ─────────────────────────────────────────────────────────────────────────────

const REASON_STYLE = {
  error: { className: "text-destructive", Icon: Icons.AlertCircle },
  warning: { className: "text-warning", Icon: Icons.AlertTriangle },
  info: { className: "text-muted-foreground", Icon: Icons.Info },
} as const;

/** Icon-and-text lines, as transfer review writes a row's status under it. */
export function ReviewReasonLines({
  reasons,
  className,
}: {
  reasons: ReviewReason[];
  className?: string;
}) {
  if (reasons.length === 0) return null;
  return (
    <div className={cn("space-y-0.5", className)}>
      {reasons.map((reason, index) => {
        const { className: toneClassName, Icon } = REASON_STYLE[reason.tone];
        return (
          <p key={index} className={cn("flex items-start gap-1.5 text-xs", toneClassName)}>
            <Icon className="mt-0.5 h-3 w-3 shrink-0" aria-hidden="true" />
            <span>{reason.text}</span>
          </p>
        );
      })}
    </div>
  );
}

interface ReviewEditorSheetProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: ReactNode;
  description: ReactNode;
  children: ReactNode;
  footer: ReactNode;
}

/** A bottom sheet in the shape of the phone activity form: floating header, footer actions. */
export function ReviewEditorSheet({
  open,
  onOpenChange,
  title,
  description,
  children,
  footer,
}: ReviewEditorSheetProps) {
  return (
    <Sheet open={open} onOpenChange={onOpenChange}>
      <SheetContent
        side="bottom"
        className="mx-1 flex flex-col overflow-hidden rounded-t-4xl p-0 [--overlay-max-height:90dvh]"
      >
        <SheetHeader floating className="shrink-0 px-6 py-4">
          <div className="flex flex-col items-center space-y-1">
            <SheetTitle>{title}</SheetTitle>
            <SheetDescription>{description}</SheetDescription>
          </div>
        </SheetHeader>
        <div className="isolate min-h-0 flex-auto scroll-pt-(--sheet-header-height) scroll-pb-12 overflow-y-auto pt-(--sheet-header-height)">
          <div className="space-y-4 p-4">{children}</div>
        </div>
        <SheetFooter className="shrink-0 border-t px-6 py-4 shadow-[0_-4px_6px_-1px_rgba(0,0,0,0.05)]">
          <div className="flex w-full gap-3">{footer}</div>
        </SheetFooter>
      </SheetContent>
    </Sheet>
  );
}

/** A field's own messages, under its row. */
export function FieldMessages({ errors, warnings }: { errors: string[]; warnings: string[] }) {
  return (
    <ReviewReasonLines
      className="px-4 pb-3"
      reasons={[
        ...errors.map((text) => ({ tone: "error" as const, text })),
        ...warnings.map((text) => ({ tone: "warning" as const, text })),
      ]}
    />
  );
}

/** A row for a number kept as text, so a value the file wrote wrongly stays visible. */
/**
 * A number written the way the app's locale writes it ("1,5" in German), handed
 * on as the exact decimal text the grid stores ("1.5"), "" when cleared, or
 * undefined while the text isn't a number.
 */
export function EditorNumberRow({
  label,
  value,
  onChange,
  invalid,
}: {
  label: string;
  value: string;
  onChange: (value: string | undefined) => void;
  invalid?: boolean;
}) {
  const numbers = useNumberFormatting();
  const { locale } = useLocalizationSettings();
  const [text, setText] = useState(() => localizeDecimalString(value, numbers));
  const parse = (next: string) =>
    next.trim() === "" ? "" : parseLocalizedDecimalString(next, locale);
  return (
    <label className="flex min-h-14 items-center gap-3 px-4">
      <FormRowLabel>{label}</FormRowLabel>
      <Input
        inputMode="decimal"
        value={text}
        onChange={(event) => {
          setText(event.target.value);
          onChange(parse(event.target.value));
        }}
        aria-invalid={invalid || parse(text) === undefined || undefined}
        className="aria-invalid:text-destructive ms-auto h-auto min-w-0 flex-1 border-0 bg-transparent px-0 text-end text-base shadow-none dark:bg-transparent"
      />
    </label>
  );
}

export function EditorCurrencyRow({
  label,
  value,
  onChange,
}: {
  label: string;
  value: string;
  onChange: (value: string) => void;
}) {
  return (
    <div className="flex min-h-14 items-center gap-3 px-4">
      <FormRowLabel>{label}</FormRowLabel>
      <CurrencyInput
        value={value}
        onChange={onChange}
        valueDisplay="code"
        aria-label={label}
        // Fills the rest of the row, so a tap anywhere past the label opens it
        className="text-muted-foreground h-auto min-w-0 flex-1 justify-end border-0 bg-transparent px-0 text-base shadow-none dark:bg-transparent"
      />
    </div>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// Draft row editor
// ─────────────────────────────────────────────────────────────────────────────

/** Fields the review grid edits, in the order the sheet shows them. */
const EDITOR_FIELDS = [
  "activityType",
  "subtype",
  "activityDate",
  "accountId",
  "symbol",
  "instrumentType",
  "quantity",
  "unitPrice",
  "amount",
  "fee",
  "tax",
  "currency",
  "fxRate",
  "isExternal",
  "payee",
  "description",
  "comment",
] as const;

type EditorField = (typeof EDITOR_FIELDS)[number];

/** Base UI's select has no empty value; this stands for "no subtype" or "auto". */
const NO_VALUE = "__none__";

/**
 * Drafts hold ISO timestamps such as "2025-03-05T00:00:00.000Z", which the date
 * picker's own string parsing rejects; read them as the review grid does.
 */
function pickerDate(value: string | Date | undefined, timezone: string) {
  const date = typeof value === "string" ? new Date(value) : value;
  if (!date || Number.isNaN(date.getTime())) return undefined;
  // The picker reads the device's clock; give it the app timezone's wall time, as the grid shows
  return toZoned(toCalendarDateTime(fromDate(date, timezone)), getLocalTimeZone()).toDate();
}

/** The instant a wall time picked on the device's clock means in the app timezone. */
function fromPickerDate(date: Date, timezone: string) {
  return toZoned(toCalendarDateTime(fromDate(date, getLocalTimeZone())), timezone).toDate();
}

const NUMBER_FIELDS = ["quantity", "unitPrice", "amount", "fee", "tax", "fxRate"] as const;

/** Draft fields held as text (or a number typed as text). */
type TextField =
  | (typeof NUMBER_FIELDS)[number]
  | "activityType"
  | "subtype"
  | "accountId"
  | "instrumentType"
  | "symbol"
  | "exchangeMic"
  | "currency"
  | "payee"
  | "description"
  | "comment";

export interface ImportReviewRowEditorProps {
  /**
   * The row being edited, kept while the sheet closes so its content stays.
   * Give the editor a new `key` each time it opens: it starts from the draft.
   */
  draft: DraftActivity | null;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onDraftUpdate: (rowIndex: number, updates: Partial<DraftActivity>) => void;
  onLeaveOut?: (rowIndex: number) => void;
  onInclude?: (rowIndex: number) => void;
  importProfile: ActivityImportProfile;
  accounts: { id: string; name: string }[];
}

/**
 * One review row as a phone form. Save hands the changed fields to the same
 * draft update the grid uses, so the row is validated the same way.
 */
export function ImportReviewRowEditor({
  draft,
  open,
  onOpenChange,
  onDraftUpdate,
  onLeaveOut,
  onInclude,
  importProfile,
  accounts,
}: ImportReviewRowEditorProps) {
  const { t } = useTranslation();
  const [edits, setEdits] = useState<Partial<Record<keyof DraftActivity, unknown>>>({});
  // Number fields whose text isn't a number yet; Save waits for them
  const [unparsed, setUnparsed] = useState<ReadonlySet<string>>(() => new Set());

  if (!draft) return null;

  const changedUpdates = () =>
    Object.fromEntries(
      Object.entries(edits).filter(
        ([field, value]) => !Object.is(value, draft[field as keyof DraftActivity]),
      ),
    ) as Partial<DraftActivity>;

  const handleSave = () => {
    const updates = changedUpdates();
    if (Object.keys(updates).length > 0) onDraftUpdate(draft.rowIndex, updates);
    onOpenChange(false);
  };

  const isSkipped = draft.status === "skipped";
  const line = getDraftLineNumber(draft);

  return (
    <ReviewEditorSheet
      open={open}
      onOpenChange={onOpenChange}
      title={t("activity:import.phone.review.editTitle")}
      description={t("activity:import.phone.review.line", { line })}
      footer={
        <>
          {isSkipped && onInclude ? (
            <Button
              type="button"
              variant="outline"
              className="flex-1"
              onClick={() => {
                onInclude(draft.rowIndex);
                onOpenChange(false);
              }}
            >
              {t("activity:import.phone.review.includeRow")}
            </Button>
          ) : !isSkipped && onLeaveOut ? (
            <Button
              type="button"
              variant="outline"
              className="flex-1"
              onClick={() => {
                onLeaveOut(draft.rowIndex);
                onOpenChange(false);
              }}
            >
              {t("activity:import.phone.review.leaveOutRow")}
            </Button>
          ) : null}
          <Button
            type="button"
            className="flex-1 font-medium"
            onClick={handleSave}
            disabled={unparsed.size > 0}
          >
            <Icons.Check className="me-2 h-4 w-4" aria-hidden="true" />
            {t("common:save")}
          </Button>
        </>
      }
    >
      <DraftEditorFields
        draft={draft}
        edits={edits}
        onEdit={(updates) => setEdits((current) => ({ ...current, ...updates }))}
        onNumberParsed={(field, parsed) =>
          setUnparsed((current) => {
            if (current.has(field) === !parsed) return current;
            const next = new Set(current);
            if (parsed) next.delete(field);
            else next.add(field);
            return next;
          })
        }
        importProfile={importProfile}
        accounts={accounts}
      />
    </ReviewEditorSheet>
  );
}

interface DraftEditorFieldsProps {
  draft: DraftActivity;
  edits: Partial<Record<keyof DraftActivity, unknown>>;
  onEdit: (updates: Partial<Record<keyof DraftActivity, unknown>>) => void;
  /** Whether a number field's text reads as a number. */
  onNumberParsed: (field: string, parsed: boolean) => void;
  importProfile: ActivityImportProfile;
  accounts: { id: string; name: string }[];
}

function DraftEditorFields({
  draft,
  edits,
  onEdit,
  onNumberParsed,
  importProfile,
  accounts,
}: DraftEditorFieldsProps) {
  const { t } = useTranslation();
  const timezone = useLocalizationSettings().timezone || getLocalTimeZone();
  const { settings } = useSettingsContext();
  const fallbackCurrency = settings?.baseCurrency ?? "USD";

  const fieldsShown = useMemo(
    () =>
      new Set<string>(
        EDITOR_FIELDS.filter((field) =>
          (importProfile.reviewColumns as readonly string[]).includes(field),
        ),
      ),
    [importProfile.reviewColumns],
  );
  const shows = (field: EditorField) => fieldsShown.has(field);
  const valueOf = <K extends keyof DraftActivity>(field: K): DraftActivity[K] =>
    (field in edits ? edits[field] : draft[field]) as DraftActivity[K];
  const textOf = (field: TextField) => {
    const value = valueOf(field);
    return value == null ? "" : String(value);
  };

  // A field's messages describe the value it held when the row was checked;
  // once the field is changed they no longer apply until the row is saved.
  const messagesFor = (field: EditorField) =>
    field in edits
      ? { errors: [], warnings: [] }
      : {
          errors: formatDraftErrors(
            t,
            draft.errors?.[field] ?? [],
            draft.localErrorMessages?.[field],
          ),
          warnings: draft.warnings?.[field] ?? [],
        };

  const activityType = textOf("activityType");
  const subtype = textOf("subtype");

  const typeItems = importProfile.allowedActivityTypes.map((type) => ({
    value: type,
    label: localizeActivityTypeName(t, type),
  }));
  const subtypeItems = [
    { value: NO_VALUE, label: t("activity:import.columns.none") },
    ...(SUBTYPES_BY_ACTIVITY_TYPE[activityType.toUpperCase()] ?? []).map((value) => ({
      value,
      label: localizeActivitySubtypeName(t, value),
    })),
  ];
  const accountItems = accounts.map((account) => ({ value: account.id, label: account.name }));
  const instrumentItems = [
    { value: NO_VALUE, label: t("activity:import.columns.auto") },
    ...INSTRUMENT_TYPE_OPTIONS.map((option) => ({
      value: option.value,
      label: t(`asset:createSecurity.instrumentType.${option.value.toLowerCase()}`),
    })),
  ];

  const selectRow = (
    field: "activityType" | "subtype" | "accountId" | "instrumentType",
    label: string,
    items: { value: string; label: string }[],
    placeholder?: string,
  ) => {
    const messages = messagesFor(field);
    const current = textOf(field);
    return (
      <div key={field}>
        <Select
          items={items}
          value={current || (items[0]?.value === NO_VALUE ? NO_VALUE : null)}
          onValueChange={(next) =>
            onEdit({ [field]: next === NO_VALUE || next == null ? undefined : String(next) })
          }
        >
          <SelectTrigger
            className={formRowClassName}
            aria-invalid={messages.errors.length > 0 || undefined}
          >
            <FormRowLabel>{label}</FormRowLabel>
            <SelectValue className={formRowValueClassName} placeholder={placeholder} />
          </SelectTrigger>
          <SelectContent>
            {items.map((item) => (
              <SelectItem key={item.value} value={item.value}>
                {item.label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        <FieldMessages {...messages} />
      </div>
    );
  };

  const handleSymbolSelect = (symbol: string, result?: SymbolSearchResult) => {
    if (result) {
      // Built on the staged edits, so a currency changed in the sheet isn't put back
      const staged = { ...draft, ...edits } as DraftActivity;
      onEdit(buildSymbolSelectionUpdates(staged, result, fallbackCurrency));
    } else {
      onEdit({ symbol: symbol.trim().toUpperCase() });
    }
  };

  const symbolClearable = !isAssetIdentityRequired(activityType, subtype || undefined);
  const numberLabels: Record<(typeof NUMBER_FIELDS)[number], string> = {
    quantity: t("activity:import.columns.quantity"),
    unitPrice: t("activity:import.columns.price"),
    amount: t("activity:import.columns.amount"),
    fee: t("activity:import.columns.fee"),
    tax: t("activity:import.columns.tax"),
    fxRate: t("activity:import.columns.fxRate"),
  };

  const generalReasons = getDraftGeneralReasons(t, draft, fieldsShown);
  const dateMessages = messagesFor("activityDate");
  const symbolMessages = messagesFor("symbol");
  const currencyMessages = messagesFor("currency");
  const payeeMessages = messagesFor("payee");
  const descriptionMessages = messagesFor("description");
  const commentMessages = messagesFor("comment");
  const showsText = shows("payee") || shows("description") || shows("comment");

  return (
    <>
      <ReviewReasonLines reasons={generalReasons} className="px-1" />

      <FormRowGroup>
        {shows("activityType") &&
          selectRow("activityType", t("activity:import.columns.type"), typeItems, draft.typeInFile)}
        {shows("subtype") &&
          subtypeItems.length > 1 &&
          selectRow("subtype", t("activity:import.columns.subtype"), subtypeItems)}
        {shows("activityDate") && (
          <div>
            <div className="flex min-h-14 flex-row flex-wrap items-center gap-x-3 gap-y-0 px-4">
              <FormRowLabel>{t("activity:import.columns.dateTime")}</FormRowLabel>
              <DatePickerInput
                value={pickerDate(valueOf("activityDate"), timezone)}
                onChange={(date) =>
                  onEdit({ activityDate: date && fromPickerDate(date, timezone) })
                }
                enableTime
                appearance="row"
                className="ms-auto min-w-0"
              />
            </div>
            <FieldMessages {...dateMessages} />
          </div>
        )}
        {shows("accountId") &&
          selectRow("accountId", t("activity:import.columns.account"), accountItems)}
      </FormRowGroup>

      {(shows("symbol") || shows("instrumentType")) && (
        <FormRowGroup>
          {shows("symbol") && (
            <div>
              <div className="flex min-h-14 items-center gap-3 px-4">
                <FormRowLabel>{t("activity:import.columns.symbol")}</FormRowLabel>
                <TickerSearchInput
                  value={textOf("symbol") || undefined}
                  selectedExchangeMic={textOf("exchangeMic") || undefined}
                  defaultCurrency={textOf("currency") || fallbackCurrency}
                  onSelectResult={handleSymbolSelect}
                  onClear={
                    symbolClearable ? () => onEdit({ symbol: "", assetId: undefined }) : undefined
                  }
                  aria-label={t("activity:import.columns.symbol")}
                  className="ms-auto h-auto w-auto min-w-0 flex-1 justify-end border-0 bg-transparent px-0 text-base shadow-none dark:bg-transparent"
                />
              </div>
              <FieldMessages {...symbolMessages} />
            </div>
          )}
          {shows("instrumentType") &&
            selectRow("instrumentType", t("activity:import.columns.instrument"), instrumentItems)}
        </FormRowGroup>
      )}

      <FormRowGroup>
        {NUMBER_FIELDS.filter((field) => shows(field)).map((field) => {
          const messages = messagesFor(field);
          return (
            <div key={field}>
              <EditorNumberRow
                label={numberLabels[field]}
                value={textOf(field)}
                onChange={(value) => {
                  onNumberParsed(field, value !== undefined);
                  if (value !== undefined) onEdit({ [field]: value === "" ? null : value });
                }}
                invalid={messages.errors.length > 0}
              />
              <FieldMessages {...messages} />
            </div>
          );
        })}
        {shows("currency") && (
          <div>
            <EditorCurrencyRow
              label={t("activity:import.columns.currency")}
              value={textOf("currency")}
              onChange={(currency) => onEdit({ currency, currencySource: "manual" })}
            />
            <FieldMessages {...currencyMessages} />
          </div>
        )}
      </FormRowGroup>

      {((shows("isExternal") && supportsPerformanceBoundary(activityType)) || showsText) && (
        <FormRowGroup>
          {shows("isExternal") && supportsPerformanceBoundary(activityType) && (
            <label className="flex min-h-14 items-center gap-3 px-4">
              <FormRowLabel>{t("activity:import.columns.external")}</FormRowLabel>
              <Switch
                className="ms-auto"
                checked={Boolean(valueOf("isExternal"))}
                onCheckedChange={(checked) => onEdit({ isExternal: checked })}
              />
            </label>
          )}
          {shows("payee") && (
            <div className="px-4 py-3">
              <label className="flex flex-col gap-2">
                <FormRowLabel>{t("activity:import.columns.payee")}</FormRowLabel>
                <Input
                  dir="auto"
                  value={textOf("payee")}
                  onChange={(event) => onEdit({ payee: event.target.value })}
                />
              </label>
              <FieldMessages {...payeeMessages} />
            </div>
          )}
          {shows("description") && (
            <div className="px-4 py-3">
              <label className="flex flex-col gap-2">
                <FormRowLabel>{t("activity:import.columns.description")}</FormRowLabel>
                <Textarea
                  dir="auto"
                  value={textOf("description")}
                  onChange={(event) => onEdit({ description: event.target.value })}
                  rows={2}
                />
              </label>
              <FieldMessages {...descriptionMessages} />
            </div>
          )}
          {shows("comment") && (
            <div className="px-4 py-3">
              <label className="flex flex-col gap-2">
                <FormRowLabel>{t("activity:import.columns.comment")}</FormRowLabel>
                <Textarea
                  value={textOf("comment")}
                  onChange={(event) => onEdit({ comment: event.target.value })}
                  rows={2}
                />
              </label>
              <FieldMessages {...commentMessages} />
            </div>
          )}
        </FormRowGroup>
      )}

      {draft.rawRow.length > 0 && (
        <div className="space-y-1 px-1">
          <p className="text-muted-foreground text-xs">
            {t("activity:import.phone.review.fileLine", { line: getDraftLineNumber(draft) })}
          </p>
          <p dir="auto" className="bg-muted/40 rounded-md p-2 font-mono text-xs break-all">
            {draft.rawRow.join(", ")}
          </p>
        </div>
      )}
    </>
  );
}
