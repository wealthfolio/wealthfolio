import { searchTicker } from "@/adapters";
import { BENCHMARKS } from "@/components/benchmark-symbol-selector";
import { useAccounts } from "@/hooks/use-accounts";
import { usePortfolios } from "@/hooks/use-portfolios";
import { getAccountTypeIcon } from "@/lib/account-type-icons";
import { AccountPurpose, accountSupportsPurpose, getExchangeDisplayName } from "@/lib/constants";
import type { SymbolSearchResult, TrackedItem } from "@/lib/types";
import { cn } from "@/lib/utils";
import { useQuery } from "@tanstack/react-query";
import {
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
  Icons,
  Popover,
  PopoverContent,
  PopoverTrigger,
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
  type Icon,
} from "@wealthfolio/ui";
import {
  Command,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
} from "@wealthfolio/ui/components/ui/command";
import {
  useMemo,
  useRef,
  useState,
  type ReactElement,
  type ReactNode,
  type RefObject,
} from "react";
import { useTranslation } from "react-i18next";
import { isSingleItemKind, type PerformanceCardKind } from "./performance-charts";
import { ALL_PORTFOLIO_ITEM } from "./performance-selection";
import { performanceItemLabel } from "./performance-view-model";

const GROUP_CLASS =
  "[&_[cmdk-group-heading]]:bg-popover [&_[cmdk-group-heading]]:sticky [&_[cmdk-group-heading]]:top-0 [&_[cmdk-group-heading]]:z-10";

interface PickerOption {
  item: TrackedItem;
  icon: Icon;
  detail?: string;
}

interface PickerListProps {
  selectedIds: ReadonlySet<string>;
  onToggle: (item: TrackedItem) => void;
  /** Benchmarks used on the page's other charts, listed first. */
  suggestions: TrackedItem[];
  /** Only accounts and portfolios, for cards that can't show a benchmark. */
  accountsOnly?: boolean;
}

