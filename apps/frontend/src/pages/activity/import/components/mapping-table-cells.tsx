import { AccountSelector } from "@/components/account-selector";
import TickerSearchInput from "@/components/ticker-search";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { IMPORT_REQUIRED_FIELDS } from "@/lib/constants";
import {
  Account,
  ActivityType,
  CsvRowData,
  ImportFormat,
  ImportMappingData,
  type SymbolSearchResult,
} from "@/lib/types";
import { cn } from "@/lib/utils";
import { shouldResolveImportAsset } from "@/lib/activity-utils";
import {
  Badge,
  SearchableSelect,
  Select,
  SelectContent,
  SelectItem,
  SelectSeparator,
  SelectTrigger,
  SelectValue,
} from "@wealthfolio/ui";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { findMappedActivityType } from "../utils/activity-type-mapping";
import { ACTIVITY_SKIP } from "../utils/draft-utils";
import {
  allowedMappedActivityType,
  mappableActivityTypes,
  unmappedColumnLabelKey,
} from "../utils/mapping-fields";

const SKIP_FIELD_VALUE = "__skip__";

// Shared style for all mapping popover triggers — matches standard input look at sm size
// py-1 fits the padding to h-8: with the select's and account picker's py-2, their 16px content
// would overflow the trigger by 1px.
const MAPPING_TRIGGER_CLASS = "h-8 py-1 rounded-md text-xs font-normal";

// Dashed style for unmapped/empty mapping triggers — orange dashed border to signal action needed
const MAPPING_TRIGGER_UNMAPPED_CLASS =
  "h-8 py-1 rounded-md text-xs font-normal !border-dashed !border-warning !text-warning !bg-transparent !shadow-none hover:!bg-warning-subtle";

export function MappingHeaderCell({
  field,
  mapping,
  headers,
  requiredFields = IMPORT_REQUIRED_FIELDS,
  headerFields,
  handleColumnMapping,
}: {
  field: ImportFormat;
  mapping: ImportMappingData;
  headers: string[];
  requiredFields?: readonly ImportFormat[];
  // The fields that read each header, so the picker can name a header's other fields
  headerFields?: ReadonlyMap<string, readonly ImportFormat[]>;
  handleColumnMapping: (field: ImportFormat, value: string) => void;
}) {
  const { t, i18n } = useTranslation();
  const [editingHeader, setEditingHeader] = useState<ImportFormat | null>(null);
  const mappedHeader = mapping.fieldMappings[field];
  const displayHeader = Array.isArray(mappedHeader) ? mappedHeader[0] : mappedHeader;
  const isMapped = displayHeader ? headers.includes(displayHeader) : false;
  const isEditing = editingHeader === field || !isMapped;
  const isRequired = requiredFields.includes(field);
  const skipLabel = t(unmappedColumnLabelKey(field));

  return (
    <div>
      <div className="flex items-center gap-2 pt-2 pb-0">
        <span className="font-bold">
          {field}
          {isRequired && !isMapped && <span className="text-warning ms-1">*</span>}
        </span>
      </div>
      {isEditing ? (
        <Select
          onValueChange={(val) => {
            if (val === null) return;
            handleColumnMapping(field, val === SKIP_FIELD_VALUE ? "" : val);
            setEditingHeader(null);
          }}
          // A required field has no skip item: unmapped, its value is null so the
          // trigger shows the "Select column" placeholder instead of an empty label.
          value={displayHeader || (isRequired ? null : SKIP_FIELD_VALUE)}
          items={isRequired ? undefined : { [SKIP_FIELD_VALUE]: skipLabel }}
          onOpenChange={(open) => !open && setEditingHeader(null)}
        >
          <SelectTrigger
            aria-label={field}
            className={cn(MAPPING_TRIGGER_CLASS, "text-muted-foreground !h-8 w-full")}
          >
            <SelectValue
              placeholder={
                isRequired
                  ? t("activity:import.mapping.selectColumn")
                  : t("activity:import.mapping.optionalColumn")
              }
            />
          </SelectTrigger>
          <SelectContent className="max-h-[min(18.75rem,var(--available-height))] overflow-y-auto">
            {!isRequired && (
              <>
                <SelectItem value={SKIP_FIELD_VALUE}>{skipLabel}</SelectItem>
                <SelectSeparator />
              </>
            )}
            {headers.map((header) => {
              // One column can feed two fields, so a used header stays selectable
              const otherFields = headerFields?.get(header)?.filter((f) => f !== field) ?? [];
              return (
                <SelectItem key={header || "-"} value={header || "-"} label={header || "-"}>
                  {otherFields.length > 0 ? (
                    // The name keeps its own direction beside the note, and a space, not a
                    // margin, lets the option's accessible name read the note apart
                    <>
                      <bdi>{header || "-"}</bdi>{" "}
                      <span className="text-muted-foreground text-xs">
                        {t("activity:import.mapping.usedBy", {
                          fields: new Intl.ListFormat(i18n.language).format(otherFields),
                        })}
                      </span>
                    </>
                  ) : (
                    header || "-"
                  )}
                </SelectItem>
              );
            })}
          </SelectContent>
        </Select>
      ) : (
        <Button
          type="button"
          variant="ghost"
          className="text-muted-foreground h-8 rounded-md py-0 ps-0 font-normal"
          onClick={() => setEditingHeader(field)}
        >
          {displayHeader ||
            (isRequired
              ? t("activity:import.mapping.selectColumn")
              : t("activity:import.mapping.ignore"))}
        </Button>
      )}
    </div>
  );
}

