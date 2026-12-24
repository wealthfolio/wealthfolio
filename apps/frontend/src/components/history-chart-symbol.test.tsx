import { act, fireEvent, render } from "@testing-library/react";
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

/** The columns the markers take the pointer over, left to right. */
function markerTargets(container: HTMLElement) {
  return [...container.querySelectorAll("rect[fill='transparent']")];
}

function span(target: Element) {
  const start = Number(target.getAttribute("x"));
  return [start, start + Number(target.getAttribute("width"))];
}

async function hover(element: Element, chart: Element, clientX: number) {
  await act(async () => {
    fireEvent.mouseOver(element);
    fireEvent.mouseMove(chart, { clientX, clientY: 150 });
    await new Promise((resolve) => setTimeout(resolve, 20));
  });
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

    // With markers, the plot is inset by a marker's radius: from x = 12 to x = 588.
    const [first, yearLater, dayAfter, lastDay] = markerXs(container);
    expect(first).toBeCloseTo(12, 0);
    expect(lastDay).toBeCloseTo(588, 0);
    // 366 of the 368 days lie between the first two points; spread evenly they would get a third.
    expect(yearLater).toBeCloseTo(12 + (576 * 366) / 368, 0);
    expect(dayAfter).toBeCloseTo(12 + (576 * 367) / 368, 0);
  });

  it("shows and opens the marker under the pointer, also right after a long gap", async () => {
    // Five prices over five years: a day is under a pixel, so each price after a gap sits
    // right next to the held price before it.
    const data = [
      point("2021-03-01T00:00:00Z", 10),
      point("2022-06-15T00:00:00Z", 12),
      point("2023-11-20T00:00:00Z", 11),
      point("2025-04-02T00:00:00Z", 15),
      point("2026-12-01T00:00:00Z", 14),
    ];
    const onActivityMarkerClick = vi.fn();
    const { container, findByText } = render(
      <FormattingProvider locale="en-US" timezone="UTC">
        <HistoryChart
          data={data}
          activityMarkers={data.map(marker)}
          onActivityMarkerClick={onActivityMarkerClick}
        />
      </FormattingProvider>,
    );

    const chart = container.querySelector(".recharts-wrapper")!;
    const targets = markerTargets(container);
    const xs = markerXs(container);
    for (const [index, dateText] of [
      "Mar 1, 2021",
      "Jun 15, 2022",
      "Nov 20, 2023",
      "Apr 2, 2025",
      "Dec 1, 2026",
    ].entries()) {
      // The pointer comes from the left, where the held price is the nearest point.
      await hover(targets[index], chart, xs[index] - 4);
      expect(await findByText(dateText)).toBeTruthy();
      fireEvent.click(targets[index]);
      expect(onActivityMarkerClick).toHaveBeenLastCalledWith(marker(data[index]));
      expect(span(targets[index])).toEqual([xs[index] - 12, xs[index] + 12]);
      fireEvent.mouseOut(targets[index]);
    }
  });

  it("gives the nearest marker the pointer when markers sit close together", () => {
    // Trades on three consecutive days at the end of three months of prices: a few pixels apart.
    const data = Array.from({ length: 90 }, (_, day) =>
      point(new Date(Date.UTC(2026, 8, 1 + day)).toISOString(), 100 + (day % 7)),
    );
    const onActivityMarkerClick = vi.fn();
    const { container } = render(
      <FormattingProvider locale="en-US" timezone="UTC">
        <HistoryChart
          data={data}
          activityMarkers={data.slice(-3).map(marker)}
          onActivityMarkerClick={onActivityMarkerClick}
        />
      </FormattingProvider>,
    );

    const xs = markerXs(container);
    const spans = markerTargets(container).map(span);
    expect(xs[1] - xs[0]).toBeLessThan(12);
    // Each column holds its own marker, and they meet halfway between neighbours.
    for (const [index, [start, end]] of spans.entries()) {
      expect(start).toBeLessThan(xs[index]);
      expect(end).toBeGreaterThan(xs[index]);
    }
    expect(spans[0][1]).toBeCloseTo((xs[0] + xs[1]) / 2, 5);
    expect(spans[1][0]).toBeCloseTo(spans[0][1], 5);
    expect(spans[2][1]).toBeCloseTo(xs[2] + 12, 5);

    fireEvent.click(markerTargets(container)[1]);
    expect(onActivityMarkerClick).toHaveBeenCalledWith(marker(data[88]));
  });

  it("forgets a hovered marker once it's hidden", async () => {
    const data = [point("2026-12-01T00:00:00Z", 100), point("2026-12-12T00:00:00Z", 105)];
    const ui = (markers: HistoryChartActivityMarker[]) => (
      <FormattingProvider locale="en-US" timezone="UTC">
        <HistoryChart data={data} activityMarkers={markers} />
      </FormattingProvider>
    );
    const { container, rerender, findByText, queryByText } = render(ui([marker(data[1])]));
    const chart = container.querySelector(".recharts-wrapper")!;
    await hover(markerTargets(container)[0], chart, 300);
    expect(await findByText("Dec 12, 2026")).toBeTruthy();

    rerender(ui([]));
    await hover(chart, chart, 300);
    expect(await findByText("Dec 1, 2026")).toBeTruthy();
    expect(queryByText("Dec 12, 2026")).toBeNull();
  });

  it("keeps a marker at the lowest price inside the chart", () => {
    const data = [point("2026-12-01T00:00:00Z", 100), point("2026-12-02T00:00:00Z", 90)];
    const { container } = render(
      <FormattingProvider locale="en-US" timezone="UTC">
        <HistoryChart data={data} interval="3M" activityMarkers={[marker(data[1])]} />
      </FormattingProvider>,
    );

    const y = Number(
      /translate\([-\d.]+,\s*([-\d.]+)/.exec(
        container.querySelector("g[transform^='translate(']")?.getAttribute("transform") ?? "",
      )?.[1],
    );
    expect(y).toBeCloseTo(288, 0);
  });

  it("gives Easter one day's width", () => {
    // Maundy Thursday, then Tuesday after Easter Monday, then Wednesday.
    const data = [
      point("2027-03-25T00:00:00Z", 100),
      point("2027-03-30T00:00:00Z", 110),
      point("2027-03-31T00:00:00Z", 105),
    ];

    const { container } = render(
      <FormattingProvider locale="en-US" timezone="UTC">
        <HistoryChart data={data} />
      </FormattingProvider>,
    );

    expect(vertices(areaPath(container)).map(([x]) => x)).toEqual([0, 300, 600]);
  });

  it("gives a weekend one day's width and draws straight lines", () => {
    // Thursday, Friday, then Monday.
    const data = [
      point("2026-12-10T00:00:00Z", 100),
      point("2026-12-11T00:00:00Z", 110),
      point("2026-12-14T00:00:00Z", 105),
    ];

    const { container } = render(
      <FormattingProvider locale="en-US" timezone="UTC">
        <HistoryChart data={data} />
      </FormattingProvider>,
    );

    const path = areaPath(container);
    expect(path).not.toContain("C");
    expect(vertices(path).map(([x]) => x)).toEqual([0, 300, 600]);
  });

  it("holds the last price across a gap in the history", async () => {
    // A day, then ten days without a price, then a price with a marker.
    const data = [
      point("2026-12-01T00:00:00Z", 100),
      point("2026-12-02T00:00:00Z", 110),
      point("2026-12-12T00:00:00Z", 105),
    ];

    const onActivityMarkerClick = vi.fn();
    const { container, findByText } = render(
      <FormattingProvider locale="en-US" timezone="UTC">
        <HistoryChart
          data={data}
          activityMarkers={[marker(data[2])]}
          onActivityMarkerClick={onActivityMarkerClick}
        />
      </FormattingProvider>,
    );

    // With a marker, the plot runs from x = 12 to x = 588: 576 px for 11 days.
    const [, held, dayBefore, last] = vertices(areaPath(container));
    expect(held[0]).toBe(64);
    // Flat at the held price until the day before the next one.
    expect(dayBefore).toEqual([536, held[1]]);
    expect(last[0]).toBe(588);

    // Over the flat stretch, past its middle and away from the marker, the tooltip still
    // shows the held price, and a click opens nothing.
    const chart = container.querySelector(".recharts-wrapper")!;
    fireEvent.mouseMove(chart, { clientX: 400, clientY: 150 });
    expect(await findByText("Dec 2, 2026")).toBeTruthy();
    fireEvent.click(chart, { clientX: 400, clientY: 150 });
    expect(onActivityMarkerClick).not.toHaveBeenCalled();
  });

  it("draws a loss in the loss colour, line and fill, apart from another chart", () => {
    const data = [point("2026-12-01T00:00:00Z", 100), point("2026-12-02T00:00:00Z", 90)];
    // Two charts on one page, as when a kept screen sits under the one in front.
    const { container } = render(
      <FormattingProvider locale="en-US" timezone="UTC">
        <HistoryChart data={data} />
        <HistoryChart data={data} isLoss />
      </FormattingProvider>,
    );

    const [gain, loss] = container.querySelectorAll(".recharts-area-curve");
    expect(gain.getAttribute("stroke")).toBe("var(--gain)");
    expect(loss.getAttribute("stroke")).toBe("var(--loss)");
    const fillId = /url\(#(.+)\)/.exec(
      loss.parentElement?.querySelector(".recharts-area-area")?.getAttribute("fill") ?? "",
    )?.[1];
    const gradient = [...container.querySelectorAll("linearGradient")].find((g) => g.id === fillId);
    expect(container.querySelectorAll(`linearGradient[id="${fillId}"]`)).toHaveLength(1);
    expect(gradient?.querySelector("stop")?.getAttribute("stop-color")).toBe("var(--loss)");
  });
});

function areaPath(container: HTMLElement) {
  return container.querySelector(".recharts-area-curve")?.getAttribute("d") ?? "";
}

function vertices(path: string) {
  return [...path.matchAll(/[ML]([-\d.]+),([-\d.]+)/g)].map(([, x, y]) => [
    Math.round(Number(x)),
    Math.round(Number(y)),
  ]);
}
