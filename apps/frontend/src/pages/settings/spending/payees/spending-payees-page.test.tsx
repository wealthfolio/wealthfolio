import { act, render, screen, waitFor, within } from "@/test/render";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { toast } from "sonner";
import { beforeEach, expect, it, vi } from "vitest";

import type { Payee, PayeeSuggestion, PayeeUsage } from "@/features/spending/types/payee";
import type { CategorizationRule } from "@/features/spending/types/rule";
import { entityImageRegistry } from "@/lib/entity-image-registry";
import { QueryKeys } from "@/lib/query-keys";
import {
  PayeeSuggestionsCallout,
  PayeeSuggestionsDialog,
  undoRequests,
} from "@/features/spending/components/payee-suggestions";
import SpendingPayeesPage from "./spending-payees-page";

const mocks = vi.hoisted(() => ({
  payees: [] as unknown[],
  suggestions: [] as unknown[],
  lookalikes: [] as unknown[],
  acceptSuggestions: vi.fn(),
  undoSuggestions: vi.fn(),
  searchActivities: vi.fn(),
  usage: vi.fn(),
  matching: vi.fn(),
  createPayee: vi.fn(),
  updatePayee: vi.fn(),
  mergePayee: vi.fn(),
  deletePayee: vi.fn(),
  setEntityImage: vi.fn(),
  deleteEntityImage: vi.fn(),
  rules: [] as unknown[],
  createRule: vi.fn(),
  previewRule: vi.fn(),
  updateRule: vi.fn(),
  deleteRule: vi.fn(),
}));
vi.mock("@/features/spending/hooks/use-rule-form-options", () => ({
  useRuleFormOptions: () => ({ categoryOptions: [], accountOptions: [] }),
}));
vi.mock("@/adapters", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/adapters")>()),
  getEntityImage: () => Promise.resolve(null),
  listEntityImages: () => Promise.resolve([]),
  setEntityImage: mocks.setEntityImage,
  deleteEntityImage: mocks.deleteEntityImage,
}));
vi.mock("@/lib/normalize-entity-image", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/normalize-entity-image")>()),
  normalizeEntityImage: () =>
    Promise.resolve({
      mimeType: "image/png",
      blob: new Blob(["x"]),
      width: 256,
      height: 256,
      dataBase64: "LOGO",
      dataUri: "data:image/png;base64,LOGO",
    }),
}));
vi.mock("@/features/spending/adapters/payees", () => ({
  listPayees: () => Promise.resolve(mocks.payees),
  getPayeeUsage: () => mocks.usage(),
  getPayeeSuggestions: () => Promise.resolve(mocks.suggestions),
  getLookalikePayees: () => Promise.resolve(mocks.lookalikes),
  getPayeeMatching: (id: string) => mocks.matching(id),
  acceptPayeeSuggestions: mocks.acceptSuggestions,
  undoPayeeSuggestions: mocks.undoSuggestions,
  listPayeeBrands: () =>
    Promise.resolve([
      { key: "netflix", name: "Netflix", logo: "NFLX" },
      { key: "ikea", name: "IKEA" },
    ]),
  createPayee: mocks.createPayee,
  updatePayee: mocks.updatePayee,
  mergePayee: mocks.mergePayee,
  deletePayee: mocks.deletePayee,
}));
vi.mock("@/features/spending/adapters/cash-activities", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/features/spending/adapters/cash-activities")>()),
  searchCashActivities: mocks.searchActivities,
}));
vi.mock("@/features/spending/adapters/rules", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/features/spending/adapters/rules")>()),
  listCategorizationRules: () => Promise.resolve(mocks.rules),
  createCategorizationRule: mocks.createRule,
  previewCategorizationRule: mocks.previewRule,
  updateCategorizationRule: mocks.updateRule,
  deleteCategorizationRule: mocks.deleteRule,
}));
vi.mock("@/features/spending/hooks/use-spending-settings", () => ({
  useSpendingSettings: () => ({ isEnabled: true, isLoading: false }),
}));
vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ settings: { baseCurrency: "USD" } }),
}));
globalThis.ResizeObserver ??= class {
  observe() {}
  unobserve() {}
  disconnect() {}
} as typeof ResizeObserver;
HTMLElement.prototype.scrollIntoView ??= () => undefined;

const payee = (id: string, name: string, more: Partial<Payee> = {}): Payee => ({
  id,
  name,
  mergedIds: [],
  ...more,
});
const usageOf = (payeeId: string, transactionCount: number): PayeeUsage => ({
  payeeId,
  transactionCount,
  spent: 120,
  income: 15,
  lastDate: "2026-11-03T12:00:00Z",
  importedNames: ["NFLX*SUB 866", "NETFLIX.COM"],
  missingRates: true,
});

function renderPage() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const invalidate = vi.spyOn(client, "invalidateQueries");
  const refresh = () =>
    act(() => client.refetchQueries({ queryKey: [QueryKeys.SPENDING_PAYEES], exact: true }));
  render(
    <QueryClientProvider client={client}>
      <MemoryRouter>
        <SpendingPayeesPage />
      </MemoryRouter>
    </QueryClientProvider>,
  );
  const refreshed = () =>
    new Set(invalidate.mock.calls.map(([filters]) => filters?.queryKey?.[0] as string));
  return { user: userEvent.setup(), refreshed, refresh };
}

