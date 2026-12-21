import {
  Alert,
  AlertDescription,
  FormRowGroup,
  FormRowLabel,
  formRowClassName,
  formRowValueClassName,
  Select,
  SelectTrigger,
  SelectValue,
  SheetScreen,
} from "@wealthfolio/ui";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { Checkbox } from "@wealthfolio/ui/components/ui/checkbox";
import {
  Command,
  CommandGroup,
  CommandItem,
  CommandList,
} from "@wealthfolio/ui/components/ui/command";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { Input } from "@wealthfolio/ui/components/ui/input";
import { Label } from "@wealthfolio/ui/components/ui/label";
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
} from "@wealthfolio/ui/components/ui/sheet";
import { cn } from "@wealthfolio/ui/lib/utils";
import { useMemo, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";

import { ActionPalette, type ActionPaletteItem } from "@/components/action-palette";
import { accountPickerItems } from "@/components/account-picker-items";
import TickerSearchInput from "@/components/ticker-search";
import { ImportFormat } from "@/lib/constants";
import type { CsvRowData } from "@/lib/types";
import { CSVFileViewer } from "../components/csv-file-viewer";
import { TemplatePicker } from "../components/template-picker";
import type { MappingStepModel } from "../hooks/use-mapping-step-model";
import { isDefaultActivityTemplateId } from "../utils/default-activity-template";
import { ACTIVITY_SKIP } from "../utils/draft-utils";
import type { MappingBlockers } from "../utils/mapping-blockers";
import {
  columnSampleValues,
  IMPORT_FIELD_LABEL_KEYS,
  mappableActivityTypes,
  unmappedColumnLabelKey,
} from "../utils/mapping-fields";

// The rows sheet lists this many rows at a time, so a long file opens it promptly
const ROWS_PAGE_SIZE = 50;
// Up to this many values are named in the blocker line; more are counted
const NAMED_VALUES_LIMIT = 2;

type PhoneSheet =
  | { kind: "field"; field: ImportFormat }
  | { kind: "optionalFields" }
  | { kind: "activityTypes" }
  | { kind: "accounts" }
  | { kind: "symbols" }
  | { kind: "rows" }
  | { kind: "unusedColumns" }
  | { kind: "file" }
  | { kind: "saveTemplate"; asNew: boolean };

interface MappingStepPhoneProps {
  model: MappingStepModel;
}

/**
 * The mapping step on a phone: the app's fields as a list, each naming the file's
 * column it reads, with the file's values to match and the rows to leave out behind
 * rows of their own. Pickers open as sheets, and a picker inside one as its screen.
 */
export function MappingStepPhone({ model }: MappingStepPhoneProps) {
  const { t } = useTranslation();
  // The last sheet opened stays set while it closes, so its content stays during the slide out
  const [sheet, setSheet] = useState<PhoneSheet | null>(null);
  const [sheetOpen, setSheetOpen] = useState(false);
  const openSheet = (next: PhoneSheet) => {
    setSheet(next);
    setSheetOpen(true);
  };
  const closeSheet = () => setSheetOpen(false);
  const {
    data,
    headers,
    keptData,
    skippedCount,
    importProfile,
    localMapping,
    blockers,
    unusedHeaders,
  } = model;

  const requiredFields = importProfile.requiredMappingFields;
  const optionalFields = importProfile.visibleMappingFields.filter(
    (field) => !requiredFields.includes(field),
  );
  const mappedOptionalCount = optionalFields.filter(
    (field) => readColumn(localMapping.fieldMappings[field], headers) !== undefined,
  ).length;

  const blockerText = useBlockerText(blockers);
  const caption = [
    t("activity:import.mapping.totalRows", { count: data.length }),
    skippedCount > 0 && t("activity:import.mapping.skippedCount", { count: skippedCount }),
    unusedHeaders.length > 0 &&
      t("activity:import.phone.mapping.columnsNotImported", { count: unusedHeaders.length }),
  ]
    .filter(Boolean)
    .join(" · ");

  const valueRows = useValueRows(model, openSheet);

  return (
    <div className="space-y-6">
      <div className="space-y-3">
        {blockerText && (
          <Alert variant="destructive">
            <Icons.AlertCircle aria-hidden="true" />
            <AlertDescription>{blockerText}</AlertDescription>
          </Alert>
        )}
        <p className="text-muted-foreground px-1 text-sm">{caption}</p>
      </div>

      <TemplateRow model={model} onOpenSheet={openSheet} />

      <Section title={t("activity:import.phone.mapping.requiredFields")}>
        <FormRowGroup>
          {requiredFields.map((field) => (
            <FieldRow
              key={field}
              model={model}
              field={field}
              required
              onOpen={() => openSheet({ kind: "field", field })}
            />
          ))}
        </FormRowGroup>
      </Section>

      {valueRows.length > 0 && (
        <Section title={t("activity:import.phone.mapping.valuesInFile")}>
          <FormRowGroup>{valueRows}</FormRowGroup>
        </Section>
      )}

      <Section title={t("activity:import.phone.mapping.more")}>
        <FormRowGroup>
          {optionalFields.length > 0 && (
            <NavigationRow
              label={t("activity:import.phone.mapping.optionalFields")}
              value={t("activity:import.mapping.mappedCount", {
                mapped: mappedOptionalCount,
                total: optionalFields.length,
              })}
              onClick={() => openSheet({ kind: "optionalFields" })}
            />
          )}
          <NavigationRow
            label={t("activity:import.phone.mapping.rows")}
            value={t("activity:import.phone.mapping.rowsIncluded", {
              included: keptData.length,
              count: data.length,
            })}
            attention={keptData.length === 0}
            onClick={() => openSheet({ kind: "rows" })}
          />
          {unusedHeaders.length > 0 && (
            <NavigationRow
              label={t("activity:import.phone.mapping.columnsNotImported", {
                count: unusedHeaders.length,
              })}
              onClick={() => openSheet({ kind: "unusedColumns" })}
            />
          )}
        </FormRowGroup>
      </Section>

      <PhoneSheet
        open={sheetOpen && sheet?.kind === "field"}
        onOpenChange={(open) => !open && closeSheet()}
        title={sheet?.kind === "field" ? t(IMPORT_FIELD_LABEL_KEYS[sheet.field]) : ""}
        description={t("activity:import.phone.mapping.columnPickerDescription")}
      >
        {sheet?.kind === "field" && (
          <ColumnOptions model={model} field={sheet.field} onChosen={closeSheet} />
        )}
      </PhoneSheet>

      <PhoneSheet
        open={sheetOpen && sheet?.kind === "optionalFields"}
        onOpenChange={(open) => !open && closeSheet()}
        title={t("activity:import.phone.mapping.optionalFields")}
      >
        <OptionalFieldsList model={model} fields={optionalFields} />
      </PhoneSheet>

      <PhoneSheet
        open={sheetOpen && sheet?.kind === "activityTypes"}
        onOpenChange={(open) => !open && closeSheet()}
        title={t("activity:import.phone.mapping.activityTypes")}
        description={t("activity:import.phone.mapping.activityTypesDescription")}
      >
        <ActivityTypeValues model={model} />
      </PhoneSheet>

      <PhoneSheet
        open={sheetOpen && sheet?.kind === "accounts"}
        onOpenChange={(open) => !open && closeSheet()}
        title={t("activity:import.mapping.accounts")}
        description={t("activity:import.phone.mapping.accountsDescription")}
      >
        <AccountValues model={model} />
      </PhoneSheet>

      <PhoneSheet
        open={sheetOpen && sheet?.kind === "symbols"}
        onOpenChange={(open) => !open && closeSheet()}
        title={t("activity:import.mapping.symbols")}
        description={t("activity:import.phone.mapping.symbolsDescription")}
      >
        <SymbolValues model={model} />
      </PhoneSheet>

      <PhoneSheet
        open={sheetOpen && sheet?.kind === "rows"}
        onOpenChange={(open) => !open && closeSheet()}
        title={t("activity:import.phone.mapping.rows")}
        description={t("activity:import.phone.mapping.rowsDescription")}
      >
        <RowsList model={model} />
      </PhoneSheet>

      <PhoneSheet
        open={sheetOpen && sheet?.kind === "unusedColumns"}
        onOpenChange={(open) => !open && closeSheet()}
        title={t("activity:import.phone.mapping.columnsNotImported", {
          count: unusedHeaders.length,
        })}
        description={t("activity:import.phone.mapping.columnsNotImportedDescription")}
      >
        <FormRowGroup>
          {unusedHeaders.map((header) => (
            <div key={header} className={formRowClassName}>
              <ColumnSummary name={header} samples={columnSampleValues(data, header)} />
            </div>
          ))}
        </FormRowGroup>
      </PhoneSheet>

      <PhoneSheet
        open={sheetOpen && sheet?.kind === "file"}
        onOpenChange={(open) => !open && closeSheet()}
        title={t("activity:import.mapping.filePreview")}
      >
        <CSVFileViewer data={model.csvData} className="w-full" />
      </PhoneSheet>

      <SaveTemplateSheet
        model={model}
        open={sheetOpen && sheet?.kind === "saveTemplate"}
        asNew={sheet?.kind === "saveTemplate" && sheet.asNew}
        onClose={closeSheet}
      />
    </div>
  );
}

/** Whether a field without a column takes a value from elsewhere, such as the account's. */
function hasFallback(field: ImportFormat) {
  return field === ImportFormat.CURRENCY || field === ImportFormat.ACCOUNT;
}

/** The column a field reads: the first it lists that the file has, fallback columns included. */
function readColumn(value: string | string[] | undefined, headers: string[]) {
  if (!value) return undefined;
  return (Array.isArray(value) ? value : [value]).find((header) => headers.includes(header));
}

/** "Map Quantity and choose a type for “Reinvest”": what is left to do, or null. */
function useBlockerText(blockers: MappingBlockers) {
  const { t, i18n } = useTranslation();
  const list = (items: string[]) =>
    new Intl.ListFormat(i18n.language, { type: "conjunction" }).format(items);
  // A few values are named, more are counted
  const values = (items: string[], namedKey: string, countKey: string) =>
    items.length <= NAMED_VALUES_LIMIT
      ? t(namedKey, {
          values: list(items.map((value) => t("activity:import.phone.mapping.quoted", { value }))),
        })
      : t(countKey, { count: items.length });

  const items: string[] = [];
  if (blockers.missingRequiredFields.length > 0) {
    items.push(
      t("activity:import.phone.mapping.blockers.mapFields", {
        fields: list(
          blockers.missingRequiredFields.map((field) => t(IMPORT_FIELD_LABEL_KEYS[field])),
        ),
      }),
    );
  }
  if (blockers.unmappedActivityTypes.length > 0) {
    items.push(
      values(
        blockers.unmappedActivityTypes,
        "activity:import.phone.mapping.blockers.chooseType",
        "activity:import.phone.mapping.blockers.chooseTypeCount",
      ),
    );
  }
  if (blockers.unresolvedSymbols.length > 0) {
    items.push(
      values(
        blockers.unresolvedSymbols,
        "activity:import.phone.mapping.blockers.chooseSymbol",
        "activity:import.phone.mapping.blockers.chooseSymbolCount",
      ),
    );
  }
  if (blockers.accountMissing) {
    items.push(t("activity:import.phone.mapping.blockers.accountMissing"));
  }
  if (blockers.accountColumnNotInFile) {
    items.push(t("activity:import.phone.mapping.blockers.accountColumnNotInFile"));
  }
  if (blockers.unmappedAccounts.length > 0) {
    items.push(
      values(
        blockers.unmappedAccounts,
        "activity:import.phone.mapping.blockers.chooseAccount",
        "activity:import.phone.mapping.blockers.chooseAccountCount",
      ),
    );
  }
  if (blockers.blankAccountRows > 0) {
    items.push(
      t("activity:import.phone.mapping.blockers.blankAccountRows", {
        count: blockers.blankAccountRows,
      }),
    );
  }
  if (blockers.noRowsIncluded) {
    items.push(t("activity:import.phone.mapping.blockers.includeRow"));
  }
  return items.length > 0
    ? t("activity:import.phone.mapping.blocker", { items: list(items) })
    : null;
}

/** The "Values in your file" rows: activity types, accounts and symbols, as the file has them. */
function useValueRows(model: MappingStepModel, onOpenSheet: (sheet: PhoneSheet) => void) {
  const { t } = useTranslation();
  const {
    localMapping,
    importProfile,
    distinctActivityTypes,
    distinctAccountRows,
    distinctSymbols,
    distinctSymbolRows,
    symbolsToMapCount,
    blockers,
  } = model;
  const counts = (matched: number, toChoose: number, skipped = 0) =>
    [
      matched > 0 && t("activity:import.phone.mapping.matchedCount", { count: matched }),
      toChoose > 0 && t("activity:import.phone.mapping.toChooseCount", { count: toChoose }),
      skipped > 0 && t("activity:import.mapping.skippedCount", { count: skipped }),
    ]
      .filter(Boolean)
      .join(" · ");

  const rows: ReactNode[] = [];
  if (localMapping.fieldMappings[ImportFormat.ACTIVITY_TYPE] && distinctActivityTypes.length > 0) {
    const skipped = distinctActivityTypes.filter(({ appType }) => appType === ACTIVITY_SKIP).length;
    const toChoose = distinctActivityTypes.filter(({ appType }) => !appType).length;
    rows.push(
      <NavigationRow
        key="activityTypes"
        label={t("activity:import.phone.mapping.activityTypes")}
        description={counts(distinctActivityTypes.length - toChoose - skipped, toChoose, skipped)}
        attention={toChoose > 0}
        onClick={() => onOpenSheet({ kind: "activityTypes" })}
      />,
    );
  }
  if (localMapping.fieldMappings[ImportFormat.ACCOUNT]) {
    const toChoose = distinctAccountRows.filter(
      ({ isValid, mappedAccount }) => !isValid && !mappedAccount,
    ).length;
    const description = [
      counts(distinctAccountRows.length - toChoose, toChoose),
      blockers.blankAccountRows > 0 &&
        t("activity:import.mapping.missingAccountRows", { count: blockers.blankAccountRows }),
    ]
      .filter(Boolean)
      .join(" · ");
    rows.push(
      <NavigationRow
        key="accounts"
        label={t("activity:import.mapping.accounts")}
        description={description}
        attention={toChoose > 0 || blockers.blankAccountRows > 0}
        onClick={() => onOpenSheet({ kind: "accounts" })}
      />,
    );
  }
  if (importProfile.assetResolutionEnabled && distinctSymbolRows.length > 0) {
    rows.push(
      <NavigationRow
        key="symbols"
        label={t("activity:import.mapping.symbols")}
        description={counts(distinctSymbols.length - symbolsToMapCount, symbolsToMapCount)}
        attention={symbolsToMapCount > 0}
        onClick={() => onOpenSheet({ kind: "symbols" })}
      />,
    );
  }
  return rows;
}

function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="space-y-2">
      <h3 className="text-muted-foreground px-1 text-xs font-medium tracking-widest uppercase">
        {title}
      </h3>
      {children}
    </section>
  );
}

