import { render, screen, waitFor, within } from "@/test/render";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { beforeEach, expect, it, vi } from "vitest";

import { PayeeSuggestionsDialog } from "./payee-suggestions";
import {
  findSuggestedPayeeRules,
  SuggestedPayeeRulesDialog,
  SuggestedPayeeRulesProvider,
} from "./suggested-payee-rules";

const mocks = vi.hoisted(() => ({
  accept: vi.fn(),
  undo: vi.fn(),
  matching: vi.fn(),
  rules: vi.fn(),
  preview: vi.fn(),
  create: vi.fn(),
  success: vi.fn(),
  error: vi.fn(),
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
  undoPayeeSuggestions: mocks.undo,
}));
vi.mock("../adapters/rules", () => ({
  listCategorizationRules: mocks.rules,
  previewCategorizationRuleCounts: mocks.preview,
  createCategorizationRule: mocks.create,
}));
vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ settings: { baseCurrency: "USD" } }),
}));
vi.mock("sonner", () => ({ toast: { error: mocks.error, success: mocks.success } }));

const matching = (suggestedPattern: string | null) => ({
  texts: [],
  unmatchedCount: 3,
  suggestedPattern,
  unmatchedExamples: [],
});

function wrapper({ children }: { children: ReactNode }) {
  return (
    <QueryClientProvider client={new QueryClient()}>
      <SuggestedPayeeRulesProvider>{children}</SuggestedPayeeRulesProvider>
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
  // The shop's rule would also match a transaction another payee has, and
  // the gym's one with no payee yet.
  mocks.preview.mockImplementation((rules: { payeeId: string }[]) =>
    Promise.resolve(
      rules.map(({ payeeId }) => ({
        matchCount: payeeId === "p-cafe" ? 4 : 5,
        otherPayeeCount: payeeId === "p-shop" ? 1 : 0,
        withoutPayeeCount: payeeId === "p-gym" ? 2 : 0,
        examples: [],
      })),
    ),
  );
  mocks.create.mockImplementation((rule: unknown) => Promise.resolve(rule));
});

const payee = (payeeId: string, transfer = false) => ({ payeeId, transfer });

it("suggests a rule only for payees with a suggestion that no rule sets yet", async () => {
  expect(
    await findSuggestedPayeeRules([
      payee("p-cafe"),
      payee("p-shop"),
      payee("p-gym"),
      payee("p-cafe", true),
    ]),
  ).toEqual([
    // A payee one transfer suggestion was accepted for keeps that flag.
    { payeeId: "p-cafe", pattern: "CORNER CAFE", transfer: true },
    { payeeId: "p-shop", pattern: "LAKE SHOP", transfer: false },
  ]);
  expect(mocks.matching).toHaveBeenCalledExactlyOnceWith(["p-cafe", "p-shop", "p-gym"]);

  // A rule naming a payee merged into the shop sets the shop.
  mocks.rules.mockResolvedValue([{ id: "r1", payeeId: "p-old-shop" }]);
  expect(await findSuggestedPayeeRules([payee("p-cafe"), payee("p-shop")])).toEqual([
    { payeeId: "p-cafe", pattern: "CORNER CAFE", transfer: false },
  ]);
});

const suggestion = (key: string, name: string, transfer = false) => ({
  key,
  name,
  transactionCount: 2,
  total: 10,
  missingRates: false,
  texts: [name.toUpperCase()],
  transfer,
  activityIds: [`${key}-1`, `${key}-2`],
});