beforeEach(() => {
  vi.clearAllMocks();
  entityImageRegistry.reset();
  localStorage.clear();
  mocks.payees = [
    payee("p-1", "Netflix", { brandKey: "netflix", brandLogo: "NFLX", mergedIds: ["p-old"] }),
    payee("p-2", "Corner Cafe", { icon: "Coffee", color: "#ef4444" }),
  ];
  mocks.usage.mockResolvedValue([usageOf("p-1", 12)]);
  mocks.matching.mockResolvedValue({
    texts: [],
    unmatchedCount: 0,
    suggestedPattern: null,
    unmatchedExamples: [],
  });
  mocks.suggestions = [];
  mocks.lookalikes = [];
  mocks.rules = [];
  mocks.previewRule.mockResolvedValue({
    matchCount: 0,
    otherPayeeCount: 0,
    withoutPayeeCount: 0,
    examples: [],
  });
  for (const fn of [
    mocks.createPayee,
    mocks.updatePayee,
    mocks.mergePayee,
    mocks.deletePayee,
    mocks.createRule,
    mocks.updateRule,
    mocks.deleteRule,
  ]) {
    fn.mockResolvedValue(undefined);
  }
});

// Goes through three dialogs: over 2 s alone, near 5 s in a full parallel run.
it("lists the rules that set a payee in its sheet, and adds, edits and removes them there", async () => {
  const rule = (id: string, pattern: string, more: Partial<CategorizationRule>) =>
    ({
      id,
      name: id,
      pattern,
      matchType: "contains",
      priority: 0,
      isGlobal: true,
      ...more,
    }) as CategorizationRule;
  mocks.rules = [
    rule("r-merged", "NFLX", { payeeId: "p-old" }),
    // The same pattern in one account: its name and account tell it apart.
    rule("r-account", "NFLX", { payeeId: "p-1", isGlobal: false, accountId: "acc-1" }),
    rule("r-other", "CORNER", { matchType: "starts_with", payeeId: "p-2" }),
    rule("r-category", "STREAMING", { taxonomyId: "spending_categories", categoryId: "c" }),
  ];
  const { user } = renderPage();
  await user.click(await screen.findByRole("button", { name: /Netflix/ }));
  const sheet = within(await screen.findByRole("dialog"));
  expect(await sheet.findByText("r-merged")).toBeInTheDocument();
  expect(sheet.getByText("r-account")).toBeInTheDocument();
  expect(sheet.getByLabelText("Only applies to Unknown account")).toBeInTheDocument();
  expect(sheet.getAllByText("NFLX")).toHaveLength(2);
  expect(sheet.queryByText("CORNER")).not.toBeInTheDocument();
  expect(sheet.queryByText("STREAMING")).not.toBeInTheDocument();

  const [merged] = sheet.getAllByRole("button", { name: "Rule actions" });
  await user.click(merged);
  await user.click(await screen.findByRole("menuitem", { name: "Edit" }));
  const edit = within(await screen.findByRole("dialog", { name: "Edit rule" }));
  await user.clear(edit.getByLabelText("Pattern"));
  await user.type(edit.getByLabelText("Pattern"), "NFLX.COM");
  await user.click(edit.getByRole("button", { name: "Update rule" }));
  await waitFor(() => expect(mocks.updateRule).toHaveBeenCalled());
  expect(mocks.updateRule.mock.calls[0][0]).toBe("r-merged");
  expect(mocks.updateRule.mock.calls[0][1]).toMatchObject({
    name: "r-merged",
    pattern: "NFLX.COM",
    payeeId: "p-old",
  });
  await waitFor(() =>
    expect(screen.queryByRole("dialog", { name: "Edit rule" })).not.toBeInTheDocument(),
  );

  await user.click(sheet.getAllByRole("button", { name: "Rule actions" })[0]);
  await user.click(await screen.findByRole("menuitem", { name: "Delete" }));
  const confirm = within(await screen.findByRole("alertdialog"));
  expect(confirm.getByText(/r-merged/)).toBeInTheDocument();
  await user.click(confirm.getByRole("button", { name: "Delete" }));
  await waitFor(() => expect(mocks.deleteRule).toHaveBeenCalledWith("r-merged"));

  // An unsaved edit of the payee is not saved by the rule's form.
  await user.type(sheet.getByLabelText("Name"), " TV");
  await user.click(sheet.getByRole("button", { name: "Add rule" }));
  const form = within(await screen.findByRole("dialog", { name: "Add rule" }));
  expect(form.queryByRole("button", { name: "Select category" })).not.toBeInTheDocument();
  await user.type(form.getByLabelText("Pattern"), "NETFLIX.COM");
  await user.click(form.getByRole("button", { name: "Create rule" }));
  await waitFor(() => expect(mocks.createRule).toHaveBeenCalled());
  expect(mocks.createRule.mock.calls[0][0]).toMatchObject({
    name: "Netflix",
    pattern: "NETFLIX.COM",
    matchType: "contains",
    payeeId: "p-1",
    categoryId: null,
  });
  await waitFor(() =>
    expect(screen.queryByRole("dialog", { name: "Add rule" })).not.toBeInTheDocument(),
  );
  expect(mocks.updatePayee).not.toHaveBeenCalled();
}, 15_000);

