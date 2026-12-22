import { useTranslation } from "react-i18next";

import { cn } from "@/lib/utils";
import { Icons, useDateFormatting } from "@wealthfolio/ui";

/**
 * The period picked by dragging across a chart, with a button that goes back to the
 * interval buttons' period.
 */
export function SelectedRangeChip({
  from,
  to,
  onClear,
  className,
}: {
  /** First and last day, YYYY-MM-DD. */
  from: string;
  to: string;
  onClear: () => void;
  className?: string;
}) {
  const { t } = useTranslation();
  const dateFormatting = useDateFormatting();
  return (
    <span
      data-testid="selected-range-chip"
      className={cn(
        "bg-muted/80 text-foreground inline-flex items-center gap-1 rounded-full py-0.5 ps-2.5 pe-1 text-xs backdrop-blur",
        className,
      )}
    >
      {dateFormatting.formatCalendarDate(from.slice(0, 10))} –{" "}
      {dateFormatting.formatCalendarDate(to.slice(0, 10))}
      <button
        type="button"
        onClick={onClear}
        aria-label={t("common:clearSelectedPeriod")}
        className="text-muted-foreground hover:text-foreground hover:bg-background/60 rounded-full p-0.5"
      >
        <Icons.Close className="h-3 w-3" aria-hidden />
      </button>
    </span>
  );
}
