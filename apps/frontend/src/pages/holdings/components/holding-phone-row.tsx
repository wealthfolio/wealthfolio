import type { ReactNode } from "react";

import { HoldingPerformancePercent } from "@/components/holding-performance-percent";
import { cn } from "@/lib/utils";
import { AmountDisplay } from "@wealthfolio/ui";

/** A row of a phone's holdings card, set on the link or button that opens the holding. */
export const HOLDING_PHONE_ROW_CLASS =
  "hover:bg-muted/50 focus-visible:ring-ring not-first:before:bg-border/60 relative flex w-full items-center gap-2.5 px-3 py-3.5 text-start transition-colors outline-none not-first:before:absolute not-first:before:inset-x-3 not-first:before:top-0 not-first:before:h-px focus-visible:ring-2 focus-visible:ring-inset";

/** What a phone row says about a holding: its value over its performance. */
export function HoldingPhoneRowContent({
  avatar,
  title,
  badge,
  subtitle,
  value,
  performance,
  footer,
}: {
  avatar: ReactNode;
  title: string;
  badge?: ReactNode;
  subtitle?: ReactNode;
  value: ReactNode;
  performance?: ReactNode;
  /** A third line, under the performance. */
  footer?: ReactNode;
}) {
  return (
    <>
      {avatar}
      {/* Each line shares its width by itself, so a long value never cuts the name. */}
      <div className="min-w-0 flex-1">
        <div className="flex items-center gap-2 text-sm">
          <div className="flex min-w-0 flex-1 items-center gap-1.5">
            <span dir="auto" className="truncate font-medium rtl:text-right">
              {title}
            </span>
            {badge}
          </div>
          <span className="shrink-0 font-medium tabular-nums">{value}</span>
        </div>
        <div className="mt-0.5 flex items-center gap-2 text-xs">
          <span dir="auto" className="text-muted-foreground min-w-0 flex-1 truncate rtl:text-right">
            {subtitle}
          </span>
          {performance}
        </div>
        {footer && <div className="mt-0.5 text-end text-xs">{footer}</div>}
      </div>
    </>
  );
}

/** A gain or loss, as an amount and a percentage. */
export function HoldingPhonePerformance({
  amount,
  percent,
  currency,
  isHidden,
  ...props
}: {
  amount: number | null | undefined;
  percent: number | null | undefined;
  currency: string;
  isHidden: boolean;
} & React.HTMLAttributes<HTMLDivElement>) {
  return (
    <div {...props} className="flex shrink-0 items-center gap-2 tabular-nums">
      <SignedAmount value={amount} currency={currency} isHidden={isHidden} />
      <HoldingPerformancePercent value={percent} className="text-xs" />
    </div>
  );
}

/** A gain or loss with its sign, as the percentage beside it has one. */
export function SignedAmount({
  value,
  currency,
  isHidden,
}: {
  value: number | null | undefined;
  currency: string;
  isHidden: boolean;
}) {
  const isGain = value != null && value > 0;
  return (
    // In a right-to-left page the sign stays in front of its amount.
    <bdi className={cn(isGain && "text-gain")}>
      {isGain && !isHidden && "+"}
      <AmountDisplay value={value} currency={currency} isHidden={isHidden} colorFormat={!!value} />
    </bdi>
  );
}
