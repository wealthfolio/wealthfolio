import type { HistoryChartActivityMarker } from "@/components/history-chart-symbol";
import type { ActivityDetails, Quote } from "@/lib/types";
import { act, render, waitFor } from "@/test/render";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import AssetHistoryCard from "./asset-history-card";

interface ChartProps {
  activityMarkers: HistoryChartActivityMarker[];
  onActivityMarkerClick: (marker: HistoryChartActivityMarker) => void;
}

interface SheetProps {
  date: string | null;
  activities: ActivityDetails[];
}

const mocks = vi.hoisted(() => ({
  timezone: "",
  searchActivities: vi.fn(),
  chart: vi.fn(),
  sheet: vi.fn(),
}));

vi.mock("@/adapters", () => ({ searchActivities: mocks.searchActivities }));
vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ settings: { timezone: mocks.timezone } }),
}));
vi.mock("@/hooks/use-persistent-state", () => ({ usePersistentState: () => [true, vi.fn()] }));
vi.mock("@/hooks/use-balance-privacy", () => ({
  useBalancePrivacy: () => ({ isBalanceHidden: false }),
}));
vi.mock("@/hooks/use-sync-market-data", () => ({
  useSyncMarketDataMutation: () => ({ mutate: vi.fn(), isPending: false }),
}));
vi.mock("@/components/history-chart-symbol", () => ({
  default: (props: ChartProps) => {
    mocks.chart(props);
    return null;
  },
}));
vi.mock("@/pages/activity/components/activity-date-sheet", () => ({
  ActivityDateSheet: (props: SheetProps) => {
    mocks.sheet(props);
    return null;
  },
}));

const chart = () => mocks.chart.mock.lastCall?.[0] as ChartProps;
const sheet = () => mocks.sheet.mock.lastCall?.[0] as SheetProps;
const markers = () => chart().activityMarkers.map(({ id, point }) => [id, point.timestamp]);

/** An activity as `[id, date]`, a BUY, or `[id, date, type]`. */
type ActivityRow = [string, string] | [string, string, string];

async function renderCard(
  timezone: string,
  rows: ActivityRow[],
  quotes: string[],
  dataSource = "MANUAL",
) {
  mocks.timezone = timezone;
  const data = rows.map(([id, date, activityType = "BUY"]) => ({
    id,
    date,
    activityType,
    assetId: "fund",
    assetSymbol: "FUND",
    quantity: "1",
    unitPrice: "100",
  }));
  mocks.searchActivities.mockResolvedValue({ data, meta: { totalRowCount: data.length } });
  const quoteHistory = quotes.map((timestamp) => ({
    timestamp,
    close: 100,
    currency: "EUR",
    dataSource,
  }));
  render(
    <QueryClientProvider client={new QueryClient()}>
      <AssetHistoryCard
        marketPrice={100}
        totalGainAmount={0}
        totalGainPercent={0}
        currency="EUR"
        assetId="fund"
        quoteHistory={quoteHistory as Quote[]}
      />
    </QueryClientProvider>,
  );
  await waitFor(() => expect(mocks.sheet.mock.lastCall?.[0].isLoading).toBe(false));
}

function openMarker(index: number) {
  act(() => chart().onActivityMarkerClick(chart().activityMarkers[index]));
  return { date: sheet().date, ids: sheet().activities.map(({ id }) => id) };
}