it("shows the bank texts that find a payee in its sheet, five until asked for the rest", async () => {
  const listed = ["NETFLIX DIGITAL", "NFLX STREAM", "NETFLIX", "NFLX DVD", "NETFLIX INC"];
  const texts = [...listed, "NFLX 2", "NFLX 3"];
  mocks.matching.mockResolvedValue({
    texts: texts.map((text, index) => ({ text, transactionCount: 7 - index })),
    unmatchedCount: 0,
    suggestedPattern: null,
    unmatchedExamples: [],
  });
  const { user } = renderPage();
  await user.click(await screen.findByRole("button", { name: /Netflix/ }));
  const sheet = within(await screen.findByRole("dialog"));
  expect(
    await sheet.findByText("New transactions get this payee when their bank text is one of these."),
  ).toBeInTheDocument();
  expect(sheet.getByText("NETFLIX DIGITAL")).toBeInTheDocument();
  expect(sheet.getByText("7 transactions")).toBeInTheDocument();
  expect(sheet.getByText("NETFLIX INC")).toBeInTheDocument();
  expect(sheet.queryByText("NFLX 2")).not.toBeInTheDocument();
  expect(mocks.matching).toHaveBeenCalledWith("p-1");

  // The sheet is a form: with an edit to save, the toggle must not submit it.
  await user.type(sheet.getByLabelText("Name"), " TV");
  const toggle = sheet.getByRole("button", { name: "Show 2 more texts", expanded: false });
  await user.click(toggle);
  for (const text of texts) expect(sheet.getByText(text)).toBeInTheDocument();
  expect(toggle).toHaveAccessibleName("Show fewer");
  expect(toggle).toHaveAttribute("aria-expanded", "true");

  await user.click(toggle);
  expect(sheet.queryByText("NFLX 2")).not.toBeInTheDocument();
  expect(toggle).toHaveAccessibleName("Show 2 more texts");
  expect(mocks.updatePayee).not.toHaveBeenCalled();
});

it("offers no more bank texts when all of them are listed", async () => {
  mocks.matching.mockResolvedValue({
    texts: ["A1", "A2", "A3", "A4", "A5"].map((text) => ({ text, transactionCount: 1 })),
    unmatchedCount: 0,
    suggestedPattern: null,
    unmatchedExamples: [],
  });
  const { user } = renderPage();
  await user.click(await screen.findByRole("button", { name: /Netflix/ }));
  const sheet = within(await screen.findByRole("dialog"));
  expect(await sheet.findByText("A5")).toBeInTheDocument();
  expect(sheet.queryByRole("button", { name: /more text/ })).not.toBeInTheDocument();
});

it("says when no bank text finds a payee", async () => {
  mocks.matching.mockResolvedValue({
    texts: [],
    unmatchedCount: 3,
    suggestedPattern: null,
    unmatchedExamples: [],
  });
  const { user } = renderPage();
  await user.click(await screen.findByRole("button", { name: /Corner Cafe/ }));
  const sheet = within(await screen.findByRole("dialog"));
  expect(
    await sheet.findByText("No bank text finds this payee yet. A rule can match new transactions."),
  ).toBeInTheDocument();
});

it("suggests a rule for the texts history misses, and fills it in", async () => {
  mocks.matching.mockResolvedValue({
    texts: [],
    unmatchedCount: 4,
    suggestedPattern: "CORNER",
    unmatchedExamples: ["CORNER SHOP 0042", "CORNER SHOP 0043"],
  });
  const { user } = renderPage();
  await user.click(await screen.findByRole("button", { name: /Corner Cafe/ }));
  const sheet = within(await screen.findByRole("dialog"));
  const offer = await sheet.findByText(
    "The bank texts of 4 transactions don't repeat, so new ones like them won't get this payee. Match texts containing “CORNER”?",
  );
  expect(within(offer.parentElement!).getByText("CORNER SHOP 0042")).toBeInTheDocument();
  mocks.previewRule.mockResolvedValue({
    matchCount: 6,
    otherPayeeCount: 0,
    withoutPayeeCount: 0,
    examples: [],
  });
  await user.click(within(offer.parentElement!).getByRole("button", { name: "Add rule" }));
  const form = within(await screen.findByRole("dialog", { name: "Add rule" }));
  expect(form.getByLabelText("Pattern")).toHaveValue("CORNER");
  expect(await form.findByText("Matches 6 transactions")).toBeInTheDocument();
  expect(mocks.previewRule.mock.lastCall?.[0]).toMatchObject({ pattern: "CORNER", payeeId: "p-2" });
  await user.click(form.getByRole("button", { name: "Create rule" }));
  await waitFor(() => expect(mocks.createRule).toHaveBeenCalled());
  expect(mocks.createRule.mock.calls[0][0]).toMatchObject({
    name: "Corner Cafe",
    pattern: "CORNER",
    matchType: "contains",
    payeeId: "p-2",
  });
});

it("suggests a rule for texts that repeat, for the new ones that may not", async () => {
  mocks.matching.mockResolvedValue({
    texts: [],
    unmatchedCount: 0,
    suggestedPattern: "CORNER",
    unmatchedExamples: [],
  });
  const { user } = renderPage();
  await user.click(await screen.findByRole("button", { name: /Corner Cafe/ }));
  const sheet = within(await screen.findByRole("dialog"));
  expect(
    await sheet.findByText(
      "A rule also finds new transactions whose bank text changes, such as one with a new reference number. Match texts containing “CORNER”?",
    ),
  ).toBeInTheDocument();
});

it("hides the suggested rule when asked", async () => {
  mocks.matching.mockResolvedValue({
    texts: [],
    unmatchedCount: 4,
    suggestedPattern: "CORNER",
    unmatchedExamples: [],
  });
  const { user } = renderPage();
  await user.click(await screen.findByRole("button", { name: /Corner Cafe/ }));
  const sheet = within(await screen.findByRole("dialog"));
  await sheet.findByText(/Match texts containing “CORNER”/);
  await user.click(sheet.getByRole("button", { name: "Not now" }));
  expect(sheet.queryByText(/Match texts containing/)).not.toBeInTheDocument();
});

