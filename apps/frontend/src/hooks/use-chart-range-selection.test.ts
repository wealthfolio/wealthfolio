// @vitest-environment jsdom
import { act, renderHook } from "@testing-library/react";
import type { MouseHandlerDataParam } from "recharts/types/synchronisation/types";
import { describe, expect, it, vi } from "vitest";

import { useChartRangeSelection } from "./use-chart-range-selection";

const at = (index: number) => ({ activeTooltipIndex: String(index) }) as MouseHandlerDataParam;

describe("useChartRangeSelection", () => {
  it("selects the span dragged across, in order, and skips the click that ends it", () => {
    const onSelect = vi.fn();
    const { result } = renderHook(() => useChartRangeSelection(onSelect));

    act(() => result.current.handlers.onMouseDown(at(7)));
    act(() => result.current.handlers.onMouseMove(at(3)));
    expect(result.current.selection).toEqual({ start: 3, end: 7 });

    act(() => result.current.handlers.onMouseUp());
    expect(onSelect).toHaveBeenCalledWith(3, 7);
    expect(result.current.selection).toBeNull();
    expect(result.current.consumeDrag()).toBe(true);
    expect(result.current.consumeDrag()).toBe(false);
  });

  it("leaves a plain click to the chart", () => {
    const onSelect = vi.fn();
    const { result } = renderHook(() => useChartRangeSelection(onSelect));

    act(() => result.current.handlers.onMouseDown(at(4)));
    act(() => result.current.handlers.onMouseUp());

    expect(onSelect).not.toHaveBeenCalled();
    expect(result.current.consumeDrag()).toBe(false);
  });

  it("keeps the span reached when the pointer leaves the chart", () => {
    const onSelect = vi.fn();
    const { result } = renderHook(() => useChartRangeSelection(onSelect));

    act(() => result.current.handlers.onMouseDown(at(1)));
    act(() => result.current.handlers.onMouseMove(at(5)));
    act(() => result.current.handlers.onMouseLeave());

    expect(onSelect).toHaveBeenCalledWith(1, 5);
  });

  it("does nothing without a handler", () => {
    const { result } = renderHook(() => useChartRangeSelection());

    act(() => result.current.handlers.onMouseDown(at(1)));
    act(() => result.current.handlers.onMouseMove(at(5)));

    expect(result.current.enabled).toBe(false);
    expect(result.current.selection).toBeNull();
  });
});
