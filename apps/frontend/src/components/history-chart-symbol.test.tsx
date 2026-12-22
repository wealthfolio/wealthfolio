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

    // With markers, the plot is inset by a marker's radius: from x = 10 to x = 590.
    const [first, yearLater, dayAfter, lastDay] = markerXs(container);
    expect(first).toBeCloseTo(10, 0);
    expect(lastDay).toBeCloseTo(590, 0);
    // 366 of the 368 days lie between the first two points; spread evenly they would get a third.
    expect(yearLater).toBeCloseTo(10 + (580 * 366) / 368, 0);
    expect(dayAfter).toBeCloseTo(10 + (580 * 367) / 368, 0);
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

    // 2021-01-01 lies at 10 + 580 * 366 / 367, about x = 588 (the weekend-length gap to
    // 2021-01-03 takes one day); spread evenly it would be at x = 300.
    const chart = container.querySelector(".recharts-wrapper")!;
    fireEvent.mouseMove(chart, { clientX: 588, clientY: 150 });
    expect(await findByText("Jan 1, 2021")).toBeTruthy();

    fireEvent.click(chart, { clientX: 588, clientY: 150 });
    expect(onActivityMarkerClick).toHaveBeenCalledWith(marker(data[1]));
  });

  it("opens a marker from either side, after a long gap and at the chart's edges", async () => {
    // Five prices over five years: a day is under a pixel, so each price after a gap sits
    // right next to its held price.
    const data = [
      point("2021-03-01T00:00:00Z", 10),
      point("2022-06-15T00:00:00Z", 12),
      point("2023-11-20T00:00:00Z", 11),
      point("2025-04-02T00:00:00Z", 15),
      point("2026-12-01T00:00:00Z", 14),
    ];
    const opened: string[] = [];
    const { container } = render(
      <FormattingProvider locale="en-US" timezone="UTC">
        <HistoryChart
          data={data}
          activityMarkers={data.map(marker)}
          onActivityMarkerClick={(m) => opened.push(m.id)}
        />
      </FormattingProvider>,
    );

    const chart = container.querySelector(".recharts-wrapper")!;
    for (const [index, x] of markerXs(container).entries()) {
      for (const offset of [-8, 0, 8]) {
        opened.length = 0;
        await act(async () => {
          fireEvent.mouseMove(chart, { clientX: x + offset, clientY: 150 });
          await new Promise((resolve) => setTimeout(resolve, 20));
        });
        fireEvent.click(chart, { clientX: x + offset, clientY: 150 });
        expect([index, offset, opened[0]]).toEqual([index, offset, data[index].timestamp]);
      }
    }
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
    expect(y).toBeCloseTo(290, 0);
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
    // A day, then ten days without a price: 50 px a day on a 600 px chart, since 11 days.
    const data = [
      point("2026-12-01T00:00:00Z", 100),
      point("2026-12-02T00:00:00Z", 110),
      point("2026-12-12T00:00:00Z", 105),
    ];

    const { container, findByText } = render(
      <FormattingProvider locale="en-US" timezone="UTC">
        <HistoryChart data={data} />
      </FormattingProvider>,
    );

    const [, held, dayBefore, last] = vertices(areaPath(container));
    expect(held[0]).toBe(55);
    // Flat at the held price until the day before the next one.
    expect(dayBefore).toEqual([545, held[1]]);
    expect(last[0]).toBe(600);

    // Over the flat stretch, past its middle, the tooltip still shows the held price.
    fireEvent.mouseMove(container.querySelector(".recharts-wrapper")!, {
      clientX: 400,
      clientY: 150,
    });
    expect(await findByText("Dec 2, 2026")).toBeTruthy();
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