it("suggests no rule while one already sets the payee", async () => {
  mocks.matching.mockResolvedValue({
    texts: [],
    unmatchedCount: 4,
    suggestedPattern: "CORNER",
    unmatchedExamples: [],
  });
  mocks.rules = [
    {
      id: "r-1",
      name: "r-1",
      pattern: "CAFE",
      matchType: "contains",
      priority: 0,
      isGlobal: true,
      payeeId: "p-2",
    } as CategorizationRule,
  ];
  const { user } = renderPage();
  await user.click(await screen.findByRole("button", { name: /Corner Cafe/ }));
  const sheet = within(await screen.findByRole("dialog"));
  expect(await sheet.findByText("r-1")).toBeInTheDocument();
  expect(sheet.queryByText(/Match texts containing/)).not.toBeInTheDocument();
});

it("lists payees by name with their totals, and shows one with its details", async () => {
  const { user } = renderPage();
  const row = await screen.findByRole("button", { name: /Netflix/ });
  await waitFor(() => expect(row).toHaveTextContent("12 transactions"));
  expect(row).toHaveTextContent("$120.00");
  expect(row).toHaveTextContent("+$15.00");
  const names = screen.getAllByRole("button").map((button) => button.textContent);
  expect(names.findIndex((name) => name?.includes("Corner Cafe"))).toBeLessThan(
    names.findIndex((name) => name?.includes("12 transactions")),
  );

  await user.type(screen.getByRole("searchbox"), "net");
  expect(screen.queryByText("Corner Cafe")).not.toBeInTheDocument();
  await user.click(row);
  const sheet = within(await screen.findByRole("dialog"));
  expect(sheet.getByText("NFLX*SUB 866")).toBeInTheDocument();
  expect(sheet.getByText("Amounts without an exchange rate are left out.")).toBeInTheDocument();
  expect(sheet.getByRole("link", { name: "View transactions" })).toHaveAttribute(
    "href",
    "/activities?tab=spending&payees=p-1",
  );
  expect(sheet.queryByRole("link", { name: "View insights" })).not.toBeInTheDocument();
});

it("hides the amounts in privacy mode", async () => {
  localStorage.setItem("privacy-settings", "true");
  const first = renderPage();
  const row = await screen.findByRole("button", { name: /Netflix/ });
  await waitFor(() => expect(row).toHaveTextContent("••••"));
  expect(document.body).not.toHaveTextContent("120");
  await first.user.click(row);
  await screen.findByRole("dialog");
  expect(document.body).not.toHaveTextContent("120");
});

it("works without the totals", async () => {
  mocks.usage.mockRejectedValue(new Error("offline"));
  const { user } = renderPage();
  await user.click(await screen.findByRole("button", { name: /Netflix/ }));
  const sheet = within(await screen.findByRole("dialog"));
  expect(sheet.getByLabelText("Name")).toHaveValue("Netflix");
  expect(sheet.queryByText("No transactions yet.")).not.toBeInTheDocument();
  expect(sheet.getByRole("link", { name: "View transactions" })).toBeInTheDocument();
});

it("says a payee has no transactions once it is known", async () => {
  let load: (usage: PayeeUsage[]) => void = () => undefined;
  mocks.usage.mockReturnValue(new Promise((resolve) => (load = resolve)));
  const { user } = renderPage();
  await user.click(await screen.findByRole("button", { name: /Corner Cafe/ }));
  const sheet = within(await screen.findByRole("dialog"));
  expect(sheet.queryByText("No transactions yet.")).not.toBeInTheDocument();
  await act(async () => load([usageOf("p-1", 12)]));
  expect(await sheet.findByText("No transactions yet.")).toBeInTheDocument();
  expect(sheet.queryByRole("link", { name: "View transactions" })).not.toBeInTheDocument();
});

it("keeps a name changed elsewhere while the payee is open", async () => {
  const { user, refresh } = renderPage();
  await user.click(await screen.findByRole("button", { name: /Corner Cafe/ }));
  const sheet = within(await screen.findByRole("dialog"));
  await user.click(sheet.getByRole("button", { name: "Clear color" }));
  mocks.payees = [payee("p-2", "Corner Cafe Paris", { icon: "Coffee", color: "#ef4444" })];
  await refresh();
  expect(await sheet.findByText("Corner Cafe Paris")).toBeInTheDocument();
  await user.click(sheet.getByRole("button", { name: "Save" }));
  await waitFor(() =>
    expect(mocks.updatePayee).toHaveBeenCalledExactlyOnceWith("p-2", { color: null }),
  );
});

