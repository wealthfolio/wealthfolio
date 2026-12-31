import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { cloneElement, type ReactElement } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

// jsdom has no layout, so give the real chart a fixed size instead of
// ResponsiveContainer's measured one.
vi.mock("recharts", async (importOriginal) => ({
  ...(await importOriginal<typeof import("recharts")>()),
  ResponsiveContainer: ({ children }: { children: ReactElement<Record<string, unknown>> }) =>
    cloneElement(children, { width: 800, height: 300 }),
}));
vi.mock("@/hooks", () => ({ useHapticFeedback: () => ({ triggerHaptic: vi.fn() }) }));
vi.mock("@/hooks/use-balance-privacy", () => ({
  useBalancePrivacy: () => ({ isBalanceHidden: false }),
}));

import type { NetWorthHistoryPoint } from "@/lib/types";
import { NetWorthChart } from "./net-worth-chart";

const point = (date: string, netWorth: number, valueStatus = "complete") =>
  ({
    date,
    netWorth,
    totalAssets: netWorth,
    totalLiabilities: 0,
    currency: "USD",
    valueStatus,
  }) as unknown as NetWorthHistoryPoint;

const data = [
  point("2026-09-01", 100),
  point("2026-09-02", 150),
  point("2026-09-03", 0, "unavailable"),
  point("2026-09-04", 200),
];

describe("NetWorthChart day selection", () => {
  const onSelectDate = vi.fn();
  beforeEach(() => {
    onSelectDate.mockReset();
  });

  const chart = () => {
    const { container } = render(<NetWorthChart data={data} onSelectDate={onSelectDate} />);
    return container.querySelector<SVGElement>("svg.recharts-surface")!;
  };

  it("picks the day the arrow keys moved to with Enter", async () => {
    const surface = chart();
    expect(surface).toHaveAttribute("tabindex", "0");
    fireEvent.focus(surface);
    fireEvent.keyDown(surface, { key: "ArrowRight" });
    await waitFor(() => expect(screen.getByText(/150/)).toBeInTheDocument());

    fireEvent.keyDown(surface, { key: "Enter" });
    expect(onSelectDate).toHaveBeenCalledExactlyOnceWith("2026-09-02");
    // Enter picks the day without hiding its tooltip.
    expect(screen.getByText(/150/)).toBeInTheDocument();
  });

  it("does not pick a day whose value is unavailable, or any day before one is focused", async () => {
    const surface = chart();
    fireEvent.keyDown(surface, { key: "Enter" });
    fireEvent.focus(surface);
    fireEvent.keyDown(surface, { key: "ArrowRight" });
    fireEvent.keyDown(surface, { key: "ArrowRight" });
    await waitFor(() => expect(screen.queryByText(/150/)).not.toBeInTheDocument());
    fireEvent.keyDown(surface, { key: "Enter" });
    expect(onSelectDate).not.toHaveBeenCalled();
  });

  it("picks the day under the pointer when a click follows a move at once", () => {
    const surface = chart();
    const wrapper = surface.closest<HTMLElement>(".recharts-wrapper")!;
    vi.spyOn(wrapper, "getBoundingClientRect").mockReturnValue({
      ...new DOMRect(0, 0, 800, 300),
      left: 0,
      top: 0,
      width: 800,
      height: 300,
    });
    Object.defineProperty(wrapper, "offsetWidth", { value: 800 });
    Object.defineProperty(wrapper, "offsetHeight", { value: 300 });
    fireEvent.mouseMove(wrapper, { clientX: 2, clientY: 100 });
    fireEvent.mouseMove(wrapper, { clientX: 798, clientY: 100 });
    fireEvent.click(wrapper, { clientX: 798, clientY: 100 });
    expect(onSelectDate).toHaveBeenCalledExactlyOnceWith("2026-09-04");
  });
});
