import type { ReactNode } from "react";
import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { HistoryChart } from "./history-chart";

vi.mock("@/hooks/use-balance-privacy", () => ({
  useBalancePrivacy: () => ({ isBalanceHidden: false }),
}));
vi.mock("@/hooks/use-chart-scrub-haptic", () => ({
  useChartScrubHaptic: () => ({ tick: vi.fn(), reset: vi.fn() }),
}));
vi.mock("@/hooks/use-platform", () => ({
  useIsMobileViewport: () => false,
  useViewportBelow: () => false,
}));
vi.mock("@wealthfolio/ui/components/ui/chart", () => ({
  ChartContainer: ({ children }: { children: ReactNode }) => <div>{children}</div>,
}));
vi.mock("recharts", () => ({
  AreaChart: ({ data, children }: { data: unknown; children: ReactNode }) => (
    <div>
      <output data-testid="points">{JSON.stringify(data)}</output>
      {children}
    </div>
  ),
  Area: ({
    connectNulls,
    dataKey,
    type,
    strokeOpacity,
  }: {
    connectNulls: boolean;
    dataKey: string;
    type: string;
    strokeOpacity?: number;
  }) => (
    <output data-testid={dataKey} data-type={type} data-opacity={strokeOpacity}>
      {String(connectNulls)}
    </output>
  ),
  YAxis: ({ domain }: { domain: number[] }) => (
    <output data-testid="domain">{JSON.stringify(domain)}</output>
  ),
  XAxis: () => null,
  ReferenceDot: () => null,
  ReferenceLine: ({ y }: { y: number }) => <output data-testid="guide">{y}</output>,
  Tooltip: () => null,
}));

describe("HistoryChart incomplete values", () => {
  it("keeps known segments, gaps unknown dates and excludes unknown subtotals from scaling", () => {
    render(
      <HistoryChart
        data={[
          { date: "2026-01-01", totalValue: 100, netContribution: 50, currency: "AED" },
          {
            date: "2026-01-02",
            totalValue: 999999999,
            netContribution: 999999999,
            currency: "AED",
            isUnavailable: true,
          },
          { date: "2026-01-03", totalValue: 150, netContribution: 75, currency: "AED" },
        ]}
      />,
    );
    const points = JSON.parse(screen.getByTestId("points").textContent ?? "[]");
    expect(points).toEqual([
      expect.objectContaining({ date: "2026-01-01", totalValue: 100 }),
      expect.objectContaining({ date: "2026-01-02", totalValue: null, netContribution: null }),
      expect.objectContaining({ date: "2026-01-03", totalValue: 150 }),
    ]);
    expect(screen.getByTestId("totalValue")).toHaveTextContent("false");
    const domain: number[] = JSON.parse(screen.getByTestId("domain").textContent ?? "[]");
    expect(Math.max(...domain)).toBeLessThan(1000);
  });
});

describe("HistoryChart break-even guide", () => {
  const points = [
    { date: "2026-01-01", totalValue: 100, netContribution: 99, currency: "USD", breakEven: 100 },
    { date: "2026-01-02", totalValue: 115, netContribution: 119, currency: "USD", breakEven: 120 },
  ];

  it("shows one stepped guide before hover and suppresses the legacy contribution overlay", () => {
    render(<HistoryChart data={points} showBreakEven scaleMode="fit-visible" />);
    const line = screen.getByTestId("breakEven");
    expect(line).toHaveAttribute("data-type", "stepAfter");
    expect(Number(line.dataset.opacity)).toBeGreaterThan(0);
    expect(line).toHaveTextContent("false");
    expect(screen.queryByTestId("netContribution")).toBeNull();
    expect(screen.queryByTestId("guide")).toBeNull();
  });

  it("draws the break-even level even for the first intraday dot", () => {
    render(<HistoryChart data={[points[1]]} showBreakEven scaleMode="fit-visible" />);
    expect(screen.getByTestId("guide")).toHaveTextContent("120");
    expect(screen.queryByTestId("breakEven")).toBeNull();
  });
});