interface ActivityTypeDisplayCellProps {
  csvType: string;
  appType: string | null;
  subtype?: string;
  allowedActivityTypes?: readonly ActivityType[];
  getActivityTypeLabel?: (activityType: ActivityType) => string;
  handleActivityTypeMapping: (csvActivity: string, activityType: string) => void;
}
function ActivityTypeDisplayCell({
  csvType,
  appType,
  subtype,
  allowedActivityTypes,
  getActivityTypeLabel = (activityType) => activityType,
  handleActivityTypeMapping,
}: ActivityTypeDisplayCellProps) {
  const { t } = useTranslation();
  const trimmedCsvType = csvType.trim().toUpperCase();
  const displayValue =
    trimmedCsvType.length > 27 ? `${trimmedCsvType.substring(0, 27)}...` : trimmedCsvType;
  // Show subtype when it differs from the resolved activity type (provides context)
  const showSubtype = subtype && subtype.toUpperCase() !== trimmedCsvType;

  return (
    <div className="flex items-center gap-2">
      <div className="shrink-0">
        <span
          title={trimmedCsvType}
          className={cn("truncate text-xs font-medium", !appType && "text-destructive")}
        >
          {displayValue}
        </span>
        {showSubtype && <span className="text-muted-foreground text-2xs ms-1">{subtype}</span>}
      </div>
      <Icons.ArrowRight
        className="text-muted-foreground size-3.5 shrink-0 rtl:rotate-180"
        aria-hidden="true"
      />
      <div className="ms-auto">
        {appType ? (
          <Badge
            variant={appType === ACTIVITY_SKIP ? "outline" : "secondary"}
            className={cn(
              "cursor-pointer text-xs transition-colors",
              appType === ACTIVITY_SKIP
                ? "text-muted-foreground hover:bg-muted/80 line-through"
                : "hover:bg-secondary/80",
            )}
            onClick={() => handleActivityTypeMapping(trimmedCsvType, "" as ActivityType)}
          >
            {appType === ACTIVITY_SKIP
              ? t("activity:import.mapping.skipped")
              : getActivityTypeLabel(appType as ActivityType)}
          </Badge>
        ) : (
          <SearchableSelect
            options={[
              ...mappableActivityTypes(allowedActivityTypes).map((type) => ({
                value: type,
                label: getActivityTypeLabel(type),
              })),
              {
                value: ACTIVITY_SKIP,
                label: t("activity:import.mapping.skip"),
                className: "text-muted-foreground italic line-through",
              },
            ]}
            value=""
            onValueChange={(newType) =>
              handleActivityTypeMapping(trimmedCsvType, newType as ActivityType)
            }
            placeholder={t("activity:import.mapping.mapType")}
            className={cn(MAPPING_TRIGGER_UNMAPPED_CLASS, "w-35")}
            contentClassName="w-55"
          />
        )}
      </div>
    </div>
  );
}
interface AccountIdDisplayCellProps {
  csvAccountId: string;
  mappedAccountId: string | undefined;
  isInvalid: boolean;
  handleAccountIdMapping: (csvAccountId: string, accountId: string) => void;
}