/** Accounts, portfolios and benchmarks in one searchable list; each row toggles. */
function PickerList({ selectedIds, onToggle, suggestions, accountsOnly = false }: PickerListProps) {
  const { t } = useTranslation();
  const [query, setQuery] = useState("");
  // The text the person asked to look up: typing alone never leaves the device,
  // as it may be an account's name.
  const [lookup, setLookup] = useState("");
  // Hidden accounts too, as the page's account selector offered them.
  const { accounts } = useAccounts({ filterActive: false, includeArchived: false });
  const { data: portfolios = [] } = usePortfolios();
  const search = query.trim();
  const needle = search.toLowerCase();
  const matches = (...texts: (string | undefined)[]) =>
    !needle || texts.some((text) => text?.toLowerCase().includes(needle));

  const {
    data: searchResults,
    isLoading: isSearching,
    isError: isSearchError,
  } = useQuery<SymbolSearchResult[], Error>({
    queryKey: ["benchmark-ticker-search", lookup],
    queryFn: () => searchTicker(lookup),
    enabled: !accountsOnly && lookup.length > 2,
  });
  const showsLookup = !accountsOnly && search.length > 2 && lookup === search;

  const accountOptions = useMemo<PickerOption[]>(
    () => [
      { item: ALL_PORTFOLIO_ITEM, icon: Icons.Wallet },
      ...accounts
        .filter((account) => accountSupportsPurpose(account, AccountPurpose.PERFORMANCE))
        .map((account) => ({
          item: {
            id: account.id,
            type: "account" as const,
            name: account.name,
            accountScope: { type: "account" as const, accountId: account.id },
          },
          icon: getAccountTypeIcon(account.accountType),
          detail: account.currency,
        })),
    ],
    [accounts],
  );
  const portfolioOptions = useMemo<PickerOption[]>(
    () =>
      portfolios.map((portfolio) => ({
        item: {
          id: portfolio.id,
          type: "account" as const,
          name: portfolio.name,
          accountScope: { type: "portfolio" as const, portfolioId: portfolio.id },
        },
        icon: Icons.Folder,
      })),
    [portfolios],
  );
  const listedSymbols = new Set(BENCHMARKS.flatMap((group) => group.items.map((b) => b.symbol)));
  const searchOptions: PickerOption[] = (searchResults ?? [])
    .filter((result) => !listedSymbols.has(result.symbol))
    .filter(
      (result) =>
        !suggestions.some((item) => item.id === (result.existingAssetId || result.symbol)),
    )
    .sort((a, b) => b.score - a.score)
    .slice(0, 8)
    .map((result) => ({
      item: {
        id: result.existingAssetId || result.symbol,
        type: "symbol" as const,
        name: result.longName || result.symbol,
      },
      icon: Icons.TrendingUp,
      detail: result.exchange
        ? result.exchangeName || getExchangeDisplayName(result.exchange)
        : result.symbol,
    }));

  const renderOption = ({ item, icon: OptionIcon, detail }: PickerOption) => {
    const isSelected = selectedIds.has(item.id);
    const label = performanceItemLabel(item, t);
    return (
      <CommandItem
        key={item.id}
        value={item.id}
        onSelect={() => {
          onToggle(item);
          // Ready for the next pick: a search usually finds one item.
          setQuery("");
        }}
        aria-checked={isSelected}
        className="flex items-center gap-2 py-1.5"
      >
        <OptionIcon className="h-4 w-4 shrink-0 opacity-70" />
        <span dir="auto" className="min-w-0 truncate rtl:text-right">
          {label}
        </span>
        {detail && <span className="text-muted-foreground shrink-0 text-xs">{detail}</span>}
        <Icons.Check
          className={cn("ms-auto h-4 w-4 shrink-0", isSelected ? "opacity-100" : "opacity-0")}
        />
      </CommandItem>
    );
  };

  const shownAccounts = accountOptions.filter(({ item, detail }) =>
    matches(performanceItemLabel(item, t), detail),
  );
  const shownPortfolios = portfolioOptions.filter(({ item }) => matches(item.name));
  const shownSuggestions = (accountsOnly ? [] : suggestions)
    .filter((item) => matches(item.name, item.id))
    // A saved benchmark's id can be an internal asset id, so only its name shows.
    .map((item) => ({ item, icon: Icons.TrendingUp }));
  // A benchmark already listed on this page isn't listed again.
  const listedIds = new Set(shownSuggestions.map(({ item }) => item.id));

  return (
    <Command shouldFilter={false} className="flex h-full flex-col">
      <CommandInput
        placeholder={t(
          accountsOnly ? "performance:charts.search_accounts" : "performance:charts.search",
        )}
        value={query}
        onValueChange={setQuery}
      />
      <CommandList className="max-h-none flex-1 overflow-y-auto md:max-h-80">
        {/* A failed search says so in its own group instead. */}
        {!(showsLookup && isSearchError) && (
          <CommandEmpty>
            {isSearching ? t("common:searching") : t("performance:charts.no_results")}
          </CommandEmpty>
        )}
        {shownSuggestions.length > 0 && (
          <CommandGroup heading={t("performance:charts.on_this_page")} className={GROUP_CLASS}>
            {shownSuggestions.map(renderOption)}
          </CommandGroup>
        )}
        {shownAccounts.length > 0 && (
          <CommandGroup heading={t("common:component.accounts")} className={GROUP_CLASS}>
            {shownAccounts.map(renderOption)}
          </CommandGroup>
        )}
        {shownPortfolios.length > 0 && (
          <CommandGroup heading={t("common:component.portfolios")} className={GROUP_CLASS}>
            {shownPortfolios.map(renderOption)}
          </CommandGroup>
        )}
        {!accountsOnly &&
          BENCHMARKS.map((group) => {
            const options = group.items
              .filter((benchmark) => !listedIds.has(benchmark.symbol))
              .filter((benchmark) =>
                matches(
                  benchmark.name,
                  benchmark.symbol,
                  t(`common:component.${benchmark.descriptionKey}`),
                ),
              )
              .map((benchmark) => ({
                item: { id: benchmark.symbol, type: "symbol" as const, name: benchmark.name },
                icon: Icons.TrendingUp,
                detail: benchmark.symbol,
              }));
            if (!options.length) return null;
            return (
              <CommandGroup
                key={group.groupKey}
                heading={t(`common:component.${group.groupKey}`)}
                className={GROUP_CLASS}
              >
                {options.map(renderOption)}
              </CommandGroup>
            );
          })}
        {!accountsOnly && search.length > 2 && !showsLookup && (
          <CommandGroup className={GROUP_CLASS}>
            <CommandItem
              value="market-data-lookup"
              onSelect={() => setLookup(search)}
              className="flex items-center gap-2 py-1.5"
            >
              <Icons.Search className="h-4 w-4 shrink-0 opacity-70" />
              <span className="min-w-0 truncate">
                {t("performance:charts.search_market", { query: search })}
              </span>
            </CommandItem>
          </CommandGroup>
        )}
        {showsLookup && (isSearchError || searchOptions.length > 0) && (
          <CommandGroup heading={t("common:component.search_results")} className={GROUP_CLASS}>
            {isSearchError ? (
              <div className="text-muted-foreground p-3 text-sm">{t("common:error_searching")}</div>
            ) : (
              searchOptions.map(renderOption)
            )}
          </CommandGroup>
        )}
      </CommandList>
    </Command>
  );
}

