import { render, screen, within } from "@/test/render";
import { PrivacyProvider } from "@/context/privacy-context";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, expect, it, vi } from "vitest";

import type { SpendingInsight, SpendingInsightRequest } from "../../../types/insight";
import { PayeeInsightSheet } from "./payee-insight-sheet";

const mocks = vi.hoisted(() => ({
  requests: [] as SpendingInsightRequest[],
  editor: vi.fn(),
  failed: [] as ("period" | "year")[],
  usageFailed: false,
  refetch: vi.fn(),
}));
vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ settings: { baseCurrency: "USD" } }),
}));
vi.mock("../../payee-sheet", () => ({
  PayeeSheet: (props: { payee: { name: string }; onClose: () => void }) => {
    mocks.editor(props);
    return (
      <div role="dialog" aria-label="Payee editor">
        <button onClick={props.onClose}>Close editor</button>
      </div>
    );
  },
}));
vi.mock("../../../hooks/use-spending-insight", () => ({
  useSpendingInsight: (request: SpendingInsightRequest) => {
    mocks.requests.push(request);
    if (mocks.failed.includes(request.compare ? "period" : "year")) {
      return { data: undefined, isError: true, refetch: mocks.refetch };
    }
    return { data: request.compare ? periodInsight : yearInsight };
  },
}));
vi.mock("../../../hooks/use-payees", () => ({
  usePayeeIndex: () =>
    new Map([["p-1", { id: "p-1", name: "Corner Cafe", brandLogo: null, mergedIds: [] }]]),
  usePayeeUsage: () =>
    mocks.usageFailed ? { data: undefined, isError: true, refetch: mocks.refetch } : usage,
}));
const usage = {
  data: new Map([
    [
      "p-1",
      {
        payeeId: "p-1",
        transactionCount: 40,
        spent: 900,
        income: 0,
        lastDate: "2026-11-20T12:00:00Z",
        importedNames: [],
        missingRates: false,
      },
    ],
  ]),
};

const months = Array.from(
  { length: 12 },
  (_, index) => `2025-${String(index + 1).padStart(2, "0")}`,
);
const category = (categoryId: string, spent: number) => ({
  taxonomyId: "spending_categories",
  categoryId,
  name: categoryId,
  color: "#ff0000",
  icon: "coffee",
  parentId: null,
  spent,
});
const periodInsight = {
  currency: "USD",
  headline: { deltaVsPriorPct: 25 },
  groups: [{ categories: [category("Coffee", 60), category("Food", 20), category("Gas", 0)] }],
} as unknown as SpendingInsight;
const yearInsight = {
  currency: "USD",
  period: { months },
  byMonth: months.map((month, index) => ({
    month,
    spent: index < 2 ? 0 : 60,
    income: 0,
    saved: 0,
  })),
} as unknown as SpendingInsight;

const december = {
  start: new Date("2025-12-01T05:00:00Z"),
  end: new Date("2026-01-01T04:59:59Z"),
  days: 31,
  months: 1,
};

function renderSheet(onClose = vi.fn(), range = december) {
  render(
    <PrivacyProvider>
      <MemoryRouter>
        <PayeeInsightSheet
          row={{ payee: { id: "p-1", name: "Corner Cafe" }, amount: 80, count: 4 }}
          flow="spending"
          range={range}
          timezone="America/Toronto"
          onClose={onClose}
        />
      </MemoryRouter>
    </PrivacyProvider>,
  );
  return within(screen.getByRole("dialog"));
}

beforeEach(() => {
  mocks.requests = [];
  mocks.failed = [];
  mocks.usageFailed = false;
  mocks.refetch.mockReset();
  localStorage.clear();
});

it("shows the period, how it compares, a year by month and the categories", () => {
  const sheet = renderSheet();
  expect(sheet.getByText("Corner Cafe")).toBeInTheDocument();
  expect(sheet.getByText("Dec 1 – Dec 31, 2025")).toBeInTheDocument();
  expect(sheet.getByText("$80.00")).toBeInTheDocument();
  expect(sheet.getByText("4 transactions · $20.00 on average")).toBeInTheDocument();
  expect(sheet.getByText("25% more than the period before")).toBeInTheDocument();

  // The figures: the last twelve months, and all time.
  expect(sheet.getAllByText("Last 12 months")[0].parentElement).toHaveTextContent(
    "$600.00$50.00 a month",
  );
  expect(sheet.getByText("All time").parentElement).toHaveTextContent("$900.0040 transactions");
  const strip = sheet.getByRole("img", { name: "Activity in 10 of the last 12 months" });
  expect(strip.querySelector('[data-month="2025-01"]')).toHaveClass("bg-muted");
  expect(strip.querySelector('[data-month="2025-12"]')).toHaveClass("bg-chart-1");

  // Only categories with spending, the largest first.
  const items = sheet.getAllByRole("listitem");
  expect(items.map((item) => item.textContent)).toEqual(["Coffee$60.00", "Food$20.00"]);
  // Each with its category's icon.
  expect(items[0].querySelector('[data-slot="icon-tile"]')).toHaveStyle({ color: "#ff0000" });

  // Both reads are of this payee only; the year ends with the period.
  expect(mocks.requests.every((request) => request.payeeIds?.[0] === "p-1")).toBe(true);
  const year = mocks.requests.find((request) => !request.compare);
  expect(year?.startDate).toBe("2025-01-01T05:00:00.000Z");
  expect(year?.endDate).toBe("2026-01-01T04:59:59.000Z");
});