interface NavigationRowProps {
  label: string;
  value?: string;
  description?: string;
  attention?: boolean;
  onClick: () => void;
}

/** A row that opens a sheet: label, an optional value or line under it, and a chevron. */
function NavigationRow({ label, value, description, attention, onClick }: NavigationRowProps) {
  return (
    <button type="button" className={formRowClassName} aria-haspopup="dialog" onClick={onClick}>
      <span className="min-w-0 flex-1">
        <span className="block truncate">{label}</span>
        {description && (
          <span className="text-muted-foreground block truncate text-sm">{description}</span>
        )}
      </span>
      {value && <span className={formRowValueClassName}>{value}</span>}
      {attention && (
        <Icons.AlertCircle className="text-warning size-4 shrink-0" aria-hidden="true" />
      )}
      <Icons.ChevronRight
        className="size-4 shrink-0 opacity-50 rtl:rotate-180"
        aria-hidden="true"
      />
    </button>
  );
}

function PhoneSheet({
  open,
  onOpenChange,
  title,
  description,
  children,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: string;
  description?: string;
  children: ReactNode;
}) {
  return (
    <Sheet open={open} onOpenChange={onOpenChange}>
      <SheetContent
        side="bottom"
        className="mx-1 flex flex-col gap-0 overflow-hidden rounded-t-4xl p-0 [--overlay-max-height:85dvh]"
      >
        <SheetHeader className="shrink-0 border-b px-6 py-4 pe-16 text-start">
          <SheetTitle>{title}</SheetTitle>
          {description && <SheetDescription>{description}</SheetDescription>}
        </SheetHeader>
        <div className="min-h-0 flex-1 overflow-y-auto p-4">{children}</div>
      </SheetContent>
    </Sheet>
  );
}

