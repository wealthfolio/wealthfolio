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

async function renderCard(timezone: string, trades: Record<string, string>, quotes: string[]) {
  mocks.timezone = timezone;
  const data = Object.entries(trades).map(([id, date]) => ({
    id,
    date,
    activityType: "BUY",
    assetId: "fund",
    assetSymbol: "FUND",
    quantity: "1",
    unitPrice: "100",
  }));
  mocks.searchActivities.mockResolvedValue({ data, meta: { totalRowCount: data.length } });
  const quoteHistory = quotes.map((timestamp) => ({ timestamp, close: 100, currency: "EUR" }));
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

describe("asset chart markers", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(new Date("2026-06-27T12:00:00Z"));
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  // A manually priced trade creates a quote at its own instant, stored under its UTC day.
  it.each([
    ["Europe/Brussels", "2026-06-22T22:00:00Z", "2026-06-23"],
    ["America/Toronto", "2026-06-24T01:30:00Z", "2026-06-23"],
  ])("keeps a trade on the quote it created in %s", async (timezone, instant, day) => {
    await renderCard(timezone, { trade: instant }, [instant]);

    expect(markers()).toEqual([["trade", instant]]);

    act(() => chart().onActivityMarkerClick(chart().activityMarkers[0]));
    expect(sheet().date).toBe(day);
    expect(sheet().activities.map(({ id }) => id)).toEqual(["trade"]);
  });

  it("prefers a quote on the trade's own day", async () => {
    await renderCard("Europe/Brussels", { trade: "2026-06-22T22:00:00Z" }, [
      "2026-06-22T22:00:00Z",
      "2026-06-23T12:00:00Z",
    ]);

    expect(markers()).toEqual([["trade", "2026-06-23T12:00:00Z"]]);
  });

  it("shows no marker when neither the day nor the trade has a quote", async () => {
    await renderCard("Europe/Brussels", { trade: "2026-06-22T22:00:00Z" }, [
      "2026-06-22T12:00:00Z",
      "2026-06-24T12:00:00Z",
    ]);

    expect(markers()).toEqual([]);
  });
});
