import { yearLabel } from "@/features/spending/lib/year-period";
import { useDateFormatting } from "@wealthfolio/ui";
import type { IncomeBar } from "./income-bars";

/** A bar's month or year, in the formatting region. */
export function useIncomeBarLabel() {
  const formatting = useDateFormatting();
  return (bar: Pick<IncomeBar, "year" | "month">, style: "axis" | "short" | "long") =>
    bar.month === undefined
      ? yearLabel(bar.year, formatting)
      : formatting.formatCalendarDate(
          { year: bar.year, month: bar.month, day: 1 },
          style === "axis"
            ? { calendar: "gregory", month: "narrow" }
            : style === "short"
              ? { calendar: "gregory", month: "short" }
              : { calendar: "gregory", month: "long", year: "numeric" },
        );
}