/** A column's name and the first values it holds, each kept in its own direction. */
function ColumnSummary({
  name,
  samples,
  note,
}: {
  name: string;
  samples: string[];
  note?: string;
}) {
  const { t } = useTranslation();
  return (
    <span className="min-w-0 flex-1">
      <bdi className="block truncate">{name || "-"}</bdi>
      <span className="text-muted-foreground block truncate text-sm">
        {samples.length > 0
          ? samples.map((sample, index) => (
              <span key={index}>
                {index > 0 && " · "}
                <bdi>{sample}</bdi>
              </span>
            ))
          : t("activity:import.phone.mapping.emptyColumn")}
      </span>
      {note && <span className="text-muted-foreground block truncate text-xs">{note}</span>}
    </span>
  );
}

interface FieldRowProps {
  model: MappingStepModel;
  field: ImportFormat;
  required: boolean;
  onOpen: () => void;
}

/** An app field: its label, the column it reads with sample values, or what it lacks. */
function FieldRow({ model, field, required, onOpen }: FieldRowProps) {
  const { t } = useTranslation();
  const { headers, data, getMappedValue, localMapping } = model;
  const column = readColumn(localMapping.fieldMappings[field], headers);
  const mapped = column !== undefined;
  const samples = useMemo(() => {
    if (!mapped) return [];
    const values: string[] = [];
    for (const row of data) {
      const value = getMappedValue(row, field).trim();
      if (value && !values.includes(value)) values.push(value);
      if (values.length >= 3) break;
    }
    return values;
  }, [data, field, getMappedValue, mapped]);

  return (
    <button type="button" className={formRowClassName} aria-haspopup="dialog" onClick={onOpen}>
      <span className="min-w-0 flex-1">
        <span className="block truncate">{t(IMPORT_FIELD_LABEL_KEYS[field])}</span>
        {mapped ? (
          <>
            <span className="text-muted-foreground flex min-w-0 items-center gap-1 text-sm">
              <Icons.ArrowLeft className="size-3.5 shrink-0 rtl:rotate-180" aria-hidden="true" />
              <bdi className="truncate">{column}</bdi>
            </span>
            {samples.length > 0 && (
              <span className="text-muted-foreground block truncate text-xs">
                {samples.map((sample, index) => (
                  <span key={index}>
                    {index > 0 && " · "}
                    <bdi>{sample}</bdi>
                  </span>
                ))}
              </span>
            )}
          </>
        ) : (
          <span
            className={cn(
              "block truncate text-sm",
              required ? "text-warning" : "text-muted-foreground",
            )}
          >
            {required
              ? t("activity:import.phone.mapping.notMatched")
              : hasFallback(field)
                ? t(unmappedColumnLabelKey(field))
                : t("activity:import.phone.mapping.notInFile")}
          </span>
        )}
      </span>
      {required && !mapped && (
        <Icons.AlertCircle className="text-warning size-4 shrink-0" aria-hidden="true" />
      )}
      <Icons.ChevronRight
        className="size-4 shrink-0 opacity-50 rtl:rotate-180"
        aria-hidden="true"
      />
    </button>
  );
}

