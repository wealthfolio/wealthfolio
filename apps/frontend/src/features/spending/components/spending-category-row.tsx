import { useId, useRef, useState, type MouseEvent, type ReactNode } from "react";
import { Link } from "react-router-dom";

import { useBalancePrivacy } from "@/hooks/use-balance-privacy";
import { cn } from "@/lib/utils";
import { Popover, PopoverContent, useAmountFormatting, useNumberFormatting } from "@wealthfolio/ui";

import "./spending-category-row.css";

interface SpendingCategoryRowProps {
  amount: number;
  currency: string;
  share: number;
  name: string;
  marker: ReactNode;
  action: { to: string } | { expanded: boolean; toggle: () => void };
  className?: string;
  nameClassName?: string;
  amountClassName?: string;
}

export function SpendingCategoryRow({
  amount,
  currency,
  share,
  name,
  marker,
  action,
  className,
  nameClassName,
  amountClassName,
}: SpendingCategoryRowProps) {
  const { formatAmount } = useAmountFormatting();
  const { formatPercent } = useNumberFormatting();
  const { isBalanceHidden } = useBalancePrivacy();
  const amountRef = useRef<HTMLSpanElement>(null);
  const descriptionId = useId();
  const [detailsOpen, setDetailsOpen] = useState(false);
  const formattedAmount = isBalanceHidden ? undefined : formatAmount(amount, currency);
  const showDetails = formattedAmount !== undefined && detailsOpen;

  function isAmountClipped() {
    const element = amountRef.current;
    return !isBalanceHidden && element !== null && element.scrollWidth > element.clientWidth;
  }

  function activateRow(event: MouseEvent) {
    // A tap on a clipped amount reveals it. The rest of the row keeps its usual action.
    if (isAmountClipped() && amountRef.current?.contains(event.target as Node)) {
      event.preventDefault();
      setDetailsOpen(true);
      return;
    }
    if ("toggle" in action) action.toggle();
  }

  const props = {
    className: cn(
      "spending-category-row hover:bg-muted/40 w-full rounded-md border border-transparent px-1 py-1 text-start transition-colors",
      className,
    ),
    "aria-describedby": showDetails ? descriptionId : undefined,
    onClick: activateRow,
    onFocus: () => setDetailsOpen(isAmountClipped()),
    onBlur: () => setDetailsOpen(false),
  };
  const cells = (
    <>
      {marker}
      <span
        className={cn("text-foreground/90 min-w-0 truncate text-xs font-medium", nameClassName)}
        title={name}
      >
        {name}
      </span>
      <span className="text-muted-foreground/70 text-2xs text-end whitespace-nowrap tabular-nums">
        {formatPercent(share / 100, { digits: 1 })}
      </span>
      <span
        ref={amountRef}
        className={cn(
          "spending-category-amount text-foreground min-w-0 truncate text-end text-xs font-semibold tabular-nums",
          amountClassName,
        )}
        title={formattedAmount}
      >
        {formattedAmount ?? "••••"}
      </span>
    </>
  );

  return (
    <Popover open={showDetails} onOpenChange={setDetailsOpen}>
      {"to" in action ? (
        <Link to={action.to} {...props}>
          {cells}
        </Link>
      ) : (
        <button type="button" aria-expanded={action.expanded} {...props}>
          {cells}
        </button>
      )}
      {showDetails && (
        <PopoverContent
          id={descriptionId}
          role="tooltip"
          anchor={amountRef}
          align="end"
          initialFocus={false}
          finalFocus={false}
          className="w-fit max-w-(--available-width) px-2 py-1 text-xs break-all"
        >
          {formattedAmount}
        </PopoverContent>
      )}
    </Popover>
  );
}