it("saves only what changed, and refreshes what shows payees", async () => {
  const { user, refreshed } = renderPage();
  await user.click(await screen.findByRole("button", { name: /Corner Cafe/ }));
  const sheet = within(await screen.findByRole("dialog"));
  expect(sheet.getByRole("button", { name: "Save" })).toBeDisabled();

  await user.click(sheet.getByRole("button", { name: "Clear color" }));
  await user.click(sheet.getByRole("button", { name: /^Brand/ }));
  await user.click(await screen.findByText("IKEA"));
  await user.click(sheet.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  expect(mocks.updatePayee).toHaveBeenCalledExactlyOnceWith("p-2", {
    color: null,
    brandKey: "ikea",
  });
  expect(refreshed()).toEqual(
    new Set([
      QueryKeys.SPENDING_PAYEES,
      QueryKeys.SPENDING_SUBSCRIPTIONS,
      QueryKeys.SPENDING_TRANSACTIONS,
      QueryKeys.SPENDING_INSIGHT,
      QueryKeys.SPENDING_REPORT,
      QueryKeys.SPENDING_BUDGET,
      QueryKeys.SPENDING_EVENTS,
    ]),
  );
});

it("saves a logo on its own, and keeps the edits being made", async () => {
  mocks.setEntityImage.mockImplementation((entityType, entityId, role, dataBase64) =>
    Promise.resolve({ entityType, entityId, role, dataBase64, mimeType: "image/png", sha256: "s" }),
  );
  const { user } = renderPage();
  await user.click(await screen.findByRole("button", { name: /Corner Cafe/ }));
  await user.type(await screen.findByLabelText("Name"), " 2");
  await user.click(screen.getByRole("button", { name: "Change logo" }));
  const dialog = within(await screen.findByRole("dialog", { name: "Payee logo" }));
  expect(dialog.getByText("Corner Cafe").tagName).toBe("BDI");
  expect(dialog.queryByRole("button", { name: "Reset to default" })).not.toBeInTheDocument();

  await user.upload(
    dialog.getByTestId("entity-image-file-input"),
    new File(["png"], "logo.png", { type: "image/png" }),
  );
  await waitFor(() => expect(dialog.getByRole("button", { name: "Save logo" })).toBeEnabled());
  await user.click(dialog.getByRole("button", { name: "Save logo" }));
  await waitFor(() =>
    expect(screen.queryByRole("dialog", { name: "Payee logo" })).not.toBeInTheDocument(),
  );
  expect(mocks.setEntityImage).toHaveBeenCalledExactlyOnceWith("payee", "p-2", "logo", "LOGO");
  expect(mocks.updatePayee).not.toHaveBeenCalled();
  expect(screen.getByLabelText("Name")).toHaveValue("Corner Cafe 2");
});

it("resets an uploaded logo", async () => {
  mocks.deleteEntityImage.mockResolvedValue(true);
  entityImageRegistry.setIndex([
    {
      entityType: "payee",
      entityId: "p-1",
      role: "logo",
      displayCode: null,
      sha256: "s",
      updatedAt: "2026-12-01T00:00:00Z",
    },
  ]);
  const { user } = renderPage();
  await user.click(await screen.findByRole("button", { name: /Netflix/ }));
  await user.click(await screen.findByRole("button", { name: "Change logo" }));
  const dialog = within(await screen.findByRole("dialog", { name: "Payee logo" }));
  await user.click(dialog.getByRole("button", { name: "Reset to default" }));
  await waitFor(() =>
    expect(mocks.deleteEntityImage).toHaveBeenCalledExactlyOnceWith("payee", "p-1", "logo"),
  );
});

it("keeps the sheet open when a save fails", async () => {
  mocks.updatePayee.mockRejectedValue(new Error("taken"));
  const { user } = renderPage();
  await user.click(await screen.findByRole("button", { name: /Corner Cafe/ }));
  await user.type(await screen.findByLabelText("Name"), " 2");
  await user.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(mocks.updatePayee).toHaveBeenCalledOnce());
  expect(screen.getByLabelText("Name")).toHaveValue("Corner Cafe 2");
});

it("offers to merge instead of taking another payee's name", async () => {
  mocks.rules = [
    {
      id: "r-1",
      name: "Corner rule",
      pattern: "CORNER",
      matchType: "contains",
      priority: 0,
      isGlobal: true,
      payeeId: "p-2",
    } as CategorizationRule,
  ];
  const { user } = renderPage();
  await user.click(await screen.findByRole("button", { name: /Corner Cafe/ }));
  const name = await screen.findByLabelText("Name");
  await user.clear(name);
  await user.type(name, " NETFLIX ");
  expect(screen.getByRole("alert")).toHaveTextContent("Another payee already has this name.");
  expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();

  await user.click(screen.getByRole("button", { name: "Merge with it" }));
  const dialog = within(await screen.findByRole("alertdialog"));
  expect(dialog.getByText("Merge Corner Cafe")).toBeInTheDocument();
  // Its rules then set or match the payee it is merged into.
  expect(
    await dialog.findByText("These rules will then refer to the chosen payee:"),
  ).toBeInTheDocument();
  expect(dialog.getByRole("listitem")).toHaveTextContent("Corner rule");
  await user.click(dialog.getByRole("button", { name: "Merge" }));
  await waitFor(() => expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument());
  expect(mocks.mergePayee).toHaveBeenCalledExactlyOnceWith("p-2", "p-1");
  expect(mocks.updatePayee).not.toHaveBeenCalled();
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
});

it("offers to merge look-alike payees into the most used one", async () => {
  mocks.payees = [...mocks.payees, payee("p-3", "Netflix Intl", { brandKey: "netflix" })];
  // A payee the list no longer has is left out. p-1 has the transactions.
  mocks.lookalikes = [["p-3", "p-1", "p-gone"]];
  const { user } = renderPage();
  const suggestion = within(
    await screen.findByRole("region", { name: "These may be the same payee" }),
  );
  await waitFor(() =>
    expect(suggestion.getByRole("button", { name: "Merge Netflix Intl" })).toBeInTheDocument(),
  );
  expect(suggestion.getAllByRole("listitem")).toHaveLength(1);
  await user.click(suggestion.getByRole("button", { name: "Merge Netflix Intl" }));
  const dialog = within(await screen.findByRole("alertdialog"));

  // It cannot be merged into itself.
  await user.click(dialog.getByRole("button", { name: /Merge into|Netflix$/ }));
  const options = (await screen.findAllByRole("option")).map((option) => option.textContent);
  expect(options.some((option) => option?.includes("Netflix Intl"))).toBe(false);
  await user.click(screen.getByRole("option", { name: /Corner Cafe/ }));
  await user.click(dialog.getByRole("button", { name: "Merge" }));
  await waitFor(() => expect(mocks.mergePayee).toHaveBeenCalledWith("p-3", "p-2"));
});

