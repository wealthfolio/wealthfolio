import { act, renderHook } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";

import { getCurrentValuation } from "@/adapters";
import { toast } from "@wealthfolio/ui/components/ui/use-toast";

import { useAccountOrder } from "./use-account-order";

const mocks = vi.hoisted(() => ({
  order: undefined as string[] | undefined,
  updateSettings: vi.fn(),
}));
vi.mock("@/adapters", () => ({ getCurrentValuation: vi.fn() }));
vi.mock("@/hooks/use-accounts", () => ({
  useAccounts: () => ({
    accounts: ["Checking", "RRSP", "Savings", "Brokerage"].map((id) => ({ id })),
  }),
}));
vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({
    settings: { accountOrder: mocks.order },
    updateSettings: mocks.updateSettings,
  }),
}));
vi.mock("@wealthfolio/ui/components/ui/use-toast", () => ({ toast: vi.fn() }));

const values = { Brokerage: 9000, RRSP: 6000, Checking: 2000, Savings: 1000 };

beforeEach(() => {
  vi.clearAllMocks();
  mocks.order = undefined;
  vi.mocked(getCurrentValuation).mockResolvedValue({
    accounts: Object.entries(values).map(([accountId, totalValueBase]) => ({
      accountId,
      totalValueBase,
    })),
  } as never);
});

async function save(reordered: string[]) {
  const { result } = renderHook(() => useAccountOrder());
  await act(() => result.current.saveOrder(reordered));
  return mocks.updateSettings.mock.calls[0][0].accountOrder as string[];
}

it("leaves the dashboard's other accounts where they were when nothing was saved", async () => {
  expect(await save(["Savings", "Checking"])).toEqual(["Brokerage", "RRSP", "Savings", "Checking"]);
});

// The dashboard leaves cards out, so a card that moves must not move anything there.
it.each([
  ["new", ["Checking", "RRSP", "Savings", "Brokerage"]],
  ["already placed", ["Checking", "RRSP", "Savings", "Brokerage", "Visa"]],
])("moves only the card when it is put first (%s)", async (_, saved) => {
  mocks.order = saved;
  const order = await save(["Visa", "Checking", "Savings"]);
  expect(order.filter((id) => id !== "Visa")).toEqual(["Checking", "RRSP", "Savings", "Brokerage"]);
  expect(order.filter((id) => ["Visa", "Checking", "Savings"].includes(id))).toEqual([
    "Visa",
    "Checking",
    "Savings",
  ]);
});

it("keeps cards where the list puts them, between and after bank accounts", async () => {
  mocks.order = ["Checking", "RRSP", "Savings", "Brokerage"];
  const list = ["Savings", "Visa", "Travel", "Checking", "Store"];
  const order = await save(list);
  expect(order.filter((id) => list.includes(id))).toEqual(list);
  expect(order.filter((id) => !["Visa", "Travel", "Store"].includes(id))).toEqual([
    "Savings",
    "RRSP",
    "Checking",
    "Brokerage",
  ]);
});

it("keeps saved places, hidden accounts included, and adds the unsaved after them", async () => {
  mocks.order = ["Checking", "hidden", "Savings"];
  expect(await save(["Savings", "Checking"])).toEqual([
    "Savings",
    "hidden",
    "Checking",
    "Brokerage",
    "RRSP",
  ]);
});

it("needs no values when every account is in the list being reordered", async () => {
  await save(["RRSP", "Checking", "Brokerage", "Savings"]);
  expect(getCurrentValuation).not.toHaveBeenCalled();
});

it("reports an order it could not work out, and saves nothing", async () => {
  vi.mocked(getCurrentValuation).mockRejectedValue(new Error("offline"));
  const { result } = renderHook(() => useAccountOrder());
  await expect(result.current.saveOrder(["Savings", "Checking"])).rejects.toThrow("offline");
  expect(toast).toHaveBeenCalledOnce();
  expect(mocks.updateSettings).not.toHaveBeenCalled();
});