interface PickerShellProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** The button that opens it; without one, it opens beside `anchor`. */
  trigger?: ReactElement;
  anchor?: RefObject<HTMLElement | null>;
  isMobile: boolean;
  title: string;
  children: ReactNode;
  footer?: ReactNode;
  align?: "start" | "end";
  /** The phone sheet's line under its title. */
  description?: string;
}

/** A popover beside the button on wide screens, a bottom sheet on phones. */
function PickerShell({
  open,
  onOpenChange,
  trigger,
  anchor,
  isMobile,
  title,
  children,
  footer,
  align = "start",
  description,
}: PickerShellProps) {
  const { t } = useTranslation();
  if (isMobile) {
    return (
      <Sheet open={open} onOpenChange={onOpenChange}>
        {trigger}
        <SheetContent side="bottom" className="mx-1 flex h-[85vh] flex-col rounded-t-4xl p-0">
          <SheetHeader className="border-border border-b px-6 py-4">
            <SheetTitle>{title}</SheetTitle>
            <SheetDescription>
              {description ?? t("performance:charts.picker_description")}
            </SheetDescription>
          </SheetHeader>
          <div className="min-h-0 flex-1">{children}</div>
          {footer && <div className="border-border border-t p-3">{footer}</div>}
        </SheetContent>
      </Sheet>
    );
  }
  return (
    <Popover open={open} onOpenChange={onOpenChange}>
      {trigger && <PopoverTrigger render={trigger} />}
      <PopoverContent className="w-88 p-0" align={align} anchor={anchor} aria-label={title}>
        {children}
        {footer && <div className="border-border border-t p-2">{footer}</div>}
      </PopoverContent>
    </Popover>
  );
}

interface ComparisonPickerProps extends PickerListProps {
  isMobile: boolean;
}

/** The "+" on a chart card: ticking a row adds it to the chart, unticking removes it. */
export function ComparisonPicker({
  selectedIds,
  onToggle,
  suggestions,
  accountsOnly,
  isMobile,
}: ComparisonPickerProps) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const label = t("performance:charts.add_to_chart");
  return (
    <PickerShell
      open={open}
      onOpenChange={setOpen}
      isMobile={isMobile}
      title={label}
      trigger={
        <Button
          variant="outline"
          size="icon"
          aria-label={label}
          title={label}
          onClick={isMobile ? () => setOpen(true) : undefined}
          className="text-muted-foreground hover:text-foreground size-8 shrink-0 border-dashed bg-transparent shadow-none"
        >
          <Icons.Plus className="h-4 w-4" />
        </Button>
      }
    >
      <PickerList
        selectedIds={selectedIds}
        onToggle={onToggle}
        suggestions={suggestions}
        accountsOnly={accountsOnly}
      />
    </PickerShell>
  );
}

interface AddChartPickerProps {
  onAdd: (items: TrackedItem[], kind: PerformanceCardKind) => void;
  suggestions: TrackedItem[];
  isMobile: boolean;
}

/**
 * The page's add button: a menu of card kinds, then a list of what goes in the
 * card, so a new card never starts empty. A monthly card takes one account or
 * portfolio, added as soon as it is picked.
 */
