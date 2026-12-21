import { fireEvent, render } from "@testing-library/react";
import { FormattingProvider } from "@wealthfolio/ui";
import { cloneElement, isValidElement, type ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import HistoryChart, {
  type HistoryChartActivityMarker,
  type HistoryChartData,
} from "./history-chart-symbol";

// jsdom has no layout: give the chart a fixed size so it draws its paths.
vi.mock("recharts", async (importOriginal) => {
  const actual = await importOriginal<typeof import("recharts")>();
  return {
    ...actual,
    ResponsiveContainer: ({ children }: { children: ReactNode }) =>
      isValidElement(children)
        ? cloneElement(children as React.ReactElement<{ width: number; height: number }>, {
            width: 600,
            height: 300,
          })
        : null,
  };
});

function point(timestamp: string, totalValue: number): HistoryChartData {
  return { timestamp, totalValue, currency: "EUR" };
}

function marker(data: HistoryChartData): HistoryChartActivityMarker {
  return { id: data.timestamp, point: data, variant: "buy" };
}

function markerXs(container: HTMLElement) {
  return [...container.querySelectorAll("g[transform^='translate(']")]
    .map((g) => /translate\(([-\d.]+),/.exec(g.getAttribute("transform") ?? "")?.[1])
    .filter((x): x is string => x !== undefined)
    .map(Number);
}

describe("HistoryChart (asset)", () => {
  it("places points by their date, not by their position in the list", () => {
    // A year of monthly prices (imported history) and then two daily prices from a provider.
    const data = [
      point("2020-01-01", 100),
      point("2021-01-01", 110),
      point("2021-01-02", 111),
      point("2021-01-03", 112),
    ];

    const { container } = render(
      <FormattingProvider locale="en-US" timezone="UTC">
        <HistoryChart data={data} activityMarkers={data.map(marker)} />
      </FormattingProvider>,
    );

    const [first, yearLater, dayAfter, lastDay] = markerXs(container);
    expect(first).toBeCloseTo(0, 0);
    expect(lastDay).toBeCloseTo(600, 0);
    // 366 of the 368 days lie between the first two points; spread evenly they would get a third.
    expect(yearLater).toBeCloseTo((600 * 366) / 368, 0);
    expect(dayAfter).toBeCloseTo((600 * 367) / 368, 0);
  });

  it("shows and opens the price nearest to the pointer", async () => {
    const data = [point("2020-01-01", 100), point("2021-01-01", 110), point("2021-01-03", 112)];
    const onActivityMarkerClick = vi.fn();

    const { container, findByText } = render(
      <FormattingProvider locale="en-US" timezone="UTC">
        <HistoryChart
          data={data}
          activityMarkers={[marker(data[1])]}
          onActivityMarkerClick={onActivityMarkerClick}
        />
      </FormattingProvider>,
    );

    // 2021-01-01 lies at 600 * 366 / 368, about x = 597; spread evenly it would be at x = 300.
    const chart = container.querySelector(".recharts-wrapper")!;
    fireEvent.mouseMove(chart, { clientX: 590, clientY: 150 });
    expect(await findByText("Jan 1, 2021")).toBeTruthy();

    fireEvent.click(chart, { clientX: 590, clientY: 150 });
    expect(onActivityMarkerClick).toHaveBeenCalledWith(marker(data[1]));
  });
});
