import type { Virtualizer } from "@tanstack/react-virtual";
import { useRef, type MouseEvent, type ReactNode } from "react";

import { NEEDS_REVIEW_ROW_CLASS } from "@/components/needs-review";
import { useLongPress } from "@/hooks/use-long-press";
import { isRowBodyClick } from "@/lib/row-click";
import { cn } from "@/lib/utils";
import { Card } from "@wealthfolio/ui/components/ui/card";

/**
 * The cards a phone's activity list draws under its rows: one per day, or one
 * for the whole list when it has no day headings. The virtualizer positions rows
 * one by one, so a card is an empty surface from its first row to its last.
 */
export function PhoneListCards({
  virtualizer,
  items,
  scrollMargin,
}: {
  virtualizer: Virtualizer<HTMLElement, Element>;
  items: { kind: "header" | "row"; key: string }[];
  scrollMargin: number;
}) {
  const visible = virtualizer.getVirtualItems();
  const measured = virtualizer.measurementsCache;
  const cards: ReactNode[] = [];
  if (!visible.length) return null;

  let first = visible[0].index;
  while (first > 0 && items[first]?.kind === "row" && items[first - 1]?.kind === "row") first--;
  const lastVisible = visible[visible.length - 1].index;
  while (first <= lastVisible) {
    if (items[first]?.kind !== "row") {
      first++;
      continue;
    }
    let last = first;
    while (items[last + 1]?.kind === "row") last++;
    const start = measured[first]?.start;
    const end = measured[last]?.end;
    if (start !== undefined && end !== undefined) {
      cards.push(
        <Card
          key={items[first].key}
          aria-hidden="true"
          className="absolute start-0 w-full"
          style={{ top: start - scrollMargin, height: end - start }}
        />,
      );
    }
    first = last + 1;
  }
  return cards;
}

/**
 * The button of a phone row's actions menu, which a long press opens. On a phone
 * it shows only on keyboard focus, and is what a screen reader uses. Wider screens
 * have room for it, and a mouse, which nothing tells to right-click.
 */
export const PHONE_ROW_MENU_CLASS =
  "bg-background focus-visible:outline-ring pointer-events-none absolute end-2 top-1/2 flex size-7 -translate-y-1/2 items-center justify-center rounded-md opacity-0 focus-visible:opacity-100 focus-visible:outline-2 md:pointer-events-auto md:static md:-me-1 md:shrink-0 md:translate-y-0 md:bg-transparent md:opacity-100";

interface PhoneListRowProps {
  /** The first and last rows round the corners they share with their card. */
  isFirst: boolean;
  isLast: boolean;
  needsReview?: boolean;
  isSelected?: boolean;
  /** The row's actions menu is open. */
  isMenuOpen: boolean;
  onTap: () => void;
  /** Left out while a tap selects the row, so that a slow one still does. */
  onHold?: () => void;
  children: ReactNode;
}

/** A row of a phone's activity list: a tap opens it, holding it shows its actions. */
export function PhoneListRow({
  isFirst,
  isLast,
  needsReview,
  isSelected,
  isMenuOpen,
  onTap,
  onHold,
  children,
}: PhoneListRowProps) {
  const longPress = useLongPress(onHold);
  // The menu lets taps through to its button, which on a phone is part of the row.
  const menuWasOpen = useRef(false);
  return (
    <div
      data-slot="phone-list-row"
      data-state={isSelected ? "selected" : undefined}
      className={cn(
        "active:bg-muted/60 data-[state=selected]:bg-muted relative flex cursor-pointer items-center gap-2.5 px-3 py-2.5 transition-colors select-none [-webkit-touch-callout:none]",
        needsReview && NEEDS_REVIEW_ROW_CLASS,
        isMenuOpen && "bg-muted/60",
        isFirst && "rounded-t-(--card-radius)",
        isLast && "rounded-b-(--card-radius)",
      )}
      onPointerDownCapture={() => {
        menuWasOpen.current = isMenuOpen;
      }}
      onClick={(e: MouseEvent<HTMLElement>) => !menuWasOpen.current && isRowBodyClick(e) && onTap()}
      {...longPress}
    >
      {!isFirst && (
        <span aria-hidden="true" className="bg-border/60 absolute inset-x-3 top-0 h-px" />
      )}
      {children}
    </div>
  );
}