it("offers a merge only once it knows which payee is the most used", async () => {
  mocks.payees = [...mocks.payees, payee("p-3", "Netflix Intl", { brandKey: "netflix" })];
  mocks.lookalikes = [["p-1", "p-3"]];
  let answer: (usage: PayeeUsage[]) => void = () => undefined;
  mocks.usage.mockReturnValue(new Promise((resolve) => (answer = resolve)));
  renderPage();
  await screen.findByRole("button", { name: /Netflix Intl/ });
  expect(screen.queryByRole("region", { name: "These may be the same payee" })).toBeNull();

  // The payee that sorts last has the transactions.
  await act(async () => answer([usageOf("p-1", 1), usageOf("p-3", 20)]));
  const suggestion = within(
    await screen.findByRole("region", { name: "These may be the same payee" }),
  );
  expect(suggestion.getByRole("button", { name: "Merge Netflix" })).toBeInTheDocument();
});

it("offers no merge when the counts do not load", async () => {
  mocks.payees = [...mocks.payees, payee("p-3", "Netflix Intl", { brandKey: "netflix" })];
  mocks.lookalikes = [["p-1", "p-3"]];
  mocks.usage.mockRejectedValue(new Error("offline"));
  renderPage();
  await screen.findByRole("button", { name: /Netflix Intl/ });
  await waitFor(() => expect(mocks.usage).toHaveBeenCalled());
  // Settle the failed request.
  await act(async () => {});
  expect(screen.queryByRole("region", { name: "These may be the same payee" })).toBeNull();
});

it("says what a delete leaves, and deletes", async () => {
  mocks.rules = [
    { id: "r-1", name: "Streaming", payeeId: null, matchPayeeId: "p-1" },
    { id: "r-2", name: "Old Netflix name", payeeId: "p-old", matchPayeeId: null },
    { id: "r-3", name: "Groceries", payeeId: "p-2", matchPayeeId: null },
  ];
  const { user, refreshed } = renderPage();
  await user.click(await screen.findByRole("button", { name: /Netflix/ }));
  await user.click(await screen.findByRole("button", { name: "Delete" }));
  const dialog = within(await screen.findByRole("alertdialog"));
  expect(dialog.getByText("The payee merged into it is deleted too.")).toBeInTheDocument();
  // The rules that set it or match it, also by a payee merged into it.
  expect(await dialog.findByText("Streaming")).toBeInTheDocument();
  expect(dialog.getByText("Old Netflix name")).toBeInTheDocument();
  expect(dialog.queryByText("Groceries")).not.toBeInTheDocument();
  expect(dialog.getByText("A later import can add it again.")).toBeInTheDocument();
  await user.click(dialog.getByRole("button", { name: "Delete" }));
  await waitFor(() => expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument());
  expect(mocks.deletePayee.mock.calls[0][0]).toBe("p-1");
  // The payees' logos were deleted with them.
  await waitFor(() => expect(refreshed()).toContain(QueryKeys.ENTITY_IMAGE_INDEX));
});