interface ColumnOptionsProps {
  model: MappingStepModel;
  field: ImportFormat;
  onChosen: () => void;
  /** Inside a sheet's screen, which sizes the rows itself */
  inScreen?: boolean;
}

/** The file's columns for one field, each with sample values and the fields that use it. */
function ColumnOptions({ model, field, onChosen, inScreen = false }: ColumnOptionsProps) {
  const { t, i18n } = useTranslation();
  const { headers, data, localMapping, headerFields, importProfile, handleColumnMapping } = model;
  const required = importProfile.requiredMappingFields.includes(field);
  const current = readColumn(localMapping.fieldMappings[field], headers);
  const currentMapped = current !== undefined;
  const itemClassName = cn("flex items-center gap-3", !inScreen && "min-h-12 text-base");
  const check = (
    <Icons.Check
      data-slot="command-item-check"
      className="text-muted-foreground size-4 shrink-0"
      aria-hidden="true"
    />
  );
  const choose = (header: string) => {
    handleColumnMapping(field, header);
    onChosen();
  };

  return (
    <Command className="h-auto min-h-0 flex-1 rounded-none bg-transparent">
      <CommandList className="max-h-none min-h-0 flex-1">
        <CommandGroup>
          {/* As on desktop, only an optional field can go without a column */}
          {!required && (
            <CommandItem value="__none__" onSelect={() => choose("")} className={itemClassName}>
              <span className="min-w-0 flex-1">
                <span className="block truncate">
                  {t("activity:import.phone.mapping.notInFile")}
                </span>
                {/* Currency and account fall back to the account's; say so */}
                {hasFallback(field) && (
                  <span className="text-muted-foreground block truncate text-sm">
                    {t(unmappedColumnLabelKey(field))}
                  </span>
                )}
              </span>
              {!currentMapped && check}
            </CommandItem>
          )}
          {headers.map((header, index) => {
            // One column can feed two fields, so a used column stays listed
            const otherFields = headerFields.get(header)?.filter((other) => other !== field) ?? [];
            return (
              <CommandItem
                key={`${index}-${header}`}
                value={`column-${index}`}
                onSelect={() => choose(header)}
                className={itemClassName}
              >
                <ColumnSummary
                  name={header}
                  samples={columnSampleValues(data, header)}
                  note={
                    otherFields.length > 0
                      ? t("activity:import.phone.mapping.usedBy", {
                          fields: new Intl.ListFormat(i18n.language).format(
                            otherFields.map((other) => t(IMPORT_FIELD_LABEL_KEYS[other])),
                          ),
                        })
                      : undefined
                  }
                />
                {currentMapped && header === current && check}
              </CommandItem>
            );
          })}
        </CommandGroup>
      </CommandList>
    </Command>
  );
}

