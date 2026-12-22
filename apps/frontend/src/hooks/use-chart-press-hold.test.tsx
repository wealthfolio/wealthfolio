import { act, fireEvent, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { isChartHeld, useChartPressHold } from "./use-chart-press-hold";

const onChartMove = vi.fn();
const onChartLeave = vi.fn();
const onPageMove = vi.fn();
const onPageCancel = vi.fn();

function Page({ tooltip = true }: { tooltip?: boolean }) {
  useChartPressHold();
  return (
    <div onTouchMove={onPageMove} onTouchCancel={onPageCancel}>
      <div>
        <div className="recharts-wrapper" onTouchMove={onChartMove} onMouseLeave={onChartLeave}>
          <p>plot</p>
          {tooltip ? <div className="recharts-tooltip-wrapper" /> : null}
        </div>
      </div>
    </div>
  );
}

const at = (clientX: number, clientY = 100) => ({ touches: [{ clientX, clientY }] });

describe("touching a chart", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.clearAllMocks();
  });
  afterEach(() => vi.useRealTimers());

  it("leaves a swipe or a scroll to the page, however long it lasts", () => {
    const plot = render(<Page />).getByText("plot");
    fireEvent.touchStart(plot, at(200));
    const moveAllowed = fireEvent.touchMove(plot, at(170));
    act(() => vi.advanceTimersByTime(1000));
    fireEvent.touchMove(plot, at(100));

    expect(onChartMove).not.toHaveBeenCalled();
    expect(onPageMove).toHaveBeenCalledTimes(2);
    expect(moveAllowed).toBe(true);
    expect(isChartHeld()).toBe(false);
  });

  it("scrubs after a hold, keeps the page still, and closes the tooltip on release", () => {
    const plot = render(<Page />).getByText("plot");
    fireEvent.touchStart(plot, at(200));
    fireEvent.touchMove(plot, at(204));
    expect(onChartMove).not.toHaveBeenCalled();

    act(() => vi.advanceTimersByTime(300));
    expect(isChartHeld()).toBe(true);
    // The page lets go of the touch, and the tooltip shows before the finger moves.
    expect(onPageCancel).toHaveBeenCalledTimes(1);
    expect(onChartMove).toHaveBeenCalledTimes(1);

    const scrollAllowed = fireEvent.touchMove(plot, at(120));
    expect(onChartMove).toHaveBeenCalledTimes(2);
    expect(scrollAllowed).toBe(false);

    fireEvent.touchEnd(plot);
    act(() => vi.advanceTimersByTime(50));
    expect(isChartHeld()).toBe(false);
    expect(onChartLeave).toHaveBeenCalledTimes(1);
  });

  it("leaves a tap to the chart", () => {
    const plot = render(<Page />).getByText("plot");
    fireEvent.touchStart(plot, at(200));
    fireEvent.touchEnd(plot);
    act(() => vi.advanceTimersByTime(1000));

    expect(onChartMove).not.toHaveBeenCalled();
    expect(onChartLeave).not.toHaveBeenCalled();
  });

  it("never holds a chart that has no tooltip", () => {
    const plot = render(<Page tooltip={false} />).getByText("plot");
    fireEvent.touchStart(plot, at(200));
    act(() => vi.advanceTimersByTime(1000));

    expect(isChartHeld()).toBe(false);
  });
});