it("suggests the rules after an accept and creates the ticked ones on one click", async () => {
  mocks.matching.mockResolvedValue({
    "p-cafe": matching("CORNER CAFE"),
    "p-shop": matching("LAKE SHOP"),
    "p-gym": matching("IRON GYM"),
  });
  mocks.accept.mockResolvedValue([
    { payeeId: "p-cafe", created: true, activityIds: ["a1", "a2"] },
    { payeeId: "p-shop", created: false, activityIds: ["a3"] },
    { payeeId: "p-gym", created: true, activityIds: ["a4"] },
  ]);
  const user = userEvent.setup();
  render(
    <PayeeSuggestionsDialog
      suggestions={[
        suggestion("cafe", "Corner Cafe"),
        suggestion("shop", "Lake Shop"),
        suggestion("gym", "Iron Gym"),
      ]}
      onClose={vi.fn()}
    />,
    { wrapper },
  );
  await user.click(screen.getByRole("button", { name: "Add to 6 transactions" }));
  await waitFor(() => expect(mocks.success).toHaveBeenCalledOnce());
  const [message, options] = mocks.success.mock.lastCall!;
  expect(message).toBe("Payee updated on 4 transactions");
  expect(options.cancel.label).toBe("Create rules…");
  expect(mocks.preview).not.toHaveBeenCalled();
  options.cancel.onClick();

  const dialog = await screen.findByRole("dialog", { name: "Create rules" });
  const cafe = await within(dialog).findByRole("checkbox", {
    name: "Create a rule for Corner Cafe",
  });
  const shop = within(dialog).getByRole("checkbox", { name: "Create a rule for Lake Shop" });
  const gym = within(dialog).getByRole("checkbox", { name: "Create a rule for Iron Gym" });
  await waitFor(() => expect(cafe).toBeChecked());
  // Rules that would change other transactions wait for the user's tick.
  expect(shop).not.toBeChecked();
  expect(gym).not.toBeChecked();
  // One request previews every rule, in order.
  expect(mocks.preview).toHaveBeenCalledOnce();
  expect(mocks.preview.mock.lastCall![0].map((rule: { payeeId: string }) => rule.payeeId)).toEqual([
    "p-cafe",
    "p-shop",
    "p-gym",
  ]);
  expect(within(dialog).getByText("Text contains “LAKE SHOP”: sets the payee")).toBeVisible();
  expect(within(dialog).getAllByText("Matches 5 transactions")).toHaveLength(2);
  expect(within(dialog).getByText("1 of them shows another payee.")).toBeVisible();
  expect(
    within(dialog).getByText("It also sets the payee on 2 transactions without one."),
  ).toBeVisible();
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
  // The rules would set the payees again, so Undo is not offered back.
  expect(mocks.success).toHaveBeenCalledTimes(2);
});

it("offers Undo again when the rules are closed without creating one", async () => {
  mocks.accept.mockResolvedValue([{ payeeId: "p-cafe", created: true, activityIds: ["a1"] }]);
  const user = userEvent.setup();
  render(
    <PayeeSuggestionsDialog suggestions={[suggestion("cafe", "Corner Cafe")]} onClose={vi.fn()} />,
    { wrapper },
  );
  await user.click(screen.getByRole("button", { name: "Add to 2 transactions" }));
  await waitFor(() => expect(mocks.success).toHaveBeenCalledOnce());
  mocks.success.mock.lastCall![1].cancel.onClick();

  const dialog = await screen.findByRole("dialog", { name: "Create rules" });
  await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(mocks.success).toHaveBeenCalledTimes(2));
  const [message, options] = mocks.success.mock.lastCall!;
  expect(message).toBe("Payee updated on 1 transaction");
  expect(options.action.label).toBe("Undo");
  expect(options.cancel.label).toBe("Create rules…");
  expect(mocks.create).not.toHaveBeenCalled();
  // It undoes what was accepted.
  options.action.onClick();
  await waitFor(() =>
    expect(mocks.undo).toHaveBeenCalledExactlyOnceWith([
      { payeeId: "p-cafe", created: true, activityIds: ["a1"] },
    ]),
  );
});

it("checks the rules again when they are reopened, with the app's cache", async () => {
  mocks.accept.mockResolvedValue([{ payeeId: "p-cafe", created: true, activityIds: ["a1"] }]);
  const user = userEvent.setup();
  const client = new QueryClient({
    defaultOptions: { queries: { staleTime: 5 * 60 * 1000, gcTime: 30 * 60 * 1000 } },
  });
  render(
    <PayeeSuggestionsDialog suggestions={[suggestion("cafe", "Corner Cafe")]} onClose={vi.fn()} />,
    {
      wrapper: ({ children }) => (
        <QueryClientProvider client={client}>
          <SuggestedPayeeRulesProvider>{children}</SuggestedPayeeRulesProvider>
        </QueryClientProvider>
      ),
    },
  );
  await user.click(screen.getByRole("button", { name: "Add to 2 transactions" }));
  await waitFor(() => expect(mocks.success).toHaveBeenCalledOnce());
  mocks.success.mock.lastCall![1].cancel.onClick();
  let dialog = await screen.findByRole("dialog", { name: "Create rules" });
  const name = { name: "Create a rule for Corner Cafe" };
  await waitFor(() => expect(within(dialog).getByRole("checkbox", name)).toBeChecked());
  await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(mocks.success).toHaveBeenCalledTimes(2));

  // A transaction without a payee arrives that the rule would also match.
  mocks.preview.mockResolvedValue([
    {
      matchCount: 5,
      otherPayeeCount: 0,
      withoutPayeeCount: 1,
      uncategorizedCount: 0,
      examples: [],
    },
  ]);
  mocks.success.mock.lastCall![1].cancel.onClick();
  dialog = await screen.findByRole("dialog", { name: "Create rules" });
  expect(
    await within(dialog).findByText("It also sets the payee on 1 transaction without one."),
  ).toBeVisible();
  expect(within(dialog).getByRole("checkbox", name)).not.toBeChecked();
  expect(mocks.preview).toHaveBeenCalledTimes(2);
});