/** The optional fields, each opening its column picker as a screen of this sheet. */
function OptionalFieldsList({
  model,
  fields,
}: {
  model: MappingStepModel;
  fields: readonly ImportFormat[];
}) {
  const { t } = useTranslation();
  const [openField, setOpenField] = useState<ImportFormat | null>(null);
  return (
    <>
      <FormRowGroup>
        {fields.map((field) => (
          <FieldRow
            key={field}
            model={model}
            field={field}
            required={false}
            onOpen={() => setOpenField(field)}
          />
        ))}
      </FormRowGroup>
      <SheetScreen
        open={openField !== null}
        onOpenChange={(open) => !open && setOpenField(null)}
        title={openField ? t(IMPORT_FIELD_LABEL_KEYS[openField]) : ""}
      >
        {openField && (
          <ColumnOptions
            model={model}
            field={openField}
            onChosen={() => setOpenField(null)}
            inScreen
          />
        )}
      </SheetScreen>
    </>
  );
}

/** A row count beside a file's value, as "12 rows". */
function ValueLabel({ value, count }: { value: string; count: number }) {
  const { t } = useTranslation();
  return (
    <FormRowLabel className="min-w-0 shrink">
      <bdi className="block truncate">{value}</bdi>
      <span className="text-muted-foreground block truncate text-sm">
        {t("activity:import.upload.rows", { count })}
      </span>
    </FormRowLabel>
  );
}

