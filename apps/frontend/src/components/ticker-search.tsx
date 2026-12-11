import { useIsMobileViewport } from "@/hooks/use-platform";
import {
  Sheet,
  SheetContent,
  SheetHeader,
  SheetTitle,
  SheetDescription,
  SheetTrigger,
} from "@wealthfolio/ui/components/ui/sheet";
import { searchTicker } from "@/adapters";
import { getExchangeDisplayName } from "@/lib/constants";
import { debounce } from "@/lib/debounce";
import { SymbolSearchResult } from "@/lib/types";
import { cn } from "@/lib/utils";
import { useQuery } from "@tanstack/react-query";
import {
  SheetScreen,
  SheetScreenTrigger,
  useAmountFormatting,
  useInSheetNavigation,
} from "@wealthfolio/ui";
import { Button } from "@wealthfolio/ui/components/ui/button";
import {
  Command,
  CommandInput,
  CommandItem,
  CommandList,
  CommandSeparator,
} from "@wealthfolio/ui/components/ui/command";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { Popover, PopoverContent, PopoverTrigger } from "@wealthfolio/ui/components/ui/popover";
import { Skeleton } from "@wealthfolio/ui/components/ui/skeleton";
import { useComposedRefs } from "@wealthfolio/ui/hooks";
import { Command as CommandPrimitive } from "cmdk";
import { forwardRef, memo, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { CreateCustomAssetDialog } from "./create-custom-asset-dialog";

interface QuoteInfo {
  price: number | null;
  currency?: string;
  isLoading: boolean;
}

interface SearchProps {
  id?: string;
  selectedResult?: SymbolSearchResult;
  defaultValue?: string;
  value?: string;
  placeholder?: string;
  onSelectResult: (symbol: string, searchResult?: SymbolSearchResult) => void;
  /** Controlled open state (optional). */
  open?: boolean;
  /** Controlled open change handler (optional). */
  onOpenChange?: (open: boolean) => void;
  /** When true, focuses the search input when the popover opens. */
  autoFocusSearch?: boolean;
  className?: string;
  /** Default currency to use for custom assets (typically from account) */
  defaultCurrency?: string;
  /** Optional exchange MIC for display context when value is canonical (e.g., SHOP -> SHOP (TSX)). */
  selectedExchangeMic?: string;
  /** Quote info to display in the trigger after selection */
  quoteInfo?: QuoteInfo;
  /** Called when the user clears the selection */
  onClear?: () => void;
  /** Hide the "Create custom (manual)" option in search results */
  hideCustomCreate?: boolean;
  /** Test ID for e2e testing */
  "data-testid"?: string;
  /** Accessible name for the trigger, e.g. to disambiguate multiple pickers in one form */
  "aria-label"?: string;
}

interface SearchResultsProps {
  results?: SymbolSearchResult[];
  query: string;
  isLoading: boolean;
  isError?: boolean;
  selectedResult: SearchProps["selectedResult"];
  onSelect: (symbol: SymbolSearchResult) => void;
  onCreateCustomAsset: () => void;
  hideCustomCreate?: boolean;
}

function getSearchResultKey(result: SymbolSearchResult) {
  if (result.existingAssetId) return result.existingAssetId;
  const parts = [
    result.symbol,
    result.exchangeMic ?? result.exchange,
    result.currency,
    result.longName ?? result.shortName,
    result.index,
  ].filter(Boolean);
  return parts.join("|");
}

// Memoize search results component
const SearchResults = memo(
  ({
    results,
    query,
    isLoading,
    selectedResult,
    onSelect,
    onCreateCustomAsset,
    hideCustomCreate,
  }: SearchResultsProps) => {
    const { t } = useTranslation();
    const hasResults = results && results.length > 0;
    const showNoResults = !isLoading && !hasResults && query.length > 1;
    const selectedKey = selectedResult ? getSearchResultKey(selectedResult) : null;

    return (
      <CommandList>
        {isLoading ? (
          <CommandPrimitive.Loading>
            <div className="space-y-2 p-1">
              <Skeleton className="h-8 w-full" />
              <Skeleton className="h-8 w-full" />
              <Skeleton className="h-8 w-full" />
            </div>
          </CommandPrimitive.Loading>
        ) : null}

        {/* Before a search, say what the empty list is for. */}
        {!isLoading && !query.trim() && (
          <div className="text-muted-foreground px-2 py-6 text-center text-sm">
            {t("ui:search.typeToSearch")}
          </div>
        )}

        {/* No results message */}
        {showNoResults && (
          <div className="text-muted-foreground px-2 py-3 text-center text-sm">
            {t("common:component.no_matches_for", { query })}
          </div>
        )}

        {/* Search results */}
        {hasResults &&
          results.map((ticker) => {
            // Use exchangeName if available (from backend), otherwise map exchange code to friendly name
            const exchangeDisplay = ticker.exchangeName || getExchangeDisplayName(ticker.exchange);
            const displayName = ticker.longName || ticker.shortName || ticker.symbol;
            const itemKey = getSearchResultKey(ticker);
            const isSelected = selectedKey === itemKey;
            return (
              <CommandItem
                key={itemKey}
                onSelect={() => onSelect(ticker)}
                value={itemKey}
                className="flex items-center justify-between gap-3 rounded-none py-2"
              >
                {/* The name gives way to a long exchange; on a phone screen both read larger. */}
                <div className="flex min-w-0 flex-1 flex-col">
                  <span className="font-mono text-xs font-semibold uppercase in-[[data-sheet-screen]]:text-base">
                    {ticker.symbol}
                  </span>
                  <span className="text-muted-foreground line-clamp-1 text-xs in-[[data-sheet-screen]]:text-sm">
                    {displayName}
                  </span>
                </div>
                <div className="flex shrink-0 items-center gap-2">
                  <div className="flex flex-col items-end">
                    <span className="text-muted-foreground text-xs in-[[data-sheet-screen]]:text-sm">
                      {exchangeDisplay}
                    </span>
                    {ticker.currency && (
                      <span className="text-muted-foreground text-2xs in-[[data-sheet-screen]]:text-xs">
                        {ticker.currency}
                      </span>
                    )}
                  </div>
                  {isSelected && <Icons.Check className="size-4" />}
                </div>
              </CommandItem>
            );
          })}

        {/* A custom asset starts with a symbol, rather than an empty placeholder. */}
        {!isLoading && !hideCustomCreate && !!query.trim() && (
          <>
            {hasResults && <CommandSeparator />}
            <CommandItem
              onSelect={onCreateCustomAsset}
              value={`create-custom-${query}`}
              className="flex items-center gap-3 py-2"
            >
              <Icons.PlusCircle className="text-muted-foreground size-4" />
              <div className="flex flex-col">
                <span className="font-mono text-xs font-semibold uppercase in-[[data-sheet-screen]]:text-base">
                  {query.trim().toUpperCase()}
                </span>
                <span className="text-muted-foreground text-xs in-[[data-sheet-screen]]:text-sm">
                  {t("common:component.create_custom_manual")}
                </span>
              </div>
            </CommandItem>
          </>
        )}
      </CommandList>
    );
  },
);

SearchResults.displayName = "SearchResults";

function isElementVisible(element: HTMLElement) {
  return !!(element.offsetWidth || element.offsetHeight || element.getClientRects().length);
}

function getFocusableElementsInDocument(doc: Document) {
  const selector = [
    "a[href]",
    "button:not([disabled])",
    "input:not([disabled]):not([type='hidden'])",
    "select:not([disabled])",
    "textarea:not([disabled])",
    "[tabindex]:not([tabindex='-1'])",
  ].join(",");

  return Array.from(doc.querySelectorAll<HTMLElement>(selector)).filter((element) => {
    if (element.getAttribute("aria-hidden") === "true") return false;
    if (!isElementVisible(element)) return false;
    return true;
  });
}

function focusRelativeTo(anchor: HTMLElement, direction: "next" | "prev") {
  const doc = anchor.ownerDocument;
  const focusables = getFocusableElementsInDocument(doc);
  const anchorIndex = focusables.indexOf(anchor);
  if (anchorIndex < 0) return;

  const offset = direction === "next" ? 1 : -1;
  focusables[anchorIndex + offset]?.focus();
}

const TickerSearchInput = forwardRef<HTMLButtonElement, SearchProps>(
  (
    {
      id,
      selectedResult,
      defaultValue,
      value,
      placeholder,
      onSelectResult,
      open: openProp,
      onOpenChange,
      autoFocusSearch = false,
      className,
      defaultCurrency,
      selectedExchangeMic,
      quoteInfo,
      onClear,
      hideCustomCreate,
      "data-testid": testId,
      "aria-label": ariaLabel,
    },
    ref,
  ) => {
    const amountFormatting = useAmountFormatting();
    const isMobile = useIsMobileViewport();
    const inSheetNavigation = useInSheetNavigation();
    const fillsSheet = isMobile || inSheetNavigation;
    const { t } = useTranslation();
    const resolvedPlaceholder = placeholder ?? t("common:component.select_symbol");
    const isControlled = openProp !== undefined;
    const [uncontrolledOpen, setUncontrolledOpen] = useState(false);
    const open = isControlled ? openProp : uncontrolledOpen;
    const [customAssetDialogOpen, setCustomAssetDialogOpen] = useState(false);
    const [searchQuery, setSearchQuery] = useState(defaultValue ?? value ?? "");
    const [debouncedQuery, setDebouncedQuery] = useState("");

    // Structured selection data for the rich trigger display
    const [selectedTicker, setSelectedTicker] = useState<{
      symbol: string;
      name: string;
      exchangeDisplay: string;
    } | null>(() => {
      if (selectedResult) {
        const exchangeDisplay =
          selectedResult.exchangeName || getExchangeDisplayName(selectedResult.exchange);
        return {
          symbol: selectedResult.symbol,
          name: selectedResult.longName || selectedResult.shortName || selectedResult.symbol,
          exchangeDisplay: exchangeDisplay || "",
        };
      }
      if (value) {
        const exchangeDisplay = getExchangeDisplayName(selectedExchangeMic) || "";
        return { symbol: value, name: "", exchangeDisplay };
      }
      return null;
    });

    // Keep a simple string for search query comparison
    const [selected, setSelected] = useState(() => {
      if (selectedResult) {
        const exchangeDisplay =
          selectedResult.exchangeName || getExchangeDisplayName(selectedResult.exchange);
        const exchangeSuffix = exchangeDisplay ? ` (${exchangeDisplay})` : "";
        return `${selectedResult.symbol} - ${selectedResult.longName}${exchangeSuffix}`;
      }
      if (defaultValue) {
        return defaultValue;
      }
      if (value) {
        const exchangeDisplay = getExchangeDisplayName(selectedExchangeMic);
        if (exchangeDisplay) {
          return `${value} (${exchangeDisplay})`;
        }
        return value;
      }
      return "";
    });
    const inputRef = useRef<HTMLInputElement>(null);
    const triggerRef = useRef<HTMLButtonElement>(null);
    // Tab in the search field closes the list and moves on from the trigger.
    const [tabCloseDirection, setTabCloseDirection] = useState<null | "next" | "prev">(null);
    const composedTriggerRef = useComposedRefs(ref, triggerRef);

    // Create debounced search function
    const debouncedSearch = useMemo(
      () =>
        debounce((query: string) => {
          setDebouncedQuery(query);
        }, 300),
      [],
    );

    // Handle search query changes
    const handleSearchChange = useCallback(
      (newQuery: string) => {
        setSearchQuery(newQuery);
        debouncedSearch(newQuery);
      },
      [debouncedSearch],
    );

    const handleSelectResult = useCallback(
      (ticker: SymbolSearchResult) => {
        onSelectResult(ticker?.symbol, ticker);
        const exchangeDisplay = ticker?.exchangeName || getExchangeDisplayName(ticker?.exchange);
        const exchangeSuffix = exchangeDisplay ? ` (${exchangeDisplay})` : "";
        const displayText = ticker ? `${ticker.symbol} - ${ticker.longName}${exchangeSuffix}` : "";
        setSearchQuery(displayText);
        setSelected(displayText);
        setSelectedTicker({
          symbol: ticker.symbol,
          name: ticker.longName || ticker.shortName || ticker.symbol,
          exchangeDisplay: exchangeDisplay || "",
        });
        if (isControlled) {
          onOpenChange?.(false);
        } else {
          setUncontrolledOpen(false);
        }
        debouncedSearch.cancel();
      },
      [onSelectResult, debouncedSearch, isControlled, onOpenChange],
    );

    useEffect(() => {
      if (selectedResult) {
        const exchangeDisplay =
          selectedResult.exchangeName || getExchangeDisplayName(selectedResult.exchange);
        const exchangeSuffix = exchangeDisplay ? ` (${exchangeDisplay})` : "";
        const displayText = `${selectedResult.symbol} - ${
          selectedResult.longName || selectedResult.shortName || selectedResult.symbol
        }${exchangeSuffix}`;
        setSelected(displayText);
        setSelectedTicker({
          symbol: selectedResult.symbol,
          name: selectedResult.longName || selectedResult.shortName || selectedResult.symbol,
          exchangeDisplay: exchangeDisplay || "",
        });
        return;
      }

      const current = value ?? defaultValue ?? "";
      if (!current) {
        setSelected("");
        setSelectedTicker(null);
        return;
      }
      // Don't overwrite a richer internal selection with a bare value sync
      if (selectedTicker?.symbol === current && selectedTicker.name) return;
      const exchangeDisplay = getExchangeDisplayName(selectedExchangeMic);
      const next = exchangeDisplay ? `${current} (${exchangeDisplay})` : current;
      setSelected((prev) => (prev === next ? prev : next));
      setSelectedTicker({ symbol: current, name: "", exchangeDisplay: exchangeDisplay || "" });
      // oxlint-disable-next-line react/exhaustive-deps
    }, [defaultValue, selectedExchangeMic, selectedResult, value]);

    // Handle "Create custom asset" click
    const handleCreateCustomAsset = useCallback(() => {
      // Don't close the popover here — in controlled mode, closing triggers the
      // parent's onOpenChange which may unmount this component (and the dialog
      // rendered inside it) before it can appear.  The dialog overlays on top;
      // once an asset is created, handleSelectResult closes the popover normally.
      debouncedSearch.cancel();
      setCustomAssetDialogOpen(true);
    }, [debouncedSearch]);

    // Handle custom asset created from dialog
    const handleCustomAssetCreated = useCallback(
      (searchResult: SymbolSearchResult) => {
        // Select the newly created custom asset
        handleSelectResult(searchResult);
      },
      [handleSelectResult],
    );

    // Auto-search on mount when a defaultValue is pre-filled
    useEffect(() => {
      if (defaultValue && defaultValue.length > 1) {
        setDebouncedQuery(defaultValue);
      }
      // oxlint-disable-next-line react/exhaustive-deps
    }, []);

    // Use debounced query for API call
    const { data, isLoading, isError } = useQuery<SymbolSearchResult[], Error>({
      queryKey: ["ticker-search", debouncedQuery],
      queryFn: () => searchTicker(debouncedQuery),
      enabled:
        debouncedQuery?.length > 1 &&
        // Only block re-search after an actual confirmed selection (name is populated),
        // not when the input is just pre-filled from defaultValue (name is empty).
        !(selected === debouncedQuery && !!selectedTicker?.name),
      staleTime: 60000, // Cache results for 1 minute
      gcTime: 300000, // Keep in cache for 5 minutes (formerly cacheTime)
    });

    // Results are already sorted by backend (existing assets first, then by score)
    const sortedTickers = data;

    const clearSelection = useCallback(() => {
      setSelected("");
      setSelectedTicker(null);
      setSearchQuery("");
      setDebouncedQuery("");
      debouncedSearch.cancel();
      onClear?.();
    }, [debouncedSearch, onClear]);

    const handleClearClick = useCallback(
      (e: React.MouseEvent<HTMLSpanElement>) => {
        e.preventDefault();
        e.stopPropagation();
        clearSelection();
      },
      [clearSelection],
    );

    const handleClearMouseDown = useCallback((e: React.MouseEvent<HTMLSpanElement>) => {
      e.preventDefault();
      e.stopPropagation();
    }, []);

    // Handle popover open
    const handleOpenChange = useCallback(
      (newOpen: boolean) => {
        if (isControlled) {
          onOpenChange?.(newOpen);
        } else {
          setUncontrolledOpen(newOpen);
        }
        if (!newOpen) {
          debouncedSearch.cancel(); // Cancel pending searches when closing
        }
      },
      [debouncedSearch, isControlled, onOpenChange],
    );

    // Handle focus events
    const handleInputKeyDown = useCallback(
      (e: React.KeyboardEvent<HTMLInputElement>) => {
        if (e.key !== "Tab") return;
        setTabCloseDirection(e.shiftKey ? "prev" : "next");
        e.preventDefault();
        if (isControlled) {
          onOpenChange?.(false);
        } else {
          setUncontrolledOpen(false);
        }
      },
      [isControlled, onOpenChange],
    );

    const handleOpenChangeComplete = useCallback(
      (isOpen: boolean) => {
        if (isOpen || !tabCloseDirection) return;
        setTabCloseDirection(null);
        const trigger = triggerRef.current;
        if (!trigger) return;
        requestAnimationFrame(() => {
          focusRelativeTo(trigger, tabCloseDirection);
        });
      },
      [tabCloseDirection],
    );

    const triggerContent = (
      <>
        {selectedTicker ? (
          <div className="flex w-full min-w-0 items-center gap-2">
            <div className="flex min-w-0 flex-1 flex-col gap-0.5">
              {/* Row 1: Symbol + Name (left) — Clear (right) */}
              <div className="flex min-w-0 items-center gap-1.5">
                <span className="shrink-0 text-sm font-semibold tracking-tight">
                  {selectedTicker.symbol}
                </span>
                {selectedTicker.name && (
                  <span className="text-muted-foreground truncate text-sm">
                    {selectedTicker.name}
                  </span>
                )}
              </div>
              {/* Row 2: Exchange (left) — Price + Currency (right) */}
              <div className="flex items-center justify-between gap-2 text-xs">
                {selectedTicker.exchangeDisplay ? (
                  <span className="text-muted-foreground shrink-0 uppercase">
                    {selectedTicker.exchangeDisplay}
                  </span>
                ) : (
                  <span />
                )}
                <div className="flex shrink-0 items-center gap-1">
                  {quoteInfo?.isLoading ? (
                    <Skeleton className="h-3 w-12" />
                  ) : (
                    quoteInfo?.price != null && (
                      <span className="tabular-nums">
                        {amountFormatting.formatPrice(
                          quoteInfo.price,
                          quoteInfo.currency ?? "USD",
                          false,
                        )}
                      </span>
                    )
                  )}
                  {quoteInfo?.currency && !quoteInfo.isLoading && (
                    <span className="text-muted-foreground font-light">{quoteInfo.currency}</span>
                  )}
                </div>
              </div>
            </div>
            {onClear && (
              <span
                onMouseDown={handleClearMouseDown}
                onClick={handleClearClick}
                className="text-muted-foreground hover:text-foreground shrink-0 rounded-sm p-0.5"
              >
                <Icons.Close className="size-3.5" />
              </span>
            )}
          </div>
        ) : (
          <>
            <span className="text-muted-foreground">{resolvedPlaceholder}</span>
            <Icons.Search className="ms-2 h-4 w-4 shrink-0 opacity-50" />
          </>
        )}
      </>
    );
    const triggerButton = (
      <Button
        id={id}
        variant="field"
        role="combobox"
        className={cn(
          "min-h-input-height h-auto w-full justify-between px-3 py-2",
          open && "ring-ring ring-2",
          className,
        )}
        ref={composedTriggerRef}
        aria-expanded={open}
        aria-haspopup={isMobile ? "dialog" : "listbox"}
        aria-label={ariaLabel}
        data-testid={testId}
      >
        {triggerContent}
      </Button>
    );
    const commandContent = (
      <Command
        shouldFilter={false}
        className={cn(
          "border-none",
          fillsSheet &&
            "h-auto min-h-0 flex-auto rounded-none bg-transparent [&_[data-slot=command-input-wrapper]]:shrink-0 [&_[data-slot=command-list]]:max-h-none [&_[data-slot=command-list]]:min-h-0 [&_[data-slot=command-list]]:flex-auto",
        )}
      >
        <CommandInput
          ref={inputRef}
          autoFocus={autoFocusSearch}
          value={searchQuery}
          onValueChange={handleSearchChange}
          placeholder={t("common:search_symbol")}
          // In a sheet's screen, Tab stays in the screen: the form behind is inert.
          onKeyDown={inSheetNavigation ? undefined : handleInputKeyDown}
        />

        <SearchResults
          isLoading={isLoading}
          isError={isError}
          query={searchQuery}
          results={sortedTickers}
          selectedResult={selectedResult}
          onSelect={handleSelectResult}
          onCreateCustomAsset={handleCreateCustomAsset}
          hideCustomCreate={hideCustomCreate}
        />
      </Command>
    );

    return (
      <>
        {inSheetNavigation ? (
          // A phone form's sheet shows the search as a screen of that sheet.
          <>
            <SheetScreenTrigger
              render={triggerButton}
              open={open}
              onOpenChange={handleOpenChange}
            />
            <SheetScreen
              open={open}
              onOpenChange={handleOpenChange}
              title={t("common:component.select_symbol_title")}
              initialFocus={inputRef}
            >
              {commandContent}
            </SheetScreen>
          </>
        ) : isMobile ? (
          <Sheet
            open={open}
            onOpenChange={handleOpenChange}
            onOpenChangeComplete={handleOpenChangeComplete}
          >
            <SheetTrigger render={triggerButton} />
            <SheetContent
              side="bottom"
              className="mx-1 flex flex-col gap-0 overflow-hidden rounded-t-4xl p-0 [--overlay-max-height:85dvh]"
              initialFocus={inputRef}
              finalFocus={tabCloseDirection === null}
            >
              <SheetHeader className="shrink-0 border-b px-4 py-4 pe-16 text-start">
                <SheetTitle>{t("common:component.select_symbol_title")}</SheetTitle>
                <SheetDescription>
                  {t("common:component.search_symbol_description")}
                </SheetDescription>
              </SheetHeader>
              {commandContent}
            </SheetContent>
          </Sheet>
        ) : (
          <Popover
            open={open}
            onOpenChange={handleOpenChange}
            onOpenChangeComplete={handleOpenChangeComplete}
          >
            <PopoverTrigger render={triggerButton} />

            <PopoverContent
              side="bottom"
              align="start"
              className="h-auto w-(--anchor-width) min-w-70 p-0"
              initialFocus={autoFocusSearch ? inputRef : undefined}
              finalFocus={tabCloseDirection === null}
              onWheel={(e) => e.stopPropagation()}
            >
              {commandContent}
            </PopoverContent>
          </Popover>
        )}

        {/* Mounted only while open: import steps render a search on every row. */}
        {customAssetDialogOpen && (
          <CreateCustomAssetDialog
            open={customAssetDialogOpen}
            onOpenChange={setCustomAssetDialogOpen}
            onAssetCreated={handleCustomAssetCreated}
            defaultSymbol={searchQuery.trim()}
            defaultCurrency={defaultCurrency}
          />
        )}
      </>
    );
  },
);

TickerSearchInput.displayName = "TickerSearchInput";

export default TickerSearchInput;