export function AddChartPicker({ onAdd, suggestions, isMobile }: AddChartPickerProps) {
  const { t } = useTranslation();
  const buttonRef = useRef<HTMLButtonElement>(null);
  // The kind being added, while its list is open.
  const [kind, setKind] = useState<PerformanceCardKind | null>(null);
  const [draft, setDraft] = useState<TrackedItem[]>([]);
  const draftIds = useMemo(() => new Set(draft.map((item) => item.id)), [draft]);
  const close = () => {
    setKind(null);
    setDraft([]);
  };
  const single = isSingleItemKind(kind ?? undefined);
  const toggle = (item: TrackedItem) => {
    if (kind && single) {
      onAdd([item], kind);
      close();
      return;
    }
    setDraft((current) =>
      current.some((candidate) => candidate.id === item.id)
        ? current.filter((candidate) => candidate.id !== item.id)
        : [...current, item],
    );
  };
  const label = t("performance:charts.add");
  const pickerDescription =
    kind === "valuation"
      ? t("performance:charts.valuation_description")
      : t("performance:charts.picker_description");
  return (
    <>
      <DropdownMenu>
        <TooltipProvider>
          <Tooltip>
            <DropdownMenuTrigger
              render={
                <TooltipTrigger
                  render={
                    <Button
                      ref={buttonRef}
                      variant="secondary"
                      size="icon-xs"
                      aria-label={label}
                      // The phone margin keeps its row as tall as the account filter's.
                      className="text-muted-foreground hover:text-foreground size-9 shrink-0 rounded-full max-md:my-1"
                    />
                  }
                />
              }
            >
              <Icons.Plus className="h-4 w-4" />
            </DropdownMenuTrigger>
            <TooltipContent>{label}</TooltipContent>
          </Tooltip>
        </TooltipProvider>
        <DropdownMenuContent align="end" className="w-52">
          <DropdownMenuItem onClick={() => setKind("comparison")}>
            <Icons.TrendingUp className="me-2 h-4 w-4" />
            {t("performance:charts.kind_comparison")}
          </DropdownMenuItem>
          <DropdownMenuItem onClick={() => setKind("valuation")}>
            <Icons.Coins className="me-2 h-4 w-4" />
            {t("performance:charts.kind_valuation")}
          </DropdownMenuItem>
          <DropdownMenuItem onClick={() => setKind("monthly")}>
            <Icons.Grid3x3 className="me-2 h-4 w-4" />
            {t("performance:monthly_returns")}
          </DropdownMenuItem>
          <DropdownMenuItem onClick={() => setKind("realized")}>
            <Icons.Receipt className="me-2 h-4 w-4" />
            {t("performance:realized.title")}
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
      <PickerShell
        open={kind !== null}
        onOpenChange={(open) => {
          if (!open) close();
        }}
        anchor={buttonRef}
        isMobile={isMobile}
        title={
          kind === "monthly"
            ? t("performance:monthly_returns")
            : kind === "realized"
              ? t("performance:realized.title")
              : kind === "valuation"
                ? t("performance:charts.kind_valuation")
                : label
        }
        align="end"
        description={
          kind === "monthly"
            ? t("performance:monthly.select_account")
            : kind === "realized"
              ? t("performance:realized.select_account")
              : pickerDescription
        }
        footer={
          kind === null || single ? undefined : draft.length > 0 ? (
            <Button
              className="w-full"
              onClick={() => {
                onAdd(draft, kind);
                close();
              }}
            >
              {label}
            </Button>
          ) : (
            <p className="text-muted-foreground px-1 py-1.5 text-center text-xs">
              {pickerDescription}
            </p>
          )
        }
      >
        <PickerList
          selectedIds={draftIds}
          onToggle={toggle}
          suggestions={suggestions}
          accountsOnly={single || kind === "valuation"}
        />
      </PickerShell>
    </>
  );
}

interface AccountPickerProps {
  item: TrackedItem;
  onSelect: (item: TrackedItem) => void;
  isMobile: boolean;
  /** What picking an account shows, under the list's title on a phone. */
  description: string;
  className?: string;
}

/**
 * A one-account card's title: the account or portfolio it shows, which opens
 * a list to change it.
 */
export function AccountPicker({
  item,
  onSelect,
  isMobile,
  description,
  className,
}: AccountPickerProps) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const name = performanceItemLabel(item, t);
  const title = t("performance:charts.choose_account");
  return (
    <PickerShell
      open={open}
      onOpenChange={setOpen}
      isMobile={isMobile}
      title={title}
      description={description}
      trigger={
        <button
          type="button"
          aria-label={t("performance:charts.change_account", { name })}
          onClick={isMobile ? () => setOpen(true) : undefined}
          className={cn(
            "hover:bg-muted focus-visible:ring-ring/50 -mx-1.5 inline-flex max-w-full min-w-0 items-center gap-1 rounded-md px-1.5 text-start outline-none focus-visible:ring-2",
            className,
          )}
        >
          <span dir="auto" className="truncate rtl:text-right">
            {name}
          </span>
          <Icons.ChevronDown className="text-muted-foreground size-4 shrink-0" aria-hidden="true" />
        </button>
      }
    >
      <PickerList
        selectedIds={new Set([item.id])}
        onToggle={(next) => {
          onSelect(next);
          setOpen(false);
        }}
        suggestions={[]}
        accountsOnly
      />
    </PickerShell>
  );
}