function AccountIdDisplayCell({
  csvAccountId,
  mappedAccountId,
  isInvalid,
  handleAccountIdMapping,
}: AccountIdDisplayCellProps) {
  const { t } = useTranslation();
  const [selectedAccount, setSelectedAccount] = useState<Account | null>(null);
  const trimmedAccountId = csvAccountId.trim();
  const sourceLabel = trimmedAccountId || t("activity:import.mapping.missingAccount");

  if (mappedAccountId) {
    // When csvAccountId is empty the account comes from the default (no CSV column),
    // so skip the "Missing account →" prefix and just show the resolved account.
    if (!trimmedAccountId) {
      return (
        <Badge
          variant="secondary"
          className="hover:bg-secondary/80 cursor-pointer text-xs transition-colors"
          onClick={() => handleAccountIdMapping(csvAccountId, "")}
        >
          {mappedAccountId}
        </Badge>
      );
    }
    return (
      <div className="flex items-center gap-2">
        <span className="text-muted-foreground shrink-0 truncate text-xs" title={trimmedAccountId}>
          {trimmedAccountId}
        </span>
        <Icons.ArrowRight
          className="text-muted-foreground size-3.5 shrink-0 rtl:rotate-180"
          aria-hidden="true"
        />
        <Badge
          variant="secondary"
          className="hover:bg-secondary/80 ms-auto cursor-pointer text-xs transition-colors"
          onClick={() => handleAccountIdMapping(csvAccountId, "")}
        >
          {mappedAccountId}
        </Badge>
      </div>
    );
  }

  return (
    <div className="flex items-center gap-2">
      <span
        className={cn(
          "shrink-0 truncate text-xs",
          isInvalid ? "text-destructive" : "text-muted-foreground",
        )}
        title={sourceLabel}
      >
        {sourceLabel}
      </span>
      <Icons.ArrowRight
        className="text-muted-foreground size-3.5 shrink-0 rtl:rotate-180"
        aria-hidden="true"
      />
      <div className="ms-auto min-w-45">
        <AccountSelector
          selectedAccount={selectedAccount}
          setSelectedAccount={(account) => {
            setSelectedAccount(account);
            handleAccountIdMapping(trimmedAccountId, account.id);
          }}
          variant="form"
          className={MAPPING_TRIGGER_UNMAPPED_CLASS}
        />
      </div>
    </div>
  );
}

interface SymbolDisplayCellProps {
  csvSymbol: string;
  mappedSymbol: string | undefined;
  isInvalid: boolean;
  handleSymbolMapping: (
    csvSymbol: string,
    newSymbol: string,
    searchResult?: SymbolSearchResult,
  ) => void;
}
function SymbolDisplayCell({
  csvSymbol,
  mappedSymbol,
  isInvalid,
  handleSymbolMapping,
}: SymbolDisplayCellProps) {
  const { t } = useTranslation();
  const [isEditing, setIsEditing] = useState(false);

  // Don't show anything if the symbol is empty/doesn't exist AND it's not invalid
  // We still want to show invalid empty symbols so they can be mapped
  if ((!csvSymbol || csvSymbol.trim() === "") && !isInvalid) {
    return null;
  }

  const showSearchInput = isEditing || (isInvalid && !mappedSymbol);

  if (showSearchInput) {
    return (
      <div className="flex items-center gap-2">
        <span
          className={cn(
            "shrink-0 truncate text-xs",
            isInvalid ? "text-destructive" : "text-muted-foreground",
          )}
          title={csvSymbol || t("activity:import.mapping.emptySymbol")}
        >
          {csvSymbol || "-"}
        </span>
        <Icons.ArrowRight
          className="text-muted-foreground size-3.5 shrink-0 rtl:rotate-180"
          aria-hidden="true"
        />
        <div className="ms-auto min-w-45">
          <TickerSearchInput
            defaultValue={mappedSymbol || ""}
            placeholder={t("activity:import.mapping.mapSymbol")}
            onSelectResult={(newSymbol, searchResult) => {
              handleSymbolMapping(csvSymbol, newSymbol, searchResult);
              setIsEditing(false);
            }}
            className={MAPPING_TRIGGER_UNMAPPED_CLASS}
          />
        </div>
      </div>
    );
  }

  // Mapped symbol (source differs from target) — show source → target
  if (mappedSymbol) {
    return (
      <div className="flex items-center gap-2">
        <span className="text-muted-foreground shrink-0 truncate text-xs" title={csvSymbol}>
          {csvSymbol}
        </span>
        <Icons.ArrowRight
          className="text-muted-foreground size-3.5 shrink-0 rtl:rotate-180"
          aria-hidden="true"
        />
        <Badge
          variant="secondary"
          className="hover:bg-secondary/80 ms-auto cursor-pointer text-xs transition-colors"
          onClick={() => setIsEditing(true)}
        >
          {mappedSymbol}
        </Badge>
      </div>
    );
  }

  // Valid symbol, no mapping needed — single badge
  return (
    <Badge
      variant="secondary"
      className="hover:bg-secondary/80 cursor-pointer text-xs transition-colors"
      onClick={() => setIsEditing(true)}
    >
      {csvSymbol}
    </Badge>
  );
}