describe("asset chart markers", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(new Date("2026-06-27T12:00:00Z"));
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  // Listed assets: quotes sit at noon UTC or the exchange open, a trade on its local day.
  it.each([
    ["Europe/Brussels", "2026-06-22T22:00:00Z", "2026-06-23T12:00:00Z"],
    ["America/Toronto", "2026-06-24T01:30:00Z", "2026-06-23T13:30:00Z"],
  ])("places a listed trade on its day in %s", async (timezone, instant, quote) => {
    await renderCard(
      timezone,
      [["trade", instant]],
      ["2026-06-22T12:00:00Z", quote, "2026-06-24T13:30:00Z"],
      "YAHOO",
    );

    expect(markers()).toEqual([["trade", quote]]);
  });

  // A manually priced trade creates a quote at its own instant, stored under its UTC day.
  it.each([
    ["Europe/Brussels", "2026-06-22T22:00:00Z", "2026-06-23"],
    ["America/Toronto", "2026-06-24T01:30:00Z", "2026-06-23"],
  ])("keeps a trade on the quote it created in %s", async (timezone, instant, day) => {
    await renderCard(timezone, [["trade", instant]], [instant]);

    expect(markers()).toEqual([["trade", instant]]);
    expect(openMarker(0)).toEqual({ date: day, ids: ["trade"] });
  });

  it("keeps a trade on its own quote among quotes typed in", async () => {
    await renderCard(
      "Europe/Brussels",
      [["trade", "2026-06-22T22:00:00Z"]],
      ["2026-06-22T22:00:00Z", "2026-06-23T00:00:00Z"],
    );

    expect(markers()).toEqual([["trade", "2026-06-22T22:00:00Z"]]);
  });

  it.each([
    ["Europe/Brussels", "2026-06-21T22:00:00Z", "2026-06-22T22:00:00Z"],
    ["America/Toronto", "2026-06-24T01:30:00Z", "2026-06-25T01:30:00Z"],
  ])("keeps trades on consecutive days apart in %s", async (timezone, first, second) => {
    await renderCard(
      timezone,
      [
        ["first", first],
        ["second", second],
      ],
      [first, second],
    );

    expect(markers()).toEqual([
      ["first", first],
      ["second", second],
    ]);
  });

  it("puts two trades of one evening on the quote the last one left", async () => {
    // One quote per UTC day: the later trade's quote replaced the earlier one's.
    await renderCard(
      "America/Toronto",
      [
        ["first", "2026-06-24T01:00:00Z"],
        ["second", "2026-06-24T01:30:00Z"],
      ],
      ["2026-06-24T01:30:00Z"],
    );

    expect(markers()).toEqual([
      ["first", "2026-06-24T01:30:00Z"],
      ["second", "2026-06-24T01:30:00Z"],
    ]);
  });

  it("keeps an evening trade on its day when a trade the next day replaced its quote", async () => {
    // One quote per UTC day: the June 24 morning trade replaced the June 23 evening trade's.
    await renderCard(
      "America/Toronto",
      [
        ["morning", "2026-06-23T14:00:00Z"],
        ["evening", "2026-06-24T01:30:00Z"],
        ["next", "2026-06-24T14:00:00Z"],
      ],
      ["2026-06-23T14:00:00Z", "2026-06-24T14:00:00Z"],
    );

    expect(markers()).toEqual([
      ["morning", "2026-06-23T14:00:00Z"],
      ["evening", "2026-06-23T14:00:00Z"],
      ["next", "2026-06-24T14:00:00Z"],
    ]);
  });

  // A listed trade can sit at a bar's exact time: a fill at the open, a crypto trade at 00:00Z.
  it.each([
    [
      ["2026-06-24T01:30:00Z", "2026-06-24T13:30:00Z"],
      ["2026-06-23T13:30:00Z", "2026-06-24T13:30:00Z"],
      ["2026-06-23T13:30:00Z", "2026-06-24T13:30:00Z"],
    ],
    [
      ["2026-06-24T00:00:00Z", "2026-06-24T01:30:00Z"],
      ["2026-06-23T00:00:00Z", "2026-06-24T00:00:00Z"],
      ["2026-06-23T00:00:00Z", "2026-06-23T00:00:00Z"],
    ],
  ])("keeps listed trades at a bar's time on their own day", async (dates, bars, placed) => {
    await renderCard(
      "America/Toronto",
      [
        ["first", dates[0]],
        ["second", dates[1]],
      ],
      bars,
      "YAHOO",
    );

    expect(markers()).toEqual([
      ["first", placed[0]],
      ["second", placed[1]],
    ]);
  });

  it("shows no marker for a trade whose quote is before the chart's range", async () => {
    await renderCard(
      "Europe/Brussels",
      [
        ["first", "2026-06-21T22:00:00Z"],
        ["second", "2026-06-22T22:00:00Z"],
      ],
      ["2026-06-22T22:00:00Z"],
    );

    expect(markers()).toEqual([["second", "2026-06-22T22:00:00Z"]]);
  });

  it("keeps a trade on its quote after the price is edited", async () => {
    // The price grid saves the edited quote at 00:00Z, replacing the trade's.
    await renderCard(
      "Europe/Brussels",
      [
        ["first", "2026-06-21T22:00:00Z"],
        ["second", "2026-06-22T22:00:00Z"],
      ],
      ["2026-06-21T00:00:00Z", "2026-06-22T22:00:00Z"],
    );

    expect(markers()).toEqual([
      ["first", "2026-06-21T00:00:00Z"],
      ["second", "2026-06-22T22:00:00Z"],
    ]);
  });

  it("keeps a trade on the quote a deleted trade left", async () => {
    await renderCard(
      "America/Toronto",
      [["kept", "2026-06-24T01:00:00Z"]],
      ["2026-06-24T01:30:00Z"],
    );

    expect(markers()).toEqual([["kept", "2026-06-24T01:30:00Z"]]);
  });

  it("opens every activity on a point that holds two days", async () => {
    // June 23 at 20:00 and June 24 at 10:00 in Toronto: one UTC day, one quote.
    await renderCard(
      "America/Toronto",
      [
        ["evening", "2026-06-24T00:00:00Z"],
        ["morning", "2026-06-24T14:00:00Z"],
      ],
      ["2026-06-24T14:00:00Z"],
    );

    expect(openMarker(0)).toEqual({ date: "2026-06-23", ids: ["evening", "morning"] });
  });

  it("keeps a dividend on its own day", async () => {
    await renderCard(
      "Europe/Brussels",
      [["dividend", "2026-06-22T22:00:00Z", "DIVIDEND"]],
      ["2026-06-22T00:00:00Z", "2026-06-23T00:00:00Z"],
    );

    expect(markers()).toEqual([["dividend", "2026-06-23T00:00:00Z"]]);
  });

  // Vancouver: Monday 00:00 UTC is Sunday there. Tokyo: Friday 20:00 UTC is Saturday there.
  it.each([
    ["America/Vancouver", "2026-06-22T00:00:00Z", "2026-06-22T13:30:00Z", "2026-06-21"],
    ["Asia/Tokyo", "2026-06-19T20:00:00Z", "2026-06-19T13:30:00Z", "2026-06-20"],
  ])("places weekend activities on their UTC day in %s", async (timezone, instant, quote, day) => {
    await renderCard(
      timezone,
      [
        ["buy", instant, "BUY"],
        ["sell", instant, "SELL"],
        ["dividend", instant, "DIVIDEND"],
        ["split", instant, "SPLIT"],
        ["transfer", instant, "TRANSFER_IN"],
      ],
      ["2026-06-18T13:30:00Z", "2026-06-19T13:30:00Z", "2026-06-22T13:30:00Z"],
      "YAHOO",
    );

    const ids = ["buy", "sell", "dividend", "split", "transfer"];
    expect(markers()).toEqual(ids.map((id) => [id, quote]));
    expect(openMarker(0)).toEqual({ date: day, ids });
  });

  it.each([
    ["America/Vancouver", "2026-06-24T00:00:00Z", "2026-06-23T13:30:00Z"],
    ["Asia/Tokyo", "2026-06-23T20:00:00Z", "2026-06-24T13:30:00Z"],
  ])(
    "keeps a dividend, split and transfer on their own day when it has a price in %s",
    async (timezone, instant, quote) => {
      await renderCard(
        timezone,
        [
          ["dividend", instant, "DIVIDEND"],
          ["split", instant, "SPLIT"],
          ["transfer", instant, "TRANSFER_IN"],
        ],
        ["2026-06-23T13:30:00Z", "2026-06-24T13:30:00Z"],
        "YAHOO",
      );

      expect(markers()).toEqual(["dividend", "split", "transfer"].map((id) => [id, quote]));
    },
  );

  it("shows no marker when neither the local nor the UTC day has a quote", async () => {
    await renderCard(
      "Europe/Brussels",
      [["trade", "2026-06-22T22:00:00Z"]],
      ["2026-06-21T12:00:00Z", "2026-06-24T12:00:00Z"],
      "YAHOO",
    );

    expect(markers()).toEqual([]);
  });
});
