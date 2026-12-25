import { render, screen, waitFor, within } from "@/test/render";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";

import { QueryKeys } from "@/lib/query-keys";

import type { CashActivity } from "../types/cash-activity";
import type { CategorizationRule } from "../types/rule";
import { useTransactionFollowUps } from "./transaction-follow-ups";

interface Button {
  label: string;
  onClick: () => void;
}
interface ToastOptions {
  id: string;
  action?: Button;
  cancel?: Button | false;
}
const mocks = vi.hoisted(() => {
  const toast = Object.assign(vi.fn<(title: string, options: unknown) => void>(), {
    dismiss: vi.fn(),
    success: vi.fn(),
    error: vi.fn(),
  });
  return {
    toast,
    search: vi.fn(),
    assignUncategorized: vi.fn(),
    listSimilarActivities: vi.fn(),
    setUnresolvedPayees: vi.fn(),
    createRule: vi.fn(),
    updateRule: vi.fn(),
    getRuleOffer: vi.fn(),
    rerunRules: vi.fn(),
    previewRule: vi.fn(),
  };
});
vi.mock("sonner", () => ({ toast: mocks.toast }));
vi.mock("../adapters/cash-activities", () => ({
  searchCashActivities: mocks.search,
  assignUncategorized: mocks.assignUncategorized,
}));
vi.mock("../adapters/payees", () => ({
  listSimilarActivities: mocks.listSimilarActivities,
  setUnresolvedPayees: mocks.setUnresolvedPayees,
  listPayees: () => Promise.resolve([{ id: "p-1", name: "Corner Cafe", mergedIds: [] }]),
}));
vi.mock("../adapters/rules", () => ({
  createCategorizationRule: mocks.createRule,
  updateCategorizationRule: mocks.updateRule,
  previewCategorizationRule: mocks.previewRule,
  getRuleOffer: mocks.getRuleOffer,
  rerunCategorizationRules: mocks.rerunRules,
}));
vi.mock("../hooks/use-spending-settings", () => ({
  useSpendingSettings: () => ({ accountIds: [] }),
}));
vi.mock("@/hooks/use-accounts", () => ({ useAccounts: () => ({ accounts: [] }) }));
vi.mock("@/hooks/use-taxonomies", () => ({
  useTaxonomy: (id: string | null) => ({
    data: {
      categories:
        id === "spending_categories"
          ? [
              { id: "c-custom", taxonomyId: id, name: "Coffee", color: "#000", sortOrder: 0 },
              { id: "c-other", taxonomyId: id, name: "Eating out", color: "#000", sortOrder: 1 },
            ]
          : [],
    },
  }),
}));
globalThis.ResizeObserver ??= class {
  observe() {}
  unobserve() {}
  disconnect() {}
} as typeof ResizeObserver;

const payee = { id: "p-1", name: "Corner Cafe" };
const coffee = { taxonomyId: "spending_categories", categoryId: "c-custom" };
const activity = (id: string, more: Partial<CashActivity> = {}) =>
  ({
    id,
    activityDate: "2026-11-03T12:00:00Z",
    description: `TEXT ${id}`,
    currency: "USD",
    netAmount: -5,
    cashFlowBucket: "spending",
    splits: [],
    payee,
    ...more,
  }) as CashActivity;

/** The transactions the app has: the changed one, then those the offer finds. */
function setActivities(changed: CashActivity, uncategorized: CashActivity[] = []) {
  mocks.search.mockImplementation(({ activityIds }: { activityIds?: string[] }) => {
    const items = activityIds ? [changed] : uncategorized;
    return Promise.resolve({ items, totalCount: items.length });
  });
}

function setup() {
  const client = new QueryClient();
  const invalidate = vi.spyOn(client, "invalidateQueries");
  let followUps!: ReturnType<typeof useTransactionFollowUps>;
  function Screen() {
    followUps = useTransactionFollowUps();
    return followUps.dialogs;
  }
  const { unmount } = render(
    <QueryClientProvider client={client}>
      <Screen />
    </QueryClientProvider>,
  );
  return {
    user: userEvent.setup(),
    unmount,
    offerCategory: () => act(() => followUps.offerCategory("changed", coffee)),
    offerPayee: () => act(() => followUps.offerPayee("changed")),
    refreshed: () => invalidate.mock.calls.map(([filters]) => filters?.queryKey?.[0]),
  };
}
const offered = () => mocks.toast.mock.lastCall as [string, ToastOptions] | undefined;