it("offers no Undo after a rule request that failed, as it may have saved", async () => {
  mocks.accept.mockResolvedValue([{ payeeId: "p-cafe", created: true, activityIds: ["a1"] }]);
  mocks.create.mockRejectedValue(new Error("timed out"));
  const user = userEvent.setup();
  render(
    <PayeeSuggestionsDialog suggestions={[suggestion("cafe", "Corner Cafe")]} onClose={vi.fn()} />,
    { wrapper },
  );
  await user.click(screen.getByRole("button", { name: "Add to 2 transactions" }));
  await waitFor(() => expect(mocks.success).toHaveBeenCalledOnce());
  mocks.success.mock.lastCall![1].cancel.onClick();

  const dialog = await screen.findByRole("dialog", { name: "Create rules" });
  const cafe = await within(dialog).findByRole("checkbox", {
    name: "Create a rule for Corner Cafe",
  });
  await waitFor(() => expect(cafe).toBeChecked());
  await user.click(within(dialog).getByRole("button", { name: "Create 1 rule" }));
  await waitFor(() => expect(mocks.error).toHaveBeenCalledOnce());
  await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
  await waitFor(() =>
    expect(screen.queryByRole("dialog", { name: "Create rules" })).not.toBeInTheDocument(),
  );
  expect(mocks.success).toHaveBeenCalledOnce();
});

