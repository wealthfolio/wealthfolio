import enCommon from "@/i18n/locales/en/common.json";
import enPerformance from "@/i18n/locales/en/performance.json";
import type { PerformanceResult, ReturnData, TrackedItem } from "@/lib/types";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { FormattingProvider } from "@wealthfolio/ui";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { createInstance } from "i18next";
import { I18nextProvider, initReactI18next } from "react-i18next";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { MonthlyReturns, MonthlyReturnsNote } from "./monthly-returns-card";

const mocks = vi.hoisted(() => ({ calculatePerformanceHistory: vi.fn() }));
vi.mock("@/adapters", () => ({
  calculatePerformanceHistory: mocks.calculatePerformanceHistory,
}));
// Pulled in by the return-method control that shares the reason texts' module.
vi.mock("@/hooks/use-return-method", () => ({
  useReturnMethod: () => ({ returnView: "moneyWeighted", setReturnView: vi.fn() }),
}));

let intersect: (() => void)[] = [];
class FakeIntersectionObserver {
  constructor(private callback: (entries: { isIntersecting: boolean }[]) => void) {}
  observe = () => {
    intersect.push(() => this.callback([{ isIntersecting: true }]));
  };
  disconnect = () => undefined;
}
vi.stubGlobal("IntersectionObserver", FakeIntersectionObserver);

const TODAY = "2026-11-30";
const brokerage: TrackedItem = {
  id: "a",
  type: "account",
  name: "Brokerage",
  accountScope: { type: "account", accountId: "a" },
};
const pension: TrackedItem = {
  id: "b",
  type: "account",
  name: "Pension",
  accountScope: { type: "account", accountId: "b" },
};
const benchmark: TrackedItem = { id: "^GSPC", type: "symbol", name: "S&P 500" };

function resultWith(
  series: ReturnData[],
  twr: Partial<PerformanceResult["returns"]["twr"]> = {},
  amounts?: { startDate: string },
): PerformanceResult {
  return {
    scope: { id: "a", currency: "USD" },
    period: { startDate: series[0]?.date, endDate: series[series.length - 1]?.date },
    returns: {
      twr: { series, ...twr },
      // A different curve, to show that the card never reads it.
      moneyWeighted: { period: 9, series: series.map(({ date }) => ({ date, value: 9 })) },
      returnOnCost: {},
    },
    amounts,
    dataQuality: { status: "ok" },
  } as unknown as PerformanceResult;
}

/** 2025: +10 %, then -20 %. 2026: +5 % in January. */
const twoYears = resultWith([
  { date: "2024-12-31", value: 0 },
  { date: "2025-01-31", value: 0.1 },
  { date: "2025-02-28", value: -0.12 },
  { date: "2025-12-31", value: -0.12 },
  { date: "2026-01-31", value: -0.076 },
]);

/** One close at the end of each year up to 2025: every year has a December return. */
function yearly(years: number) {
  return resultWith(
    Array.from({ length: years + 1 }, (_, index) => ({
      date: `${2025 - years + index}-12-31`,
      value: index / 100,
    })),
  );
}

async function setup(item: TrackedItem, { width = 1440, locale = "en-US" } = {}) {
  window.innerWidth = width;
  const i18n = createInstance();
  await i18n.use(initReactI18next).init({
    lng: "en",
    resources: { en: { common: enCommon, performance: enPerformance } },
    interpolation: { escapeValue: false },
  });
  const client = new QueryClient();
  const ui = (current: TrackedItem) => (
    <I18nextProvider i18n={i18n}>
      <QueryClientProvider client={client}>
        <FormattingProvider locale={locale}>
          {/* As a chart card shows them: the item, the note, then the months. */}
          <p>
            <bdi>{current.name}</bdi> · <MonthlyReturnsNote item={current} />
          </p>
          <MonthlyReturns item={current} today={TODAY} />
        </FormattingProvider>
      </QueryClientProvider>
    </I18nextProvider>
  );
  const view = render(ui(item));
  return { show: (next: TrackedItem) => view.rerender(ui(next)) };
}

