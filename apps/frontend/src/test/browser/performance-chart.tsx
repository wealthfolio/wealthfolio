import { PerformanceChart } from "@/components/performance-chart";
import { FormattingProvider } from "@wealthfolio/ui";

// Two years of synthetic daily returns: the active account (a filled area) and a
// benchmark line, wavy enough that the line is a long path, as in #2436. Recharts
// draws a line in by rewriting its stroke-dasharray every frame.
function returns(seed: number) {
  const start = Date.UTC(2024, 0, 1);
  return Array.from({ length: 730 }, (_, day) => ({
    date: new Date(start + day * 86_400_000).toISOString().slice(0, 10),
    value: 0.0002 * day + 0.04 * Math.sin(day / (9 + seed)) + 0.01 * Math.sin(day * seed),
  }));
}

const series = [
  { id: "account", name: "Synthetic account", returns: returns(1) },
  { id: "benchmark", name: "Synthetic benchmark", returns: returns(2) },
];

/** `?chart&scale=1e6&locale=de-DE`: returns as large as a nearly empty account's. */
const params = new URLSearchParams(location.search);
const scale = Number(params.get("scale") ?? 1);
const shown = series.map((line) => ({
  ...line,
  returns: line.returns.map(({ date, value }) => ({ date, value: value * scale })),
}));

export function PerformanceChartFixture() {
  return (
    <FormattingProvider locale={params.get("locale") ?? "en-US"} timezone="UTC">
      <main className="h-screen p-6">
        <PerformanceChart data={shown} compact={params.has("compact")} />
      </main>
    </FormattingProvider>
  );
}