const rule = (id: string, more: Partial<CategorizationRule> = {}): CategorizationRule => ({
  id,
  name: id,
  pattern: "CAFE",
  matchType: "contains",
  taxonomyId: "spending_categories",
  categoryId: "c-other",
  priority: 5,
  isGlobal: true,
  createdAt: "",
  updatedAt: "",
  ...more,
});

beforeEach(() => {
  vi.clearAllMocks();
  mocks.getRuleOffer.mockResolvedValue({
    winningRule: null,
    ownRule: null,
    priority: 0,
    text: null,
  });
  mocks.rerunRules.mockResolvedValue(0);
  mocks.previewRule.mockResolvedValue({
    matchCount: 0,
    otherPayeeCount: 0,
    withoutPayeeCount: 0,
    uncategorizedCount: 0,
    examples: [],
  });
});

it("offers a category for the payee's other uncategorized rows of its direction", async () => {
  setActivities(activity("changed"), [
    activity("changed"),
    activity("a"),
    activity("b"),
    activity("income", { cashFlowBucket: "income" }),
    activity("split", { splits: [{ id: "s" }] as CashActivity["splits"] }),
  ]);
  mocks.assignUncategorized.mockResolvedValue(1);
  const { user, offerCategory, refreshed } = setup();
  await offerCategory();
  expect(mocks.search).toHaveBeenLastCalledWith({
    payeeIds: ["p-1"],
    status: "uncategorized",
    limit: 1000,
  });
  expect(mocks.assignUncategorized).not.toHaveBeenCalled();
  const cancel = offered()?.[1].cancel as Button;
  expect(cancel.label).toBe("Apply to 2 others");

  act(() => cancel.onClick());
  const dialog = within(await screen.findByRole("dialog"));
  expect(dialog.getByText("Choose Coffee for these transactions?")).toBeInTheDocument();
  expect(dialog.getAllByRole("listitem").map((row) => row.textContent)).toEqual([
    expect.stringContaining("TEXT a"),
    expect.stringContaining("TEXT b"),
  ]);

  await user.click(dialog.getByRole("button", { name: "Apply to 2" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  expect(mocks.assignUncategorized).toHaveBeenCalledExactlyOnceWith([
    { activityId: "a", ...coffee },
    { activityId: "b", ...coffee },
  ]);
  // One was categorized while the offer was open.
  expect(mocks.toast.success).toHaveBeenCalledExactlyOnceWith(expect.stringContaining("1"), {
    description: "1 changed in the meantime and was skipped.",
  });
  expect(refreshed()).toContain(QueryKeys.SPENDING_TRANSACTIONS);
});

it("offers a rule for the payee, to review before it is saved", async () => {
  setActivities(activity("changed"));
  mocks.createRule.mockRejectedValueOnce(new Error("offline")).mockResolvedValueOnce({});
  const { user, offerCategory, refreshed } = setup();
  await offerCategory();
  const options = offered()?.[1];
  expect(options?.cancel).toBe(false);
  act(() => options?.action?.onClick());

  const dialog = within(await screen.findByRole("dialog"));
  expect(dialog.getByRole("textbox", { name: /name/i })).toHaveValue("Corner Cafe");
  expect(await dialog.findByText("Corner Cafe")).toBeInTheDocument();
  expect(mocks.createRule).not.toHaveBeenCalled();
  const save = dialog.getByRole("button", { name: /Create|Add|Save/ });
  await user.click(save);
  await waitFor(() => expect(mocks.createRule).toHaveBeenCalledOnce());
  // It stays open when the save fails.
  expect(screen.getByRole("dialog")).toBeInTheDocument();
  await user.click(save);
  await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  expect(mocks.createRule.mock.lastCall?.[0]).toMatchObject({
    name: "Corner Cafe",
    matchType: "payee",
    matchPayeeId: "p-1",
    payeeId: null,
    pattern: "",
    ...coffee,
  });
  // The list then shows the transactions the rule categorized.
  expect(mocks.rerunRules).toHaveBeenCalledExactlyOnceWith(true);
  await waitFor(() => expect(refreshed()).toContain(QueryKeys.SPENDING_TRANSACTIONS));
});

it("offers to update the payee's own rule, keeping its conditions", async () => {
  setActivities(activity("changed"), [activity("a")]);
  const own = rule("Cafe rule", { amountOp: "lt", amountValue: 20 });
  mocks.getRuleOffer.mockResolvedValue({ winningRule: own, ownRule: own, priority: 5, text: null });
  mocks.updateRule.mockResolvedValue({});
  const { user, offerCategory } = setup();
  await offerCategory();
  const [message, options] = offered()!;
  expect(message).toBe('The rule "Cafe rule" sets Eating out.');
  expect(options.action?.label).toBe("Update the rule");
  expect((options.cancel as Button).label).toBe("Apply to 1 other");

  act(() => options.action?.onClick());
  const dialog = within(await screen.findByRole("dialog"));
  expect(mocks.updateRule).not.toHaveBeenCalled();
  await user.click(dialog.getByRole("button", { name: "Update rule" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  expect(mocks.createRule).not.toHaveBeenCalled();
  expect(mocks.updateRule).toHaveBeenCalledExactlyOnceWith(
    "Cafe rule",
    expect.objectContaining({
      name: "Cafe rule",
      pattern: "CAFE",
      matchType: "contains",
      amountOp: "lt",
      amountValue: 20,
      priority: 5,
      ...coffee,
    }),
  );
});

it("offers to raise the payee's own rule over the one used before it", async () => {
  setActivities(activity("changed"));
  mocks.getRuleOffer.mockResolvedValue({
    winningRule: rule("Restaurants", { priority: 90 }),
    ownRule: rule("Cafe rule"),
    priority: 91,
    text: null,
  });
  const { offerCategory } = setup();
  await offerCategory();
  const [message, options] = offered()!;
  expect(message).toBe('The rule "Restaurants" is used before "Cafe rule".');
  expect(options.action?.label).toBe("Update the rule");
  act(() => options.action?.onClick());
  const dialog = within(await screen.findByRole("dialog"));
  expect(dialog.getByRole("spinbutton")).toHaveValue(91);
});

it("offers an exception to a rule that is not the payee's own", async () => {
  setActivities(activity("changed"));
  mocks.getRuleOffer.mockResolvedValue({
    winningRule: rule("Restaurants", { priority: 90, isGlobal: false, accountId: "acct-1" }),
    ownRule: null,
    priority: 91,
    text: null,
  });
  mocks.createRule.mockResolvedValue({});
  const { user, offerCategory } = setup();
  await offerCategory();
  const [message, options] = offered()!;
  expect(message).toBe('The rule "Restaurants" sets Eating out.');
  expect(options.action?.label).toBe("Make an exception");

  act(() => options.action?.onClick());
  const dialog = within(await screen.findByRole("dialog"));
  const note = 'Priority 91, so it is used before "Restaurants".';
  expect(dialog.getByText(note)).toBeInTheDocument();
  await user.click(dialog.getByRole("button", { name: "Create rule" }));
  await waitFor(() => expect(mocks.createRule).toHaveBeenCalledOnce());
  expect(mocks.updateRule).not.toHaveBeenCalled();
  expect(mocks.createRule.mock.lastCall?.[0]).toMatchObject({
    name: "Corner Cafe",
    matchType: "payee",
    matchPayeeId: "p-1",
    priority: 91,
    isGlobal: false,
    accountId: "acct-1",
    ...coffee,
  });
});

it("offers no rule when none is needed, only the payee's other transactions", async () => {
  mocks.getRuleOffer.mockResolvedValue(null);
  setActivities(activity("changed"));
  const { offerCategory } = setup();
  await offerCategory();
  expect(mocks.toast).not.toHaveBeenCalled();
  expect(mocks.toast.dismiss).toHaveBeenCalledWith("category-follow-up");

  setActivities(activity("changed"), [activity("a")]);
  await offerCategory();
  expect(offered()?.[1].action?.label).toBe("Apply to 1 other");
  expect(offered()?.[1].cancel).toBe(false);
});

it("offers a rule for the bank text of a transaction without a payee", async () => {
  setActivities(activity("changed", { payee: null }), [activity("a")]);
  const text = { pattern: "CORNER COFFEE", name: "Corner Coffee" };
  mocks.getRuleOffer.mockResolvedValue({ winningRule: null, ownRule: null, priority: 0, text });
  mocks.createRule.mockResolvedValue({});
  const { user, offerCategory } = setup();
  await offerCategory();
  const [message, options] = offered()!;
  expect(message).toBe('Always use Coffee for "CORNER COFFEE"?');
  expect(options.action?.label).toBe("Create a rule");
  // The rule covers the others, which have no payee to find them by.
  expect(options.cancel).toBe(false);
  expect(mocks.search).toHaveBeenCalledOnce();

  act(() => options.action?.onClick());
  const dialog = within(await screen.findByRole("dialog"));
  expect(mocks.createRule).not.toHaveBeenCalled();
  await user.click(dialog.getByRole("button", { name: "Create rule" }));
  await waitFor(() => expect(mocks.createRule).toHaveBeenCalledOnce());
  expect(mocks.createRule.mock.lastCall?.[0]).toMatchObject({
    name: "Corner Coffee",
    matchType: "contains",
    pattern: "CORNER COFFEE",
    matchPayeeId: null,
    payeeId: null,
    priority: 0,
    ...coffee,
  });
});

it("makes an exception for the bank text when another rule decides", async () => {
  setActivities(activity("changed", { payee: null }));
  mocks.getRuleOffer.mockResolvedValue({
    winningRule: rule("Restaurants", { priority: 90 }),
    ownRule: null,
    priority: 91,
    text: { pattern: "CORNER COFFEE", name: "Corner Coffee" },
  });
  mocks.createRule.mockResolvedValue({});
  const { user, offerCategory } = setup();
  await offerCategory();
  const [message, options] = offered()!;
  expect(message).toBe('The rule "Restaurants" sets Eating out.');
  expect(options.action?.label).toBe("Make an exception");
  act(() => options.action?.onClick());
  const dialog = within(await screen.findByRole("dialog"));
  await user.click(dialog.getByRole("button", { name: "Create rule" }));
  await waitFor(() => expect(mocks.createRule).toHaveBeenCalledOnce());
  expect(mocks.createRule.mock.lastCall?.[0]).toMatchObject({
    matchType: "contains",
    pattern: "CORNER COFFEE",
    priority: 91,
  });
});

it("offers nothing when there is no rule or payee, or when it cannot look", async () => {
  mocks.getRuleOffer.mockResolvedValue(null);
  setActivities(activity("changed", { payee: null }), [activity("a")]);
  mocks.listSimilarActivities.mockResolvedValue([activity("a")]);
  const { offerCategory, offerPayee } = setup();
  await offerCategory();
  await offerPayee();
  mocks.search.mockRejectedValue(new Error("offline"));
  await offerCategory();
  await offerPayee();

  setActivities(activity("changed"));
  mocks.listSimilarActivities.mockResolvedValue([]);
  await offerPayee();
  expect(mocks.toast).not.toHaveBeenCalled();
  expect(mocks.toast.error).not.toHaveBeenCalled();
  // An offer of an earlier change goes, as it no longer fits.
  expect(mocks.toast.dismiss).toHaveBeenCalledWith("category-follow-up");
  expect(mocks.toast.dismiss).toHaveBeenCalledWith("payee-follow-up");
});

it("offers a payee for similar rows, and can be tried again", async () => {
  setActivities(activity("changed"));
  mocks.listSimilarActivities.mockResolvedValue([activity("a"), activity("b")]);
  mocks.setUnresolvedPayees.mockRejectedValueOnce(new Error("offline")).mockResolvedValueOnce(2);
  const { user, offerPayee } = setup();
  await offerPayee();
  expect(offered()?.[0]).toBe("2 similar transactions have no payee.");
  // Replaced in place: a dismissal by ID would also take the new offer away.
  expect(mocks.toast.dismiss).not.toHaveBeenCalled();
  act(() => offered()?.[1].action?.onClick());
  const apply = await screen.findByRole("button", { name: "Apply to 2" });
  await user.click(apply);
  await waitFor(() => expect(mocks.toast.error).toHaveBeenCalledOnce());
  await user.click(apply);
  await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  expect(mocks.setUnresolvedPayees.mock.calls).toEqual([
    [["a", "b"], "p-1"],
    [["a", "b"], "p-1"],
  ]);
  expect(mocks.toast.success).toHaveBeenCalledExactlyOnceWith(expect.any(String), {
    description: undefined,
  });
});

it("takes the offers away with the screen", () => {
  const { unmount } = setup();
  mocks.toast.dismiss.mockClear();
  unmount();
  expect(mocks.toast.dismiss).toHaveBeenCalledWith("category-follow-up");
  expect(mocks.toast.dismiss).toHaveBeenCalledWith("payee-follow-up");
});