function comeNear() {
  act(() => intersect.forEach((enter) => enter()));
}

/** Found by its year's button: looking a row up by name reads every cell in the table. */
function row(year: number) {
  return screen.getByRole("button", { name: new RegExp(`^${year}`) }).closest("tr")!;
}

describe("MonthlyReturns", () => {
  beforeEach(() => {
    intersect = [];
    mocks.calculatePerformanceHistory.mockReset().mockResolvedValue(twoYears);
  });

  it("asks for the full history once, and only when it comes near the screen", async () => {
    await setup(brokerage);
    expect(screen.getByText(/Full history/)).toBeVisible();
    expect(mocks.calculatePerformanceHistory).not.toHaveBeenCalled();

    comeNear();
    await screen.findByRole("table");
    expect(mocks.calculatePerformanceHistory).toHaveBeenCalledTimes(1);
    expect(mocks.calculatePerformanceHistory).toHaveBeenCalledWith(
      "account",
      "a",
      undefined,
      undefined,
      undefined,
      brokerage.accountScope,
    );
  });

  it("says it covers the full history and is time-weighted", async () => {
    await setup(brokerage);

    expect(screen.getByText("Brokerage").parentElement).toHaveTextContent(
      "Brokerage · Full history · Time-weighted",
    );
  });

  it("explains time-weighted in plain words, without waiting for the months", async () => {
    const user = userEvent.setup();
    await setup(brokerage);

    await user.click(screen.getByRole("button", { name: "More info about Time-weighted" }));

    expect(await screen.findByText(enPerformance.return_view.twr_explainer)).toBeVisible();
    expect(mocks.calculatePerformanceHistory).not.toHaveBeenCalled();
  });

  it("shows time-weighted months with the newest year first", async () => {
    await setup(brokerage);
    comeNear();
    await screen.findByRole("table");

    const rows = screen.getAllByRole("row").slice(1);
    expect(rows[0]).toHaveAccessibleName(/^2026/);
    expect(rows[1]).toHaveAccessibleName(/^2025/);
    const cells = within(row(2025)).getAllByRole("cell");
    expect(cells[0]).toHaveTextContent("+10.0%");
    expect(cells[1]).toHaveTextContent("-20.0%");
    expect(cells[2]).toHaveTextContent("–");
    expect(cells[12]).toHaveTextContent("-12.0%");
    expect(screen.queryByText(/900/)).not.toBeInTheDocument();
  });

  it("marks partial years, in text a screen reader gets too", async () => {
    await setup(brokerage);
    comeNear();
    await screen.findByRole("table");

    const total = within(row(2026)).getAllByRole("cell")[12];
    expect(total).toHaveTextContent("+5.0%* Partial");
    expect(screen.getByText("* Partial month or year")).toBeVisible();
  });

  it("draws the latest year's bars, and another year's when it is chosen", async () => {
    const user = userEvent.setup();
    await setup(brokerage);
    comeNear();
    await screen.findByRole("table");
    expect(screen.getAllByTestId("month-bar")).toHaveLength(1);
    expect(screen.getByRole("button", { name: "2026" })).toHaveAttribute("aria-pressed", "true");

    screen.getByRole("button", { name: "2025" }).focus();
    await user.keyboard("{Enter}");

    expect(screen.getByRole("button", { name: "2025" })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("button", { name: "2026" })).toHaveAttribute("aria-pressed", "false");
    expect(screen.getAllByTestId("month-bar")).toHaveLength(2);
    expect(mocks.calculatePerformanceHistory).toHaveBeenCalledTimes(1);
  });

  it("shows the whole table on a landscape tablet", async () => {
    await setup(brokerage, { width: 1024 });
    comeNear();

    expect(await screen.findByRole("table")).toBeVisible();
  });

  it("shows ten years first, and the rest on request", async () => {
    const user = userEvent.setup();
    mocks.calculatePerformanceHistory.mockResolvedValue(yearly(21));
    await setup(brokerage);
    comeNear();
    await screen.findByRole("table");
    expect(screen.getByRole("button", { name: "2016" })).toBeVisible();
    expect(screen.queryByRole("button", { name: "2015" })).not.toBeInTheDocument();
    const shaded = () => within(row(2025)).getAllByRole("cell")[11].style.backgroundColor;
    const before = shaded();

    await user.click(screen.getByRole("button", { name: "Show all 21 years" }));

    expect(screen.getByRole("button", { name: "2005" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Show fewer years" })).toHaveAttribute(
      "aria-expanded",
      "true",
    );
    expect(shaded()).toBe(before);
    expect(mocks.calculatePerformanceHistory).toHaveBeenCalledTimes(1);
  });

  it("goes back to the latest year when the chosen one is hidden again", async () => {
    const user = userEvent.setup();
    mocks.calculatePerformanceHistory.mockResolvedValue(yearly(21));
    await setup(brokerage);
    comeNear();
    await user.click(await screen.findByRole("button", { name: "Show all 21 years" }));
    await user.click(screen.getByRole("button", { name: "2008" }));

    await user.click(screen.getByRole("button", { name: "Show fewer years" }));
    expect(screen.getByRole("button", { name: "2025" })).toHaveAttribute("aria-pressed", "true");

    await user.click(screen.getByRole("button", { name: "Show all 21 years" }));
    expect(screen.getByRole("button", { name: "2025" })).toHaveAttribute("aria-pressed", "true");
  });

  it("keeps a chosen year that stays in view", async () => {
    const user = userEvent.setup();
    mocks.calculatePerformanceHistory.mockResolvedValue(yearly(21));
    await setup(brokerage);
    comeNear();
    await user.click(await screen.findByRole("button", { name: "Show all 21 years" }));
    await user.click(screen.getByRole("button", { name: "2020" }));

    await user.click(screen.getByRole("button", { name: "Show fewer years" }));

    expect(screen.getByRole("button", { name: "2020" })).toHaveAttribute("aria-pressed", "true");
  });

  it("keeps an older year chosen on a small screen when the screen gets wider", async () => {
    const user = userEvent.setup();
    mocks.calculatePerformanceHistory.mockResolvedValue(yearly(12));
    await setup(brokerage, { width: 820 });
    comeNear();
    await user.click(await screen.findByRole("button", { name: "2014" }));

    act(() => {
      window.innerWidth = 1180;
      window.dispatchEvent(new Event("resize"));
    });

    expect(row(2014)).toHaveAttribute("data-state", "selected");
    await user.click(screen.getByRole("button", { name: "Show fewer years" }));
    expect(screen.queryByRole("row", { name: /^2014/ })).not.toBeInTheDocument();
    expect(row(2025)).toHaveAttribute("data-state", "selected");
  });

  it("offers no button for ten years", async () => {
    mocks.calculatePerformanceHistory.mockResolvedValue(yearly(10));
    await setup(brokerage);
    comeNear();

    expect(await screen.findByRole("button", { name: "2016" })).toBeVisible();
    expect(screen.queryByRole("button", { name: /years/ })).not.toBeInTheDocument();
  });

  it("reaches every year on a phone without the button", async () => {
    mocks.calculatePerformanceHistory.mockResolvedValue(yearly(21));
    await setup(brokerage, { width: 375 });
    comeNear();

    expect(await screen.findByRole("button", { name: "2005" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Show/ })).not.toBeInTheDocument();
  });

  it("opens a shortened month and year total on a phone, where nothing else is tapped", async () => {
    const user = userEvent.setup();
    mocks.calculatePerformanceHistory.mockResolvedValue(
      resultWith([
        { date: "2025-12-31", value: 0 },
        { date: "2026-01-31", value: 2196 },
      ]),
    );
    await setup(brokerage, { width: 375 });
    comeNear();

    const figures = await screen.findAllByRole("button", { name: "+219,600.0%" });
    expect(figures).toHaveLength(2);
    expect(figures[0]).toHaveTextContent("+219.6K%");
    await user.click(figures[1]);
    expect(await screen.findByRole("dialog")).toHaveTextContent("+219,600.0%");
  });

  it("gives each year its own bar scale", async () => {
    const user = userEvent.setup();
    mocks.calculatePerformanceHistory.mockResolvedValue(
      resultWith([
        { date: "2023-12-31", value: 0 },
        { date: "2024-01-31", value: -0.2 },
        { date: "2024-12-31", value: -0.2 },
        { date: "2025-01-31", value: -0.192 },
      ]),
    );
    await setup(brokerage);
    comeNear();
    await screen.findByRole("table");
    const calm = screen.getByTestId("month-bar").style.height;

    await user.click(screen.getByRole("button", { name: "2024" }));

    expect(screen.getByTestId("month-bar").style.height).toBe(calm);
  });

  it("chooses a year from anywhere in its row", async () => {
    const user = userEvent.setup();
    await setup(brokerage);
    comeNear();
    await screen.findByRole("table");

    await user.click(within(row(2025)).getAllByRole("cell")[5]);

    expect(screen.getByRole("button", { name: "2025" })).toHaveAttribute("aria-pressed", "true");
  });

  it("marks the whole row of the chosen year", async () => {
    const user = userEvent.setup();
    await setup(brokerage);
    comeNear();
    await screen.findByRole("table");
    expect(row(2026)).toHaveAttribute("data-state", "selected");
    expect(row(2025)).not.toHaveAttribute("data-state");

    await user.click(screen.getByRole("button", { name: "2025" }));

    expect(row(2025)).toHaveAttribute("data-state", "selected");
    expect(row(2026)).not.toHaveAttribute("data-state");
  });

  // WebKit places a row's absolute ::after against an outer box, so the band
  // covered the page around the table (#3061). Each cell draws its piece instead.
  it("draws the row band in the cells, not as an absolute layer on the row", async () => {
    await setup(brokerage);
    comeNear();
    await screen.findByRole("table");

    expect(row(2026).className).not.toMatch(/after:/);
    const cells = Array.from(row(2026).children);
    expect(cells).toHaveLength(14);
    for (const cell of cells) {
      expect(cell).toHaveClass(
        "relative",
        "before:absolute",
        "group-data-[state=selected]:before:bg-muted",
      );
    }
  });

  it("marks a bar that is cut short, and says what the mark means", async () => {
    const factors = [1.02, 0.98, 1.03, 1.02, 0.97, 1.04, 1.01, 1.02, 0.98, 1.03, 1.02, 6.5];
    let factor = 1;
    const series = [{ date: "2024-12-31", value: 0 }];
    factors.forEach((step, month) => {
      factor *= step;
      const date = new Date(Date.UTC(2025, month + 1, 0)).toISOString().slice(0, 10);
      series.push({ date, value: factor - 1 });
    });
    mocks.calculatePerformanceHistory.mockResolvedValue(resultWith(series));
    await setup(brokerage);
    comeNear();
    await screen.findByRole("table");

    const capped = screen.getAllByTestId("month-bar").filter((bar) => bar.dataset.capped);
    expect(capped).toHaveLength(1);
    expect(screen.getByText("A split bar is longer than it looks.")).toBeVisible();
    expect(within(row(2025)).getAllByRole("cell")[11]).toHaveTextContent("+550.0%");
  });

  it("leaves out the months before money came in", async () => {
    mocks.calculatePerformanceHistory.mockResolvedValue(
      resultWith(
        [
          { date: "2025-01-10", value: 0 },
          { date: "2025-01-31", value: 0 },
          { date: "2025-02-28", value: 0 },
          { date: "2025-03-31", value: 0.04 },
        ],
        {},
        { startDate: "2025-02-28" },
      ),
    );
    await setup(brokerage);
    comeNear();
    await screen.findByRole("table");

    const cells = within(row(2025)).getAllByRole("cell");
    expect(cells[0]).toHaveTextContent("–");
    expect(cells[1]).toHaveTextContent("–");
    expect(cells[2]).toHaveTextContent("+4.0%");
  });

  it.each([1440, 375])(
    "keeps the years after a total loss, with no returns (%i px)",
    async (width) => {
      mocks.calculatePerformanceHistory.mockResolvedValue(
        resultWith([
          { date: "2024-12-31", value: 0 },
          { date: "2025-12-31", value: -1 },
          { date: "2026-06-30", value: -1 },
        ]),
      );
      await setup(brokerage, { width });
      comeNear();

      expect(await screen.findByRole("button", { name: "2026" })).toHaveAttribute(
        "aria-pressed",
        "true",
      );
      // Twelve months and the total; a phone shows only the chosen year.
      const shown = width === 1440 ? within(row(2026)) : screen;
      expect(shown.getAllByText("–")).toHaveLength(13);
      expect(screen.getByRole("button", { name: "2025" })).toBeVisible();
    },
  );

  it("hides the last item's months while another item loads", async () => {
    const { show } = await setup(brokerage);
    comeNear();
    await screen.findByRole("table");
    mocks.calculatePerformanceHistory.mockReturnValue(new Promise(() => undefined));

    show(pension);

    expect(screen.getByText("Pension")).toBeVisible();
    expect(screen.queryByRole("table")).not.toBeInTheDocument();
    await waitFor(() => expect(mocks.calculatePerformanceHistory).toHaveBeenCalledTimes(2));
  });

  it("starts another item on its latest year", async () => {
    const user = userEvent.setup();
    const { show } = await setup(brokerage);
    comeNear();
    await user.click(await screen.findByRole("button", { name: "2025" }));

    show(pension);

    expect(await screen.findByRole("button", { name: "2026" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
  });

  it("never asks for a benchmark's history", async () => {
    await setup(benchmark);
    intersect.forEach((enter) => act(enter));

    expect(
      screen.getByText("Select an account or portfolio to see its monthly returns."),
    ).toBeVisible();
    expect(screen.queryByText(/Full history/)).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Time-weighted/ })).not.toBeInTheDocument();
    expect(mocks.calculatePerformanceHistory).not.toHaveBeenCalled();
  });

  it.each([
    ["MIXED_TWR_NOT_APPLICABLE", enPerformance.return_view.reason.mixed_twr],
    ["HOLDINGS_TWR_NOT_APPLICABLE", enPerformance.return_view.reason.holdings_full_history],
    ["TWR_UNKNOWN_FLOW", enPerformance.return_view.reason.unknown_flow],
    ["SOMETHING_NEW", enPerformance.monthly.unavailable],
  ])("says why there are no months for %s", async (unavailableReasonCode, text) => {
    mocks.calculatePerformanceHistory.mockResolvedValue(
      resultWith([], { unavailableReasonCode, period: null }),
    );
    await setup(brokerage);
    comeNear();

    expect(await screen.findByText(text)).toBeVisible();
    expect(screen.queryByRole("table")).not.toBeInTheDocument();
  });

  it("gives the engine's own reason, with its date, when there is no plain one", async () => {
    const unavailableReason = "TWR unavailable for 2025-03-10 because portfolio value is negative.";
    mocks.calculatePerformanceHistory.mockResolvedValue(
      resultWith([], {
        unavailableReason,
        unavailableReasonCode: "TWR_NEGATIVE_VALUE",
        period: null,
      }),
    );
    await setup(brokerage);
    comeNear();

    expect(await screen.findByText(unavailableReason)).toBeVisible();
  });

  it("says when missing prices or estimated flows may change the returns", async () => {
    // The start of the engine's texts (`QualityNote`).
    mocks.calculatePerformanceHistory.mockResolvedValue({
      ...twoYears,
      dataQuality: {
        status: "partial",
        warnings: [
          "External cash flows were inferred from net contribution deltas",
          "External cash flow provenance is incomplete",
          "Some valuation rows exclude unpriced held positions",
          "Performance attribution is incomplete for this period.",
        ],
      },
    });
    await setup(brokerage);
    comeNear();

    await screen.findByRole("table");
    // One note for both kinds of estimated flow.
    expect(screen.getByText(/deposits or withdrawals were estimated/)).toBeVisible();
    expect(screen.getByText(/had no price on some days/)).toBeVisible();
    expect(
      screen.queryByText(/valuation rows|External cash flow|attribution/),
    ).not.toBeInTheDocument();
  });

  it("explains the asterisk on a phone only for a year that has one", async () => {
    const user = userEvent.setup();
    await setup(brokerage, { width: 375 });
    comeNear();
    expect(await screen.findByText(/Partial month or year$/)).toBeVisible();

    await user.click(screen.getByRole("button", { name: "2025" }));

    expect(screen.queryByText("*")).not.toBeInTheDocument();
    expect(screen.queryByText(/^\* Partial month or year$/)).not.toBeInTheDocument();
  });

  it("writes the number of years as the region does", async () => {
    mocks.calculatePerformanceHistory.mockResolvedValue(yearly(12));
    await setup(brokerage, { locale: "fa-IR" });
    comeNear();

    expect(await screen.findByRole("button", { name: "Show all ۱۲ years" })).toBeVisible();
  });

  it.each([1440, 375])(
    "names Gregorian months and years in a region with another calendar (%i px)",
    async (width) => {
      await setup(brokerage, { width, locale: "fa-IR" });
      comeNear();

      // Without the calendar, January would be named after the Persian month Dey.
      expect(await screen.findByText("ژانویه")).toBeVisible();
      expect(screen.queryByText("دی")).not.toBeInTheDocument();
      expect(screen.getByRole("button", { name: "۲۰۲۶" })).toHaveAttribute("aria-pressed", "true");
      expect(screen.queryByText("2026")).not.toBeInTheDocument();
    },
  );

  // Only a mixed portfolio is sure to include an account tracked by transactions.
  it.each([
    ["MIXED_TWR_NOT_APPLICABLE", true],
    ["HOLDINGS_TWR_NOT_APPLICABLE", false],
    ["TWR_UNKNOWN_FLOW", false],
  ])("says which account to choose only for a mixed portfolio: %s", async (code, shown) => {
    mocks.calculatePerformanceHistory.mockResolvedValue(
      resultWith([], { unavailableReasonCode: code, period: null }),
    );
    await setup(brokerage);
    comeNear();
    await screen.findByText(/^(Not available|A deposit)/);

    expect(
      screen.queryAllByText(
        "Choose an account tracked by transactions to see its monthly returns.",
      ),
    ).toHaveLength(shown ? 1 : 0);
  });

  it("offers to try again after an error", async () => {
    const user = userEvent.setup();
    mocks.calculatePerformanceHistory.mockRejectedValueOnce(new Error("no"));
    await setup(brokerage);
    comeNear();
    expect(await screen.findByText("Couldn't load monthly returns.")).toBeVisible();

    await user.click(screen.getByRole("button", { name: "Retry" }));

    expect(await screen.findByRole("table")).toBeVisible();
  });

  it.each([
    ["phone", 375],
    ["portrait tablet", 768],
  ])("shows one year at a time on a %s, where the table does not fit", async (_, width) => {
    const user = userEvent.setup();
    await setup(brokerage, { width });
    comeNear();
    await screen.findByRole("button", { name: "2026" });
    expect(screen.queryByRole("table")).not.toBeInTheDocument();
    expect(screen.queryByTestId("month-bar")).not.toBeInTheDocument();
    expect(screen.getAllByRole("definition")).toHaveLength(12);
    expect(screen.getAllByRole("definition")[0]).toHaveTextContent("+5.0%");

    await user.click(screen.getByRole("button", { name: "2025" }));

    expect(screen.getAllByRole("definition")[1]).toHaveTextContent("-20.0%");
  });
});