/**
 * Values needing a choice come first, the rest in the file's order. The order is
 * set when the list opens, so a value stays put once it's chosen and the next tap
 * lands on the row it aims at.
 */
function useNeedsChoiceFirst<T>(
  items: T[],
  keyOf: (item: T) => string,
  needsChoice: (item: T) => boolean,
) {
  const [order] = useState(
    () =>
      new Map(
        [...items.filter(needsChoice), ...items.filter((item) => !needsChoice(item))].map(
          (item, index) => [keyOf(item), index],
        ),
      ),
  );
  const rank = (item: T) => order.get(keyOf(item)) ?? order.size;
  return [...items].sort((a, b) => rank(a) - rank(b));
}

function ActivityTypeValues({ model }: { model: MappingStepModel }) {
  const { t } = useTranslation();
  const { distinctActivityTypes, importProfile, getActivityTypeLabel, handleActivityTypeMapping } =
    model;
  const items = useMemo(
    () => [
      ...mappableActivityTypes(importProfile.allowedActivityTypes).map((type) => ({
        value: type,
        label: getActivityTypeLabel(type),
      })),
      { value: ACTIVITY_SKIP, label: t("activity:import.phone.mapping.skipValue") },
    ],
    [getActivityTypeLabel, importProfile.allowedActivityTypes, t],
  );

  const values = useNeedsChoiceFirst(
    distinctActivityTypes,
    ({ csvType }) => csvType,
    ({ appType }) => !appType,
  );

  return (
    <FormRowGroup>
      {values.map(({ csvType, count, appType }) => (
        <Select
          key={csvType}
          items={items}
          value={appType}
          onValueChange={(next) => {
            if (typeof next === "string") handleActivityTypeMapping(csvType, next);
          }}
        >
          <SelectTrigger className={formRowClassName} aria-label={csvType}>
            <ValueLabel value={csvType} count={count} />
            <SelectValue
              className={cn(formRowValueClassName, !appType && "text-warning")}
              placeholder={t("activity:import.phone.mapping.choose")}
            />
          </SelectTrigger>
        </Select>
      ))}
    </FormRowGroup>
  );
}

function AccountValues({ model }: { model: MappingStepModel }) {
  const { t } = useTranslation();
  const { accounts, accountRows, distinctAccountRows, getMappedValue, localMapping, state } = model;
  const handleAccountIdMapping = model.handleAccountIdMapping;
  // Inactive accounts are left out, unless a value is already mapped to one
  const mappedIds = new Set(Object.values(localMapping.accountMappings ?? {}));
  const pickable = accounts.filter(
    (account) => (account.isActive && !account.isArchived) || mappedIds.has(account.id),
  );
  const items = accountPickerItems(pickable, t("dashboard:uncategorized"));
  const accountIds = new Set(accounts.map((account) => account.id));
  const blankRows = accountRows.filter(
    (row: CsvRowData) => !getMappedValue(row, ImportFormat.ACCOUNT)?.trim(),
  ).length;
  const values = useNeedsChoiceFirst(
    distinctAccountRows,
    ({ accountId }) => accountId,
    ({ isValid, mappedAccount }) => !isValid && !mappedAccount,
  );

  return (
    <FormRowGroup>
      {values.map(({ accountId: value, count, mappedAccount }) => {
        // A value that is an account's id is that account until it's mapped elsewhere
        const selected = mappedAccount ?? (accountIds.has(value) ? value : null);
        return (
          <Select
            key={value}
            items={items}
            value={selected}
            onValueChange={(next) => {
              if (typeof next === "string") handleAccountIdMapping(value, next);
            }}
          >
            <SelectTrigger className={formRowClassName} aria-label={value}>
              <ValueLabel value={value} count={count} />
              <SelectValue
                className={cn(formRowValueClassName, !selected && "text-warning")}
                placeholder={t("activity:import.phone.mapping.choose")}
              />
            </SelectTrigger>
          </Select>
        );
      })}
      {blankRows > 0 && (
        <Select
          items={items}
          value={localMapping.accountMappings?.[""] ?? (state.accountId || null)}
          onValueChange={(next) => {
            if (typeof next === "string") handleAccountIdMapping("", next);
          }}
        >
          <SelectTrigger
            className={formRowClassName}
            aria-label={t("activity:import.phone.mapping.rowsWithoutAccount")}
          >
            <ValueLabel
              value={t("activity:import.phone.mapping.rowsWithoutAccount")}
              count={blankRows}
            />
            <SelectValue
              className={cn(
                formRowValueClassName,
                !localMapping.accountMappings?.[""] && !state.accountId && "text-warning",
              )}
              placeholder={t("activity:import.phone.mapping.choose")}
            />
          </SelectTrigger>
        </Select>
      )}
    </FormRowGroup>
  );
}