it("adds a payee, but not one with a name already used", async () => {
  mocks.payees = [];
  const { user } = renderPage();
  await screen.findByText("No payees yet.");
  await user.click(screen.getByRole("button", { name: "Add payee" }));
  const sheet = within(await screen.findByRole("dialog"));
  expect(sheet.queryByRole("button", { name: "Change logo" })).not.toBeInTheDocument();
  await user.type(sheet.getByLabelText("Name"), " Dentist ");
  await user.click(sheet.getByRole("button", { name: "Add payee" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  expect(mocks.createPayee.mock.calls[0][0]).toEqual({ name: "Dentist", icon: null, color: null });
});

const suggestion = (index: number): PayeeSuggestion => ({
  key: `key-${index}`,
  name: `Shop ${index}`,
  transactionCount: 2,
  total: 100 - index,
  missingRates: false,
  texts: [`SHOP ${index} #1`, `SHOP ${index} #2`],
  transfer: false,
  activityIds: [`s${index}-1`, `s${index}-2`],
});

// Goes through a list of 21 payees: over 2 s alone, near 5 s in a full parallel run.
it("offers the payees found in bank texts, and adds the ticked ones with a way back", async () => {
  mocks.payees = [];
  mocks.suggestions = Array.from({ length: 21 }, (_, index) => suggestion(index));
  const applied = [{ payeeId: "p-new", created: true, activityIds: ["a1", "a2"] }];
  mocks.acceptSuggestions.mockResolvedValue(applied);
  const success = vi.spyOn(toast, "success");
  const { user, refreshed } = renderPage();

  expect(await screen.findByText("No payees yet.")).toBeInTheDocument();
  expect(
    await screen.findByText("Names found for 42 transactions without a payee."),
  ).toBeInTheDocument();
  expect(mocks.acceptSuggestions).not.toHaveBeenCalled();
  await user.click(screen.getByRole("button", { name: "Review" }));
  const dialog = within(await screen.findByRole("dialog"));
  // The twenty with the most money are ticked.
  expect(dialog.getByRole("checkbox", { name: "Include Shop 19" })).toBeChecked();
  expect(dialog.getByRole("checkbox", { name: "Include Shop 20" })).not.toBeChecked();
  expect(dialog.getByText("20 selected")).toBeInTheDocument();
  expect(
    dialog.queryByText("Amounts without an exchange rate are left out."),
  ).not.toBeInTheDocument();

  const name = dialog.getByRole("textbox", { name: "Payee name for Shop 0" });
  await user.clear(name);
  expect(dialog.getByRole("button", { name: "Add to 40 transactions" })).toBeDisabled();
  await user.type(name, "Corner Shop");
  await user.click(dialog.getByRole("checkbox", { name: "Include Shop 1" }));
  await user.click(dialog.getByRole("button", { name: "Add to 38 transactions" }));

  await waitFor(() => expect(mocks.acceptSuggestions).toHaveBeenCalledOnce());
  const accepted = mocks.acceptSuggestions.mock.calls[0][0];
  expect(accepted).toHaveLength(19);
  expect(accepted[0]).toEqual({ key: "key-0", name: "Corner Shop" });
  expect(accepted.map(({ key }: { key: string }) => key)).not.toContain("key-1");
  await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  expect(refreshed()).toContain(QueryKeys.SPENDING_PAYEES);

  const [message, options] = success.mock.lastCall!;
  expect(message).toBe("Payee updated on 2 transactions");
  const action = (options as { action: { label: string; onClick: () => void } }).action;
  expect(action.label).toBe("Undo");
  mocks.undoSuggestions.mockResolvedValue(undefined);
  await act(async () => action.onClick());
  expect(mocks.undoSuggestions).toHaveBeenCalledExactlyOnceWith(applied);
}, 15_000);

it("undoes a large accept in batches the web server takes", async () => {
  mocks.payees = [];
  mocks.suggestions = [suggestion(0)];
  const activityIds = Array.from({ length: 2_500 }, (_, index) => `a${index}`);
  mocks.acceptSuggestions.mockResolvedValue([{ payeeId: "p-new", created: true, activityIds }]);
  mocks.undoSuggestions.mockResolvedValue(undefined);
  const success = vi.spyOn(toast, "success");
  const { user } = renderPage();
  await user.click(await screen.findByRole("button", { name: "Review" }));
  await user.click(await screen.findByRole("button", { name: "Add to 2 transactions" }));
  await waitFor(() => expect(success).toHaveBeenCalled());
  const { action } = success.mock.lastCall![1] as unknown as { action: { onClick: () => void } };
  await act(async () => action.onClick());
  const batches = mocks.undoSuggestions.mock.calls.map(([[batch]]) => batch.activityIds);
  expect(batches.map((ids: string[]) => ids.length)).toEqual([1_000, 1_000, 500]);
  expect(batches.flat()).toEqual(activityIds);
});

it("undoes many suggestions in one request, and splits only past the limit", () => {
  const applied = (payeeId: string, count: number) => ({
    payeeId,
    created: true,
    activityIds: Array.from({ length: count }, (_, index) => `${payeeId}-${index}`),
  });
  const many = Array.from({ length: 40 }, (_, index) => applied(`p${index}`, 3));
  expect(undoRequests(many)).toEqual([many]);

  // 600 + 600 does not fit one request: the second is cut where it fills.
  const [first, second] = undoRequests([applied("a", 600), applied("b", 600), applied("c", 10)]);
  expect(first.map(({ payeeId, activityIds }) => [payeeId, activityIds.length])).toEqual([
    ["a", 600],
    ["b", 400],
  ]);
  expect(second.map(({ payeeId, activityIds }) => [payeeId, activityIds.length])).toEqual([
    ["b", 200],
    ["c", 10],
  ]);
  expect(second[0].activityIds[0]).toBe("b-400");
});

it("lists the transactions a suggestion covers when asked", async () => {
  mocks.payees = [];
  mocks.suggestions = [suggestion(0)];
  mocks.searchActivities.mockResolvedValue({
    items: [
      {
        id: "s0-1",
        activityDate: "2026-11-03T12:00:00.000Z",
        description: "SHOP 0 #1 LONDON",
        netAmount: -12.5,
        currency: "USD",
      },
    ],
    totalCount: 1,
  });
  const { user } = renderPage();
  await user.click(await screen.findByRole("button", { name: "Review" }));
  const dialog = within(await screen.findByRole("dialog"));
  expect(mocks.searchActivities).not.toHaveBeenCalled();
  const toggle = dialog.getByRole("button", { name: "Show transactions for Shop 0" });
  expect(toggle).toHaveAttribute("aria-expanded", "false");
  await user.click(toggle);
  expect(toggle).toHaveAttribute("aria-expanded", "true");
  expect(await dialog.findByText("SHOP 0 #1 LONDON")).toBeInTheDocument();
  expect(mocks.searchActivities.mock.calls[0][0]).toMatchObject({
    activityIds: ["s0-1", "s0-2"],
    limit: 50,
  });
  await user.click(toggle);
  expect(dialog.queryByText("SHOP 0 #1 LONDON")).not.toBeInTheDocument();
});

it("keeps a rename and counts only what is listed when the review refreshes", async () => {
  const client = new QueryClient();
  const dialog = (suggestions: PayeeSuggestion[]) => (
    <QueryClientProvider client={client}>
      <PayeeSuggestionsDialog suggestions={suggestions} onClose={vi.fn()} />
    </QueryClientProvider>
  );
  const user = userEvent.setup();
  const { rerender } = render(dialog([suggestion(0), suggestion(1)]));
  const name = screen.getByRole("textbox", { name: "Payee name for Shop 0" });
  await user.clear(name);
  await user.type(name, "Corner Shop");

  // Shop 1 got its payee elsewhere, and Shop 2 was found meanwhile.
  rerender(dialog([suggestion(0), suggestion(2)]));
  expect(screen.getByRole("textbox", { name: "Payee name for Shop 0" })).toHaveValue("Corner Shop");
  expect(screen.getByRole("textbox", { name: "Payee name for Shop 2" })).toHaveValue("Shop 2");
  expect(screen.getByText("1 selected")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Add to 2 transactions" })).toBeEnabled();
});

/** The avatar shows an image once a probe of it loads, which jsdom never does. */
class LoadedImage extends EventTarget {
  complete = true;
  naturalWidth = 1;
  onload: (() => void) | null = null;
  set src(_: string) {
    queueMicrotask(() => {
      this.onload?.();
      this.dispatchEvent(new Event("load"));
    });
  }
}

it("shows each name as the payee it adds to or creates, with its bank texts", async () => {
  vi.stubGlobal("Image", LoadedImage);
  const client = new QueryClient();
  const user = userEvent.setup();
  render(
    <QueryClientProvider client={client}>
      <PayeeSuggestionsDialog
        suggestions={[{ ...suggestion(0), name: "Netflix", texts: ["NETFLIX.COM"] }, suggestion(1)]}
        onClose={vi.fn()}
      />
    </QueryClientProvider>,
  );
  const item = (name: string) =>
    screen.getByRole("textbox", { name: `Payee name for ${name}` }).closest("li")!;
  const row = (name: string) => within(item(name));
  const logo = (name: string) => item(name).querySelector("img")?.getAttribute("src");

  // Netflix is a payee: it is added to, with its logo.
  await waitFor(() => expect(row("Netflix").getByText("Already a payee")).toBeInTheDocument());
  await waitFor(() => expect(logo("Netflix")).toBe("/ticker-logos/NFLX.png"));
  expect(row("Shop 1").queryByText("Already a payee")).not.toBeInTheDocument();
  expect(row("Shop 1").getByText("SHOP 1 #1")).toBeInTheDocument();
  expect(row("Shop 1").getByText("+1 more")).toBeInTheDocument();

  // Renamed to a payee's name, it is added to that payee.
  const name = screen.getByRole("textbox", { name: "Payee name for Shop 1" });
  await user.clear(name);
  await user.type(name, "corner cafe");
  expect(row("Shop 1").getByText("Already a payee")).toBeInTheDocument();
  vi.unstubAllGlobals();
});

it("shows the payee a found name goes to, also one it had before a merge", async () => {
  vi.stubGlobal("Image", LoadedImage);
  render(
    <QueryClientProvider client={new QueryClient()}>
      <PayeeSuggestionsDialog
        suggestions={[{ ...suggestion(0), name: "Old Netflix", payeeId: "p-1" }]}
        onClose={vi.fn()}
      />
    </QueryClientProvider>,
  );
  const item = screen.getByRole("textbox", { name: "Payee name for Old Netflix" }).closest("li")!;
  expect(await within(item).findByText("Already a payee: Netflix")).toBeInTheDocument();
  await waitFor(() =>
    expect(item.querySelector("img")?.getAttribute("src")).toBe("/ticker-logos/NFLX.png"),
  );
  // Names are compared as the backend compares them.
  const name = within(item).getByRole("textbox");
  await userEvent.setup().type(name, "{Control>}a{/Control}old netflix ");
  expect(name).toHaveValue("old netflix ");
  expect(within(item).getByText("Already a payee: Netflix")).toBeInTheDocument();
  // Its own name needs no second mention.
  await userEvent.setup().type(name, "{Control>}a{/Control}Netflix");
  expect(within(item).getByText("Already a payee")).toBeInTheDocument();
  vi.unstubAllGlobals();
});

it("keeps what was changed in the review when the prompt changes its look", async () => {
  const client = new QueryClient();
  const callout = (prominent: boolean) => (
    <QueryClientProvider client={client}>
      <PayeeSuggestionsCallout suggestions={[suggestion(0), suggestion(1)]} prominent={prominent} />
    </QueryClientProvider>
  );
  const user = userEvent.setup();
  const { rerender } = render(callout(true));
  await user.click(screen.getByRole("button", { name: "Review" }));
  const name = await screen.findByRole("textbox", { name: "Payee name for Shop 0" });
  await user.clear(name);
  await user.type(name, "Corner Shop");
  await user.click(screen.getByRole("checkbox", { name: "Include Shop 1" }));

  rerender(callout(false));
  expect(screen.getByRole("textbox", { name: "Payee name for Shop 0" })).toHaveValue("Corner Shop");
  expect(screen.getByRole("checkbox", { name: "Include Shop 1" })).not.toBeChecked();
});

it("shows a new payee's brand logo", async () => {
  mocks.payees = [];
  vi.stubGlobal("Image", LoadedImage);
  render(
    <QueryClientProvider client={new QueryClient()}>
      <PayeeSuggestionsDialog
        suggestions={[{ ...suggestion(0), name: "Netflix" }]}
        onClose={vi.fn()}
      />
    </QueryClientProvider>,
  );
  const item = screen.getByRole("textbox", { name: "Payee name for Netflix" }).closest("li")!;
  await waitFor(() =>
    expect(item.querySelector("img")?.getAttribute("src")).toBe("/ticker-logos/NFLX.png"),
  );
  expect(within(item).queryByText("Already a payee")).not.toBeInTheDocument();
  vi.unstubAllGlobals();
});

it("says when a total leaves out amounts without an exchange rate", async () => {
  mocks.payees = [];
  mocks.suggestions = [{ ...suggestion(0), missingRates: true }];
  const { user } = renderPage();
  await user.click(await screen.findByRole("button", { name: "Review" }));
  const dialog = within(await screen.findByRole("dialog"));
  expect(dialog.getByText("Amounts without an exchange rate are left out.")).toBeInTheDocument();
});

it("offers nothing while no bank text gives a payee", async () => {
  mocks.payees = [];
  renderPage();
  expect(await screen.findByText("No payees yet.")).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Review" })).not.toBeInTheDocument();
});
