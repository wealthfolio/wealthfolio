import { useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import {
  Icons,
  Input,
  Popover,
  PopoverContent,
  PopoverTrigger,
  useDirection,
} from "@wealthfolio/ui";

import { cn } from "@/lib/utils";
import { CATEGORY_ICON_NAMES } from "../lib/category-icons";
import { CategoryIcon } from "./category-chips";

interface IconPickerProps {
  value: string | null | undefined;
  onChange: (icon: string | null) => void;
  /** Tint color for the selected icon preview (matches category color). */
  accent?: string | null;
  /** Compact icon-only trigger (square button) instead of the full labeled row. */
  compact?: boolean;
}

/** Icons per grid row; must match `grid-cols-8` below. */
const COLUMNS = 8;

export function IconPicker({ value, onChange, accent, compact = false }: IconPickerProps) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  // The icon that holds the grid's single Tab stop. Until focus enters the grid
  // or the user searches, the selected icon (or the first one) holds it.
  const [focusedIndex, setFocusedIndex] = useState<number | null>(null);
  const gridRef = useRef<HTMLDivElement>(null);
  const direction = useDirection();

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return CATEGORY_ICON_NAMES;
    return CATEGORY_ICON_NAMES.filter((name) => name.toLowerCase().includes(q));
  }, [query]);

  const selectedIndex = value ? filtered.indexOf(value) : -1;
  const tabStop = focusedIndex ?? Math.max(selectedIndex, 0);
  const steps: Record<string, number> = {
    ArrowRight: direction === "rtl" ? -1 : 1,
    ArrowLeft: direction === "rtl" ? 1 : -1,
    ArrowDown: COLUMNS,
    ArrowUp: -COLUMNS,
  };

  // An index past either end matches no icon, so focus stays put.
  const focusIcon = (index: number) => {
    gridRef.current?.querySelector<HTMLButtonElement>(`[data-icon-index="${index}"]`)?.focus();
  };

  return (
    <Popover
      open={open}
      onOpenChange={(nextOpen) => {
        setOpen(nextOpen);
        setFocusedIndex(null);
      }}
    >
      <PopoverTrigger
        render={
          compact ? (
            <button
              type="button"
              className="border-input bg-background hover:bg-muted/40 ring-offset-background focus-visible:ring-ring flex h-8 w-9 items-center justify-center rounded-md border transition-colors focus-visible:ring-2 focus-visible:ring-offset-2 focus-visible:outline-none"
              style={accent ? { color: accent } : undefined}
              aria-label={
                value
                  ? t("spending:category.iconLabel", { name: value })
                  : t("spending:category.chooseIcon")
              }
            >
              <CategoryIcon icon={value ?? null} className="h-4 w-4" />
            </button>
          ) : (
            <button
              type="button"
              className="border-input bg-background hover:bg-muted/40 ring-offset-background focus-visible:ring-ring flex h-10 w-full items-center gap-2 rounded-md border px-3 text-sm transition-colors focus-visible:ring-2 focus-visible:ring-offset-2 focus-visible:outline-none"
            >
              <CategoryIcon icon={value ?? null} className="h-4 w-4 shrink-0" />
              <span
                className={cn(
                  "flex-1 truncate text-start",
                  value ? "text-foreground" : "text-muted-foreground/70",
                )}
              >
                {value ?? t("spending:category.chooseIcon")}
              </span>
              <Icons.ChevronDown className="text-muted-foreground/60 h-3.5 w-3.5 shrink-0" />
            </button>
          )
        }
      />
      <PopoverContent className="w-72 p-3" align="start">
        <div className="space-y-3">
          <Input
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              // A search means a new pick, so start at the first match.
              setFocusedIndex(0);
            }}
            placeholder={t("spending:category.searchIcons")}
            className="h-8 text-xs"
            autoFocus
          />
          <div
            ref={gridRef}
            role="group"
            aria-label={t("spending:category.chooseIcon")}
            className="grid max-h-64 grid-cols-8 gap-1 overflow-y-auto pe-1"
          >
            {filtered.map((name, index) => {
              const isActive = name === value;
              return (
                <button
                  key={name}
                  type="button"
                  data-icon-index={index}
                  tabIndex={index === tabStop ? 0 : -1}
                  onFocus={() => setFocusedIndex(index)}
                  onKeyDown={(event) => {
                    const step = steps[event.key];
                    if (!step) return;
                    event.preventDefault();
                    focusIcon(index + step);
                  }}
                  onClick={() => {
                    // Choosing the selected icon keeps it; "Clear icon" removes it.
                    if (!isActive) onChange(name);
                    setOpen(false);
                  }}
                  className={cn(
                    "hover:bg-muted focus-visible:bg-muted focus-visible:outline-ring flex h-8 w-8 items-center justify-center rounded-md transition-colors focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-solid",
                    isActive && "bg-muted ring-foreground/40 ring-1 ring-inset",
                  )}
                  title={name}
                  style={isActive && accent ? { color: accent } : undefined}
                >
                  <CategoryIcon icon={name} className="h-4 w-4" />
                </button>
              );
            })}
            {filtered.length === 0 && (
              <div className="text-muted-foreground col-span-8 py-4 text-center text-xs">
                {t("spending:category.noIconsMatch", { query })}
              </div>
            )}
          </div>
          {value && (
            <button
              type="button"
              onClick={() => {
                onChange(null);
                setOpen(false);
              }}
              className="text-muted-foreground hover:text-foreground text-xs underline-offset-4 hover:underline"
            >
              {t("spending:category.clearIcon")}
            </button>
          )}
        </div>
      </PopoverContent>
    </Popover>
  );
}