function SymbolValues({ model }: { model: MappingStepModel }) {
  const { t } = useTranslation();
  const { distinctSymbolRows, handleSymbolMapping } = model;
  const values = useNeedsChoiceFirst(
    distinctSymbolRows,
    ({ symbol }) => symbol,
    ({ isValid, mappedSymbol }) => !isValid && !mappedSymbol,
  );
  return (
    <FormRowGroup>
      {values.map(({ symbol, count, isValid, mappedSymbol }) => (
        <div key={symbol} className="space-y-2 px-4 py-3">
          <div className="flex items-baseline justify-between gap-3">
            <bdi className={cn("min-w-0 truncate", !isValid && !mappedSymbol && "text-warning")}>
              {symbol}
            </bdi>
            <span className="text-muted-foreground shrink-0 text-sm">
              {t("activity:import.upload.rows", { count })}
            </span>
          </div>
          <TickerSearchInput
            // Remounted so a mapping made elsewhere shows here
            key={mappedSymbol ?? ""}
            value={mappedSymbol}
            placeholder={isValid ? symbol : t("activity:import.mapping.mapSymbol")}
            aria-label={symbol}
            onSelectResult={(newSymbol, searchResult) =>
              handleSymbolMapping(symbol, newSymbol, searchResult)
            }
          />
        </div>
      ))}
    </FormRowGroup>
  );
}

/** Every row of the file, ticked when imported, a page of them at a time. */
function RowsList({ model }: { model: MappingStepModel }) {
  const { t } = useTranslation();
  const { data, keptData, getMappedValue, isRowIncluded, setRowIncluded, updateSkippedRows } =
    model;
  const [shown, setShown] = useState(ROWS_PAGE_SIZE);
  const allState =
    keptData.length === data.length ? "all" : keptData.length === 0 ? "none" : "some";

  return (
    <div className="space-y-3">
      <FormRowGroup>
        <label className={formRowClassName}>
          <Checkbox
            checked={allState === "all"}
            indeterminate={allState === "some"}
            onCheckedChange={(checked) =>
              updateSkippedRows(
                data.map((_, rowIndex) => rowIndex),
                !checked,
              )
            }
          />
          <span className="min-w-0 flex-1 truncate">
            {t("activity:import.mapping.includeAllRows")}
          </span>
        </label>
      </FormRowGroup>
      <FormRowGroup>
        {data.slice(0, shown).map((row, rowIndex) => {
          const line = rowIndex + 1;
          const summary = [
            ImportFormat.DATE,
            ImportFormat.ACTIVITY_TYPE,
            ImportFormat.SYMBOL,
            ImportFormat.AMOUNT,
          ]
            .map((field) => getMappedValue(row, field).trim())
            .filter(Boolean);
          const included = isRowIncluded(row);
          return (
            <label key={line} className={formRowClassName}>
              <Checkbox
                checked={included}
                onCheckedChange={(checked) => setRowIncluded(row, checked)}
                aria-label={t("activity:import.mapping.includeRow", { line })}
              />
              <span className={cn("min-w-0 flex-1", !included && "opacity-50")}>
                <span className="block truncate">
                  {t("activity:import.phone.mapping.rowNumber", { line })}
                </span>
                <span className="text-muted-foreground block truncate text-sm">
                  {summary.map((value, index) => (
                    <span key={index}>
                      {index > 0 && " · "}
                      <bdi>{value}</bdi>
                    </span>
                  ))}
                </span>
              </span>
            </label>
          );
        })}
      </FormRowGroup>
      {shown < data.length && (
        <Button
          variant="outline"
          className="w-full"
          onClick={() => setShown((count) => count + ROWS_PAGE_SIZE)}
        >
          {t("activity:import.phone.mapping.showMoreRows")}
        </Button>
      )}
    </div>
  );
}

