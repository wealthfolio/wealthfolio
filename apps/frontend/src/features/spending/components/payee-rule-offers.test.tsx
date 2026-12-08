import { render, screen, waitFor, within } from "@/test/render";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { beforeEach, expect, it, vi } from "vitest";

import { findPayeeRuleOffers, PayeeRuleOffersProvider } from "./payee-rule-offers";
import { PayeeSuggestionsDialog } from "./payee-suggestions";

const mocks = vi.hoisted(() => ({
  accept: vi.fn(),
  matching: vi.fn(),
  rules: vi.fn(),
  preview: vi.fn(),
  create: vi.fn(),
  success: vi.fn(),
}));
vi.mock("../adapters/payees", () => ({
  listPayees: () =>
    Promise.resolve([
      { id: "p-cafe", name: "Corner Cafe", mergedIds: [] },
      { id: "p-shop", name: "Lake Shop", mergedIds: ["p-old-shop"] },
      { id: "p-gym", name: "Iron Gym", mergedIds: [] },
    ]),
  listPayeeBrands: () => Promise.resolve([]),
  getPayeesMatching: mocks.matching,
  acceptPayeeSuggestions: mocks.accept,
  undoPayeeSuggestions: vi.fn(),
}));
vi.mock("../adapters/rules", () => ({
  listCategorizationRules: mocks.rules,
  previewCategorizationRule: mocks.preview,
  createCategorizationRule: mocks.create,
}));
vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ settings: { baseCurrency: "USD" } }),
}));
vi.mock("sonner", () => ({ toast: { error: vi.fn(), success: mocks.success } }));

const matching = (suggestedPattern: string | null) => ({
  texts: [],
  unmatchedCount: 3,
  suggestedPattern,
  unmatchedExamples: [],
});

function wrapper({ children }: { children: ReactNode }) {
  return (
    <QueryClientProvider client={new QueryClient()}>
      <PayeeRuleOffersProvider>{children}</PayeeRuleOffersProvider>
    </QueryClientProvider>
  );
}

beforeEach(() => {
  vi.clearAllMocks();
  mocks.rules.mockResolvedValue([]);
  mocks.matching.mockResolvedValue({
    "p-cafe": matching("CORNER CAFE"),
    "p-shop": matching("LAKE SHOP"),
    "p-gym": matching(null),
  });
  // The shop's rule would also match a transaction another payee has.
  mocks.preview.mockImplementation(({ payeeId }: { payeeId: string }) =>
    Promise.resolve({
      matchCount: payeeId === "p-cafe" ? 4 : 5,
      otherPayeeCount: payeeId === "p-cafe" ? 0 : 1,
      examples: [],
    }),
  );
  mocks.create.mockImplementation((rule: unknown) => Promise.resolve(rule));
});

it("offers a rule only for payees with an offer that no rule sets yet", async () => {
  expect(await findPayeeRuleOffers(["p-cafe", "p-shop", "p-gym", "p-cafe"])).toEqual([
    { payeeId: "p-cafe", pattern: "CORNER CAFE" },
    { payeeId: "p-shop", pattern: "LAKE SHOP" },
  ]);
  expect(mocks.matching).toHaveBeenCalledExactlyOnceWith(["p-cafe", "p-shop", "p-gym"]);

  // A rule naming a payee merged into the shop sets the shop.
  mocks.rules.mockResolvedValue([{ id: "r1", payeeId: "p-old-shop" }]);
  expect(await findPayeeRuleOffers(["p-cafe", "p-shop"])).toEqual([
    { payeeId: "p-cafe", pattern: "CORNER CAFE" },
  ]);
});

it("offers the rules after an accept and creates the ticked ones on one click", async () => {
  mocks.accept.mockResolvedValue([
    { payeeId: "p-cafe", created: true, activityIds: ["a1", "a2"] },
    { payeeId: "p-shop", created: false, activityIds: ["a3"] },
  ]);
  const user = userEvent.setup();
  const suggestion = (key: string, name: string) => ({
    key,
    name,
    transactionCount: 2,
    total: 10,
    missingRates: false,
    texts: [name.toUpperCase()],
    activityIds: [`${key}-1`, `${key}-2`],
  });
  render(
    <PayeeSuggestionsDialog
      suggestions={[suggestion("cafe", "Corner Cafe"), suggestion("shop", "Lake Shop")]}
      onClose={vi.fn()}
    />,
    { wrapper },
  );
  await user.click(screen.getByRole("button", { name: "Add to 4 transactions" }));
  await waitFor(() => expect(mocks.success).toHaveBeenCalledOnce());
  const [message, options] = mocks.success.mock.lastCall!;
  expect(message).toBe("Payee updated on 3 transactions");
  expect(options.cancel.label).toBe("Create rules…");
  expect(mocks.preview).not.toHaveBeenCalled();
  options.cancel.onClick();

  const dialog = await screen.findByRole("dialog", { name: "Create rules" });
  const cafe = await within(dialog).findByRole("checkbox", {
    name: "Create a rule for Corner Cafe",
  });
  const shop = within(dialog).getByRole("checkbox", { name: "Create a rule for Lake Shop" });
  await waitFor(() => expect(cafe).toBeChecked());
  expect(shop).not.toBeChecked();
  expect(within(dialog).getByText("Text contains “LAKE SHOP”: sets the payee")).toBeVisible();
  expect(within(dialog).getByText("Matches 5 transactions")).toBeVisible();
  expect(within(dialog).getByText("1 of them shows another payee.")).toBeVisible();
  expect(mocks.create).not.toHaveBeenCalled();

  await user.click(within(dialog).getByRole("button", { name: "Create 1 rule" }));
  await waitFor(() => expect(mocks.success).toHaveBeenLastCalledWith("1 rule created."));
  expect(mocks.create).toHaveBeenCalledExactlyOnceWith(
    expect.objectContaining({
      name: "Corner Cafe",
      pattern: "CORNER CAFE",
      matchType: "contains",
      payeeId: "p-cafe",
      categoryId: null,
      isGlobal: true,
    }),
  );
  await waitFor(() =>
    expect(screen.queryByRole("dialog", { name: "Create rules" })).not.toBeInTheDocument(),
  );
});

it("says nothing about rules when no accepted payee has an offer", async () => {
  mocks.accept.mockResolvedValue([{ payeeId: "p-gym", created: true, activityIds: ["a1"] }]);
  const user = userEvent.setup();
  render(
    <PayeeSuggestionsDialog
      suggestions={[
        {
          key: "gym",
          name: "Iron Gym",
          transactionCount: 1,
          total: 10,
          missingRates: false,
          texts: ["IRON GYM"],
          activityIds: ["a1"],
        },
      ]}
      onClose={vi.fn()}
    />,
    { wrapper },
  );
  await user.click(screen.getByRole("button", { name: "Add to 1 transaction" }));
  await waitFor(() => expect(mocks.success).toHaveBeenCalledOnce());
  expect(mocks.success.mock.lastCall![1].cancel).toBeUndefined();
});
