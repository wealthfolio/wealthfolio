import { useRef, useState } from "react";
import type { MouseHandlerDataParam } from "recharts/types/synchronisation/types";

export interface ChartRangeSelection {
  /** First and last data index of the span being dragged, in order. */
  start: number;
  end: number;
}

/**
 * The data index under the pointer, or null when there is none. Recharts reports a null
 * index over the chart margins, which `Number()` would turn into 0, the first point.
 */
export function chartPointIndex(
  state: Pick<MouseHandlerDataParam, "activeTooltipIndex"> | null | undefined,
): number | null {
  const raw = state?.activeTooltipIndex;
  if (raw === null || raw === undefined || raw === "") return null;
  const index = Number(raw);
  return Number.isInteger(index) && index >= 0 ? index : null;
}

/**
 * Click and hold on a chart, drag across it and let go to select the span between the two
 * points. Spread `handlers` onto the Recharts chart, draw `selection` (a ReferenceArea) while
 * dragging, and ignore the chart's `onClick` when `consumeDrag()` says it ended a drag.
 * Without `onSelect` the chart behaves as before.
 */
export function useChartRangeSelection(onSelect?: (start: number, end: number) => void) {
  const [drag, setDrag] = useState<ChartRangeSelection | null>(null);
  // Set when a drag ends, so the click the browser fires after the mouse-up is not taken
  // for a click on a single point.
  const endedDragRef = useRef(false);

  const finish = () => {
    if (!drag) return;
    setDrag(null);
    if (drag.start === drag.end) return;
    endedDragRef.current = true;
    onSelect?.(Math.min(drag.start, drag.end), Math.max(drag.start, drag.end));
  };

  const selection =
    drag && drag.start !== drag.end
      ? { start: Math.min(drag.start, drag.end), end: Math.max(drag.start, drag.end) }
      : null;

  return {
    selection,
    enabled: !!onSelect,
    handlers: {
      onMouseDown: (state: MouseHandlerDataParam) => {
        endedDragRef.current = false;
        if (!onSelect) return;
        const index = chartPointIndex(state);
        if (index !== null) setDrag({ start: index, end: index });
      },
      onMouseMove: (state: MouseHandlerDataParam) => {
        if (!drag) return;
        const index = chartPointIndex(state);
        if (index !== null && index !== drag.end) setDrag({ start: drag.start, end: index });
      },
      onMouseUp: finish,
      // Leaving the chart mid-drag keeps the span reached so far.
      onMouseLeave: finish,
    },
    /** True once after a drag ended, for the click that follows it. */
    consumeDrag: () => {
      const ended = endedDragRef.current;
      endedDragRef.current = false;
      return ended;
    },
  };
}
