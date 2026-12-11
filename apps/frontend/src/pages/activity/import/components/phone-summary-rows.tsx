import { FormRowGroup, useNumberFormatting } from "@wealthfolio/ui";
import { cn } from "@/lib/utils";
import type { ReactNode } from "react";

/** Formats a count for a phone summary, with the locale's digit grouping. */
function useFormatCount() {
  const numbers = useNumberFormatting();
  return (value: number) => numbers.formatDecimal(value, { maximumFractionDigits: 0 });
}

/** The lead of a phone summary: one large number and what it counts. */
export function PhoneSummaryLead({
  value,
  label,
  detail,
}: {
  value: number;
  label: ReactNode;
  detail?: ReactNode;
}) {
  const formatCount = useFormatCount();
  return (
    <div className="py-2 text-center" data-testid="phone-summary-lead">
      <p className="text-display tabular-nums">{formatCount(value)}</p>
      <p className="text-muted-foreground mt-1">{label}</p>
      {detail && <p className="text-muted-foreground mt-0.5 text-sm">{detail}</p>}
    </div>
  );
}

/** A titled card of stacked rows, in place of tiles that clip on a phone. */
export function PhoneSummaryGroup({
  title,
  total,
  children,
}: {
  title?: ReactNode;
  /** Shown at the heading's end, such as the rows' sum. */
  total?: number;
  children: ReactNode;
}) {
  const formatCount = useFormatCount();
  return (
    <section className="flex flex-col gap-1.5">
      {title && (
        <div className="text-muted-foreground flex items-center justify-between gap-2 px-4 text-xs font-medium tracking-wide uppercase">
          <h3>{title}</h3>
          {total !== undefined && <span className="tabular-nums">{formatCount(total)}</span>}
        </div>
      )}
      <FormRowGroup>{children}</FormRowGroup>
    </section>
  );
}

/** One row of a PhoneSummaryGroup: what is counted at the start, the count at the end. */
export function PhoneSummaryRow({
  icon,
  label,
  value,
  valueClassName = "text-muted-foreground",
}: {
  icon?: ReactNode;
  label: ReactNode;
  value: number | string;
  valueClassName?: string;
}) {
  const formatCount = useFormatCount();
  return (
    <div className="flex min-h-12 items-center gap-3 px-4 py-2.5">
      {icon}
      <span className="min-w-0 flex-1 truncate">{label}</span>
      <span className={cn("shrink-0 tabular-nums", valueClassName)}>
        {typeof value === "number" ? formatCount(value) : value}
      </span>
    </div>
  );
}