/** The template picker, with the template's actions behind a menu beside it. */
function TemplateRow({
  model,
  onOpenSheet,
}: {
  model: MappingStepModel;
  onOpenSheet: (sheet: PhoneSheet) => void;
}) {
  const { t } = useTranslation();
  const [menuOpen, setMenuOpen] = useState(false);
  const {
    state,
    templates,
    effectiveSelectedTemplateId,
    applyTemplate,
    templateError,
    isDeletingTemplate,
    handleDeleteTemplate,
  } = model;
  const isUserTemplate =
    Boolean(state.selectedTemplateId) && state.selectedTemplateScope === "USER";
  const updates =
    isUserTemplate &&
    state.selectedTemplateId !== null &&
    !isDefaultActivityTemplateId(state.selectedTemplateId);

  const actions: ActionPaletteItem[] = [
    {
      icon: Icons.Save,
      label: updates ? t("activity:import.template.update") : t("activity:import.template.save"),
      onClick: () => onOpenSheet({ kind: "saveTemplate", asNew: false }),
    },
    ...(isUserTemplate
      ? [
          {
            icon: Icons.Copy,
            label: t("activity:import.template.saveAsNew"),
            onClick: () => onOpenSheet({ kind: "saveTemplate", asNew: true }),
          },
          {
            icon: Icons.Trash,
            label: t("activity:import.template.delete"),
            onClick: handleDeleteTemplate,
            variant: "destructive" as const,
            disabled: isDeletingTemplate,
          },
        ]
      : []),
    {
      icon: Icons.FileText,
      label: t("activity:import.mapping.filePreview"),
      onClick: () => onOpenSheet({ kind: "file" }),
    },
  ];

  return (
    <div className="space-y-2">
      <Label className="px-1">{t("activity:import.template.label")}</Label>
      <div className="flex items-center gap-2">
        <div className="min-w-0 flex-1">
          <TemplatePicker
            templates={templates}
            selectedTemplateId={effectiveSelectedTemplateId}
            onSelect={(id) => void applyTemplate(id)}
          />
        </div>
        <ActionPalette
          open={menuOpen}
          onOpenChange={setMenuOpen}
          groups={[{ items: actions }]}
          trigger={
            <Button
              variant="outline"
              size="icon"
              className="size-11 shrink-0"
              aria-label={t("activity:import.phone.mapping.templateActions")}
            >
              <Icons.MoreHorizontal className="size-5" aria-hidden="true" />
            </Button>
          }
        />
      </div>
      {templateError && (
        <Alert variant="destructive">
          <Icons.AlertCircle aria-hidden="true" />
          <AlertDescription>{templateError}</AlertDescription>
        </Alert>
      )}
    </div>
  );
}

/** Names the template and saves it: a new one, an update, or a copy. */
function SaveTemplateSheet({
  model,
  open,
  asNew,
  onClose,
}: {
  model: MappingStepModel;
  open: boolean;
  asNew: boolean;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const {
    state,
    templateName,
    changeTemplateName,
    templateError,
    isSavingTemplate,
    handleSaveTemplate,
    handleSaveAsNewTemplate,
  } = model;
  const updates =
    !asNew &&
    state.selectedTemplateId !== null &&
    !isDefaultActivityTemplateId(state.selectedTemplateId) &&
    state.selectedTemplateScope === "USER";
  const title = asNew
    ? t("activity:import.template.saveAsNew")
    : updates
      ? t("activity:import.template.update")
      : t("activity:import.template.save");

  return (
    <PhoneSheet open={open} onOpenChange={(next) => !next && onClose()} title={title}>
      <form
        className="space-y-4"
        onSubmit={(event) => {
          event.preventDefault();
          if (asNew) handleSaveAsNewTemplate({ onSuccess: onClose });
          else handleSaveTemplate({ onSuccess: onClose });
        }}
      >
        <div className="space-y-1.5">
          <Label htmlFor="import-template-name-phone">{t("activity:import.template.name")}</Label>
          <Input
            id="import-template-name-phone"
            value={templateName}
            onChange={(event) => changeTemplateName(event.target.value)}
            placeholder={t("activity:import.template.namePlaceholder")}
          />
        </div>
        {templateError && (
          <Alert variant="destructive">
            <Icons.AlertCircle aria-hidden="true" />
            <AlertDescription>{templateError}</AlertDescription>
          </Alert>
        )}
        <Button
          type="submit"
          className="w-full"
          disabled={isSavingTemplate || templateName.trim() === ""}
        >
          {isSavingTemplate ? t("activity:import.template.saving") : title}
        </Button>
      </form>
    </PhoneSheet>
  );
}
