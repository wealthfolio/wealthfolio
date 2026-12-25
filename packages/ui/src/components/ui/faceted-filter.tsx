import { defaultFilter } from "cmdk";
import * as React from "react";
import { Badge } from "./badge";
import { Button } from "./button";
import { Command, CommandGroup, CommandInput, CommandItem, CommandList, CommandSeparator } from "./command";
import { Popover, PopoverContent, PopoverTrigger } from "./popover";
import { Separator } from "./separator";
import { Icons } from "./icons";
import { cn } from "../../lib/utils";
import { useTranslation } from "react-i18next";

export interface FacetedFilterProps {
  title?: string;
  contentClassName?: string;
  options: {
    label: string;
    value: string;
    /** Shorter text for the button, when the label is long. */
    badgeLabel?: string;
    count?: number;
    icon?: React.ComponentType<{ className?: string }>;
  }[];
  selectedValues: Set<string>;
  onFilterChange: (values: Set<string>) => void;
}

export function FacetedFilter({
  title,
  contentClassName,
  options,
  selectedValues,
  onFilterChange,
}: FacetedFilterProps) {
  const { t } = useTranslation();
  return (
    <Popover>
      <PopoverTrigger
        render={
          <Button
            variant="outline"
            size="sm"
            className={cn(
              'hover:bg-muted/80" bg-secondary/30 h-8 gap-1.5 rounded-md border-[1.5px] border-none px-3 py-1 text-sm font-medium',
              selectedValues?.size > 0 ? "bg-muted/40" : "shadow-inner-xs bg-muted/90",
            )}
          />
        }
      >
        <Icons.PlusCircle className="me-2 h-4 w-4 shrink-0" />
        {title}
        {selectedValues?.size > 0 && (
          <>
            <Separator orientation="vertical" className="mx-2 h-4 shrink-0" />
            <Badge variant="secondary" className="shrink-0 rounded-sm px-1 font-normal lg:hidden">
              {selectedValues.size}
            </Badge>
            <div className="hidden space-x-1 lg:flex">
              {selectedValues.size > 2 ? (
                <Badge variant="secondary" className="text-foreground rounded-sm px-1 font-normal">
                  {t("ui:faceted.selected", "{{count}} selected", { count: selectedValues.size })}
                </Badge>
              ) : (
                options
                  .filter((option) => selectedValues.has(option.value))
                  .map((option) => (
                    <Badge
                      variant="secondary"
                      key={option.value}
                      className="text-foreground rounded-sm px-1 font-normal"
                    >
                      {option.badgeLabel ?? option.label}
                    </Badge>
                  ))
              )}
            </div>
          </>
        )}
      </PopoverTrigger>
      <PopoverContent className={cn("w-50 p-0", contentClassName)} align="start">
        <FacetedFilterMenu
          title={title}
          options={options}
          selectedValues={selectedValues}
          onFilterChange={onFilterChange}
        />
      </PopoverContent>
    </Popover>
  );
}

/**
 * Options matching the search, best match first; equal matches keep their order.
 * cmdk's own sort skips items that were hidden by the previous search, so
 * replacing one search with another could leave a weak match on top.
 */
function searchOptions(options: FacetedFilterProps["options"], search: string) {
  if (!search.trim()) return options;
  return options
    .map((option) => ({ option, score: defaultFilter(option.label, search) }))
    .filter(({ score }) => score > 0)
    .sort((a, b) => b.score - a.score)
    .map(({ option }) => option);
}

function FacetedFilterMenu({
  title,
  options,
  selectedValues,
  onFilterChange,
}: Omit<FacetedFilterProps, "contentClassName">) {
  const { t } = useTranslation();
  const [search, setSearch] = React.useState("");
  const matches = React.useMemo(() => searchOptions(options, search), [options, search]);

  return (
    <Command shouldFilter={false}>
      <CommandInput placeholder={title} value={search} onValueChange={setSearch} />
      <CommandList>
        {matches.length === 0 && (
          <div className="py-6 text-center text-sm">{t("ui:faceted.noResults", "No results found.")}</div>
        )}
        <CommandGroup>
          {matches.map((option) => {
            const isSelected = selectedValues.has(option.value);
            return (
              <CommandItem
                key={option.value}
                // The label may not be unique; the value is.
                value={option.value}
                onSelect={() => {
                  const newSelectedValues = new Set(selectedValues);
                  if (isSelected) {
                    newSelectedValues.delete(option.value);
                  } else {
                    newSelectedValues.add(option.value);
                  }
                  onFilterChange(newSelectedValues);
                }}
              >
                <div
                  className={cn(
                    "border-primary me-2 flex h-4 w-4 shrink-0 items-center justify-center rounded-sm border",
                    isSelected ? "bg-primary text-primary-foreground" : "opacity-50 [&_svg]:invisible",
                  )}
                >
                  <Icons.Check className={cn("h-4 w-4")} />
                </div>
                {option.icon && <option.icon className="text-muted-foreground me-2 h-4 w-4 shrink-0" />}
                <span dir="auto" className="min-w-0 truncate rtl:text-right">
                  {option.label}
                </span>
                {option.count !== undefined && (
                  <span className="text-muted-foreground ms-auto shrink-0 text-xs">{option.count}</span>
                )}
              </CommandItem>
            );
          })}
        </CommandGroup>
        {selectedValues.size > 0 && !search && (
          <>
            <CommandSeparator />
            <CommandGroup>
              <CommandItem
                onSelect={() => onFilterChange(new Set())}
                className="text-destructive hover:bg-destructive-subtle hover:text-destructive-subtle-foreground justify-center text-center text-sm"
              >
                {t("ui:faceted.clearFilters", "Clear filters")}
              </CommandItem>
            </CommandGroup>
          </>
        )}
      </CommandList>
    </Command>
  );
}
