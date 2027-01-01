import { render, screen } from "@/test/render";
import type { ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import { PerformanceChart } from "./performance-chart";

vi.mock("@/hooks/use-chart-scrub-haptic", () => ({
  useChartScrubHaptic: () => ({ tick: vi.fn(), reset: vi.fn() }),
}));
vi.mock("@wealthfolio/ui/components/ui/chart", () => ({
  ChartContainer: ({ children }: { children: ReactNode }) => <div>{children}</div>,
  ChartTooltip: ({ content }: { content: (props: unknown) => ReactNode }) => (
    <div data-testid="tooltip">
      {content({
        active: true,
        payload: [
          { dataKey: "account", value: 1234.5 },
          { dataKey: "overdrawn", value: -20 },
        ],
        label: "2026-01-02",
      })}
    </div>
  ),
}));
vi.mock("recharts", () => ({
  ResponsiveContainer: ({ children }: { children: ReactNode }) => <div>{children}</div>,
  ComposedChart: ({ children }: { children: ReactNode }) => <div>{children}</div>,
  Area: ({ label }: { label: (props: unknown) => ReactNode }) => (
    <svg data-testid="end-label">{label({ x: 0, y: 0, index: 1, value: 1234.5 })}</svg>
  ),
  YAxis: ({ ticks, tickFormatter }: { ticks: number[]; tickFormatter: (v: number) => string }) => (
    <output data-testid="ticks">{ticks.map(tickFormatter).join(" ")}</output>
  ),
  CartesianGrid: () => null,
  Line: () => null,
  ReferenceLine: () => null,
  XAxis: () => null,
}));

function chartData(endValue: number) {
  return [
    {
      id: "account",
      name: "Account",
      returns: [
        { date: "2026-01-01", value: 0 },
        { date: "2026-01-02", value: endValue },
      ],
    },
    { id: "overdrawn", name: "Overdrawn", returns: [{ date: "2026-01-02", value: 0 }] },
  ];
}

describe("PerformanceChart amounts", () => {
  it("reads values as percentages unless it is given a currency", () => {
    render(<PerformanceChart data={chartData(0.2)} />);

    expect(screen.getByTestId("ticks")).toHaveTextContent("0% 5% 10% 15% 20%");
  });

  it("shows amounts on the axis, in the tooltip and at the line's end", () => {
    render(
      <PerformanceChart data={chartData(50_000)} amounts={{ currency: "USD", isHidden: false }} />,
    );

    expect(screen.getByTestId("ticks")).toHaveTextContent("$0 $10K $20K $30K $40K $50K");
    expect(screen.getByTestId("end-label")).toHaveTextContent("$1,234.50");
    // A balance isn't coloured as a gain; one below zero still stands out.
    expect(screen.getByText("$1,234.50", { selector: "span" })).toHaveClass("text-foreground");
    expect(screen.getByText("-$20.00")).toHaveClass("text-loss");
  });

  it("keeps small axis amounts exact instead of rounding them to 1.3K", () => {
    render(
      <PerformanceChart data={chartData(1_250)} amounts={{ currency: "USD", isHidden: false }} />,
    );

    expect(screen.getByTestId("ticks")).toHaveTextContent("$0 $250 $500 $750 $1,000 $1,250");
  });

  it.each([
    [0.2, "$0.00 $0.05 $0.10 $0.15 $0.20"],
    [2.5, "$0.00 $0.50 $1.00 $1.50 $2.00 $2.50"],
    [5, "$0 $1 $2 $3 $4 $5"],
  ])("shows cents only when the axis steps need them (up to %s)", (endValue, ticks) => {
    render(
      <PerformanceChart
        data={chartData(endValue)}
        amounts={{ currency: "USD", isHidden: false }}
      />,
    );

    expect(screen.getByTestId("ticks").textContent).toBe(ticks);
  });

  it("masks every amount while balances are hidden", () => {
    const { container } = render(
      <PerformanceChart data={chartData(50_000)} amounts={{ currency: "USD", isHidden: true }} />,
    );

    expect(screen.getByTestId("ticks")).toHaveTextContent("••••");
    expect(screen.getByTestId("end-label")).toHaveTextContent("••••");
    expect(container).not.toHaveTextContent("$");
  });
});