it("opens the period's transactions, and closes as it goes", async () => {
  const onClose = vi.fn();
  const sheet = renderSheet(onClose);
  const transactions = sheet.getByRole("link", { name: /4 transactions/ });
  expect(transactions).toHaveAttribute(
    "href",
    "/activities?tab=spending&payees=p-1&flows=spending&from=2025-12-01&to=2025-12-31",
  );
  expect(sheet.getAllByRole("link")).toHaveLength(1);
  await userEvent.click(transactions);
  expect(onClose).toHaveBeenCalledOnce();
});

it("closes from the header's own close button", async () => {
  const onClose = vi.fn();
  const sheet = renderSheet(onClose);
  const header = sheet.getByRole("button", { name: "Edit" }).parentElement!;
  await userEvent.click(within(header).getByRole("button", { name: "Close" }));
  expect(onClose).toHaveBeenCalledOnce();
});

it("edits the payee in its place, and comes back after", async () => {
  const sheet = renderSheet();
  await userEvent.click(sheet.getByRole("button", { name: "Edit" }));
  expect(screen.getByRole("dialog", { name: "Payee editor" })).toBeInTheDocument();
  expect(mocks.editor.mock.lastCall?.[0].payee).toMatchObject({ id: "p-1" });
  expect(screen.queryByText("4 transactions · $20.00 on average")).not.toBeInTheDocument();

  await userEvent.click(screen.getByRole("button", { name: "Close editor" }));
  expect(screen.getByText("4 transactions · $20.00 on average")).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Edit Corner Cafe" }));
  expect(screen.getByRole("dialog", { name: "Payee editor" })).toBeInTheDocument();
});

it("gives the start its year when the period spans years", () => {
  const sheet = renderSheet(vi.fn(), {
    start: new Date("2023-12-02T05:00:00Z"),
    end: new Date("2026-12-03T04:59:59Z"),
    days: 1097,
    months: 37,
  });
  expect(sheet.getByText("Dec 2, 2023 – Dec 2, 2026")).toBeInTheDocument();
});

it("says a figure could not load, keeps the ones that did, and reads it again", async () => {
  mocks.failed = ["year"];
  const sheet = renderSheet();
  expect(sheet.getByRole("alert")).toHaveTextContent("This payee's figures could not load.");
  // No figure waits for ever in its place, and what loaded stays.
  expect(sheet.getByText("Last 12 months").nextElementSibling).toHaveTextContent("—");
  expect(sheet.queryByRole("img")).not.toBeInTheDocument();
  expect(sheet.getByText("$80.00")).toBeInTheDocument();
  expect(sheet.getByText("Coffee")).toBeInTheDocument();
  expect(sheet.getByText("$900.00")).toBeInTheDocument();
  expect(sheet.getByRole("link", { name: "4 transactions" })).toBeInTheDocument();

  await userEvent.setup().click(sheet.getByRole("button", { name: "Retry" }));
  expect(mocks.refetch).toHaveBeenCalledOnce();
});

it("keeps the year's figures when only the period failed", () => {
  mocks.failed = ["period"];
  const sheet = renderSheet();
  expect(sheet.getByRole("alert")).toBeInTheDocument();
  expect(sheet.getByText("$80.00")).toBeInTheDocument();
  expect(sheet.getByRole("img")).toBeInTheDocument();
  expect(sheet.queryByText("Coffee")).not.toBeInTheDocument();
});

it("shows a dash for the period when neither insight loaded", () => {
  mocks.failed = ["period", "year"];
  const sheet = renderSheet();
  expect(sheet.getByRole("alert")).toBeInTheDocument();
  expect(sheet.getByText("Last 12 months").nextElementSibling).toHaveTextContent("—");
  expect(sheet.queryByText("$80.00")).not.toBeInTheDocument();
  // Usage is in the base currency, so it needs neither insight.
  expect(sheet.getByText("All time").nextElementSibling).toHaveTextContent("$900.00");
  expect(sheet.getByRole("link", { name: "4 transactions" })).toBeInTheDocument();
});

it("keeps the figures that loaded when only the all-time one failed", async () => {
  mocks.usageFailed = true;
  const sheet = renderSheet();
  expect(sheet.getByRole("alert")).toHaveTextContent("This payee's figures could not load.");
  expect(sheet.getByText("$80.00")).toBeInTheDocument();
  expect(sheet.getAllByText("Last 12 months").length).toBeGreaterThan(0);
  expect(sheet.getByText("All time").nextElementSibling).toHaveTextContent("—");

  await userEvent.setup().click(sheet.getByRole("button", { name: "Retry" }));
  expect(mocks.refetch).toHaveBeenCalledOnce();
});