it("says nothing about rules when no accepted payee has a suggested rule", async () => {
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
          transfer: false,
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

it("leaves a payee whose texts only say money was moved unticked", async () => {
  render(
    <PayeeSuggestionsDialog
      suggestions={[suggestion("cafe", "Corner Cafe"), suggestion("ross", "Ross Smith", true)]}
      onClose={vi.fn()}
    />,
    { wrapper },
  );
  expect(screen.getByRole("checkbox", { name: "Include Corner Cafe" })).toBeChecked();
  expect(screen.getByRole("checkbox", { name: "Include Ross Smith" })).not.toBeChecked();
});

it("says to add again when the server timed out before it answered", async () => {
  mocks.accept.mockRejectedValue(
    Object.assign(new Error("timeout"), { httpStatus: 408, outcomeUnknown: true }),
  );
  const user = userEvent.setup();
  render(
    <PayeeSuggestionsDialog suggestions={[suggestion("cafe", "Corner Cafe")]} onClose={vi.fn()} />,
    { wrapper },
  );
  await user.click(screen.getByRole("button", { name: "Add to 2 transactions" }));
  await waitFor(() =>
    expect(mocks.error).toHaveBeenCalledWith(
      "Some payees may already be added. Add again to finish.",
    ),
  );
});

it("leaves the rules unticked and says so when their preview fails", async () => {
  mocks.preview.mockRejectedValue(new Error("payees unreadable"));
  render(
    <QueryClientProvider
      client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
    >
      <SuggestedPayeeRulesDialog
        suggestions={[
          { payeeId: "p-cafe", pattern: "CORNER CAFE", transfer: false },
          { payeeId: "p-shop", pattern: "LAKE SHOP", transfer: false },
        ]}
        onClose={vi.fn()}
      />
    </QueryClientProvider>,
  );
  await waitFor(() =>
    expect(screen.getAllByText("Couldn't check what it matches.")).toHaveLength(2),
  );
  expect(screen.getByRole("checkbox", { name: "Create a rule for Corner Cafe" })).not.toBeChecked();
  expect(screen.getByRole("checkbox", { name: "Create a rule for Lake Shop" })).not.toBeChecked();
  // The user can still tick one and create it.
  expect(screen.getByRole("button", { name: "Create 0 rules" })).toBeDisabled();
});

it("leaves out a payee that a rule set since the rules were suggested", async () => {
  mocks.accept.mockResolvedValue([
    { payeeId: "p-cafe", created: true, activityIds: ["a1"] },
    { payeeId: "p-shop", created: false, activityIds: ["a2"] },
  ]);
  const user = userEvent.setup();
  render(
    <PayeeSuggestionsDialog
      suggestions={[suggestion("cafe", "Corner Cafe"), suggestion("shop", "Lake Shop")]}
      onClose={vi.fn()}
    />,
    { wrapper },
  );
  await user.click(screen.getByRole("button", { name: "Add to 4 transactions" }));
  await waitFor(() => expect(mocks.success).toHaveBeenCalledOnce());
  mocks.success.mock.lastCall![1].cancel.onClick();
  let dialog = await screen.findByRole("dialog", { name: "Create rules" });
  await waitFor(() =>
    expect(
      within(dialog).getByRole("checkbox", { name: "Create a rule for Corner Cafe" }),
    ).toBeChecked(),
  );
  await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(mocks.success).toHaveBeenCalledTimes(2));

  // The cafe got a rule elsewhere before the review was reopened.
  mocks.rules.mockResolvedValue([{ id: "r1", payeeId: "p-cafe" }]);
  mocks.success.mock.lastCall![1].cancel.onClick();
  dialog = await screen.findByRole("dialog", { name: "Create rules" });
  await within(dialog).findByText("Text contains “LAKE SHOP”: sets the payee");
  expect(
    within(dialog).queryByRole("checkbox", { name: "Create a rule for Corner Cafe" }),
  ).not.toBeInTheDocument();
  expect(within(dialog).getByRole("button", { name: "Create 0 rules" })).toBeDisabled();
  expect(mocks.preview.mock.lastCall![0].map((rule: { payeeId: string }) => rule.payeeId)).toEqual([
    "p-shop",
  ]);
});

it("sends again only the rules a failed create did not save", async () => {
  const saved: string[] = [];
  mocks.rules.mockImplementation(() =>
    Promise.resolve(saved.map((payeeId) => ({ id: `r-${payeeId}`, payeeId }))),
  );
  mocks.preview.mockImplementation((rules: { payeeId: string }[]) =>
    Promise.resolve(
      rules.map(() => ({
        matchCount: 2,
        otherPayeeCount: 0,
        withoutPayeeCount: 0,
        uncategorizedCount: 0,
        examples: [],
      })),
    ),
  );
  let failed = false;
  mocks.create.mockImplementation((rule: { payeeId: string }) => {
    if (rule.payeeId === "p-shop" && !failed) {
      failed = true;
      return Promise.reject(new Error("database busy"));
    }
    saved.push(rule.payeeId);
    return Promise.resolve(rule);
  });
  const user = userEvent.setup();
  render(
    <QueryClientProvider client={new QueryClient()}>
      <SuggestedPayeeRulesDialog
        suggestions={[
          { payeeId: "p-cafe", pattern: "CORNER CAFE", transfer: false },
          { payeeId: "p-shop", pattern: "LAKE SHOP", transfer: false },
        ]}
        onClose={vi.fn()}
      />
    </QueryClientProvider>,
  );
  await user.click(await screen.findByRole("button", { name: "Create 2 rules" }));
  await waitFor(() => expect(mocks.error).toHaveBeenCalledOnce());

  // The cafe's rule was saved before the shop's failed: only the shop is left.
  await user.click(await screen.findByRole("button", { name: "Create 1 rule" }));
  await waitFor(() => expect(mocks.success).toHaveBeenCalledWith("1 rule created."));
  expect(mocks.create.mock.calls.map(([rule]) => rule.payeeId)).toEqual([
    "p-cafe",
    "p-shop",
    "p-shop",
  ]);
});

it("leaves the rule of a payee accepted from transfer texts unticked", async () => {
  mocks.matching.mockResolvedValue({
    "p-cafe": matching("CORNER CAFE"),
    "p-gym": matching("IRON GYM"),
  });
  mocks.preview.mockImplementation((rules: { payeeId: string }[]) =>
    Promise.resolve(
      rules.map(() => ({
        matchCount: 2,
        otherPayeeCount: 0,
        withoutPayeeCount: 0,
        uncategorizedCount: 0,
        examples: [],
      })),
    ),
  );
  mocks.accept.mockResolvedValue([
    { payeeId: "p-cafe", created: true, activityIds: ["cafe-1", "cafe-2"] },
    { payeeId: "p-gym", created: true, activityIds: ["gym-1"] },
  ]);
  const user = userEvent.setup();
  render(
    <PayeeSuggestionsDialog
      suggestions={[suggestion("cafe", "Corner Cafe"), suggestion("gym", "Iron Gym", true)]}
      onClose={vi.fn()}
    />,
    { wrapper },
  );
  // The user ticks the transfer suggestion on purpose.
  await user.click(screen.getByRole("checkbox", { name: "Include Iron Gym" }));
  await user.click(screen.getByRole("button", { name: "Add to 4 transactions" }));
  await waitFor(() => expect(mocks.success).toHaveBeenCalledOnce());
  mocks.success.mock.lastCall![1].cancel.onClick();

  const dialog = await screen.findByRole("dialog", { name: "Create rules" });
  const cafe = await within(dialog).findByRole("checkbox", {
    name: "Create a rule for Corner Cafe",
  });
  await waitFor(() => expect(cafe).toBeChecked());
  expect(
    within(dialog).getByRole("checkbox", { name: "Create a rule for Iron Gym" }),
  ).not.toBeChecked();
});