export function MappingCell({
  field,
  row,
  mapping,
  accounts,
  getMappedValue,
  handleActivityTypeMapping,
  handleSymbolMapping,
  handleAccountIdMapping,
  invalidSymbols,
  invalidAccounts,
  allowedActivityTypes,
  getActivityTypeLabel,
}: {
  field: ImportFormat;
  row: CsvRowData;
  mapping: ImportMappingData;
  accounts: Account[];
  getMappedValue: (row: CsvRowData, field: ImportFormat) => string;
  handleActivityTypeMapping: (csvActivity: string, activityType: string) => void;
  handleSymbolMapping: (
    csvSymbol: string,
    newSymbol: string,
    searchResult?: SymbolSearchResult,
  ) => void;
  handleAccountIdMapping?: (csvAccountId: string, accountId: string) => void;
  invalidSymbols: string[];
  invalidAccounts: string[];
  allowedActivityTypes?: readonly ActivityType[];
  getActivityTypeLabel?: (activityType: ActivityType) => string;
}) {
  // Get the field's value from the row
  const value = getMappedValue(row, field);

  // Nothing to display if value is empty and not a special field
  if (!value || value.trim() === "") {
    // For symbol field, if it's invalid (e.g. empty but required), we might still want to render SymbolDisplayCell
    if (field === ImportFormat.SYMBOL && invalidSymbols.includes(value.trim())) {
      // Fall through to SymbolDisplayCell rendering
    } else if (field === ImportFormat.ACCOUNT) {
      // Fall through so the row shows the missing-account state.
    } else {
      return <span className="text-muted-foreground text-xs">-</span>;
    }
  }

  // Special fields with custom renderers
  if (field === ImportFormat.ACTIVITY_TYPE) {
    const mappedType = findMappedActivityType(value, mapping.activityMappings) as string | null;
    const appType = allowedMappedActivityType(mappedType, allowedActivityTypes);
    const subtype = getMappedValue(row, ImportFormat.SUBTYPE)?.trim();
    return (
      <ActivityTypeDisplayCell
        csvType={value}
        appType={appType}
        subtype={subtype}
        allowedActivityTypes={allowedActivityTypes}
        getActivityTypeLabel={getActivityTypeLabel}
        handleActivityTypeMapping={handleActivityTypeMapping}
      />
    );
  }

  if (field === ImportFormat.SYMBOL) {
    const symbol = value.trim();

    // Skip symbol display when not required (pure cash types, cash symbols)
    const csvType = getMappedValue(row, ImportFormat.ACTIVITY_TYPE)?.trim();
    const csvSubtype = getMappedValue(row, ImportFormat.SUBTYPE)?.trim();
    const appType = csvType ? findMappedActivityType(csvType, mapping.activityMappings) : null;
    if (appType && !shouldResolveImportAsset(appType, csvSubtype, symbol)) {
      return <span className="text-muted-foreground text-xs">-</span>;
    }

    const isInvalid = invalidSymbols.includes(symbol);
    const mappedSymbol = mapping.symbolMappings[symbol];
    return (
      <SymbolDisplayCell
        csvSymbol={symbol}
        mappedSymbol={mappedSymbol}
        isInvalid={isInvalid}
        handleSymbolMapping={handleSymbolMapping}
      />
    );
  }

  if (field === ImportFormat.ACCOUNT) {
    const mappingKey = value?.trim() || "";
    const isInvalid = mappingKey === "" || invalidAccounts.includes(mappingKey);
    const mappedAccountId = mapping.accountMappings?.[mappingKey];
    const account = accounts.find((acc) => acc.id === mappedAccountId);
    return (
      <AccountIdDisplayCell
        csvAccountId={value}
        mappedAccountId={account?.name}
        isInvalid={isInvalid}
        handleAccountIdMapping={handleAccountIdMapping!}
      />
    );
  }

  // Default renderer for other fields
  return <span className="text-muted-foreground text-xs">{value}</span>;
}
