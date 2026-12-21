import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider, useMutation } from "@tanstack/react-query";
import { Activity } from "react";
import { MemoryRouter } from "react-router-dom";
import { toast } from "sonner";
import { beforeEach, expect, it, vi } from "vitest";
import type { RuleFormValues } from "@/features/spending/components/rule-form";
import type { CategorizationRule, NewCategorizationRule } from "@/features/spending/types/rule";
import SpendingRulesPage from "./spending-rules-page";

const mocks = vi.hoisted(() => ({
  create: vi.fn<(rule: NewCategorizationRule) => Promise<void>>(),
  createPayee: vi.fn(),
  values: {} as RuleFormValues,
  rules: [] as unknown[],
  payees: [] as unknown[],
}));

vi.mock("@/features/spending/adapters/payees", () => ({
  listPayees: () => Promise.resolve(mocks.payees),
  createPayee: mocks.createPayee,
}));

vi.mock("@/features/spending/hooks/use-spending-settings", () => ({
  useSpendingSettings: () => ({ isEnabled: true, isLoading: false, accountIds: [] }),
}));
vi.mock("@/hooks/use-accounts", () => ({ useAccounts: () => ({ accounts: [] }) }));
vi.mock("@/hooks/use-taxonomies", () => ({
  useTaxonomy: () => ({ data: { categories: [] }, isLoading: false, isError: false }),
}));
vi.mock("@/features/spending/hooks/use-categorization-rules", () => ({
  useCategorizationRules: () => ({ data: mocks.rules, isLoading: false, isError: false }),
  useRulePresets: () => ({ data: [], isError: false }),
  useCategorizationRuleMutations: () => ({
    create: useMutation({ mutationFn: (rule: NewCategorizationRule) => mocks.create(rule) }),
    update: { mutateAsync: vi.fn(), isPending: false },
    remove: { mutate: vi.fn() },
    rerun: { mutate: vi.fn(), isPending: false },
  }),
}));
vi.mock("@/features/spending/components/rule-preset-picker", () => ({
  RulePresetPicker: () => null,
}));
const values: RuleFormValues = {
  name: "Coffee",
  pattern: "STARBUCKS",
  matchType: "contains",
  matchPayee: null,
  payee: null,
  amountOp: "",
  amountValue: "",
  amountValue2: "",
  priority: 0,
  accountId: null,
};
// The modal's form, reduced to its save.
vi.mock("@/features/spending/components/rule-edit-modal", () => ({
  RuleEditModal: ({ open, onSave }: { open: boolean; onSave: (v: RuleFormValues) => void }) =>
    open ? (
      <div role="dialog">
        <button type="button" onClick={() => onSave(mocks.values)}>
          Save rule
        </button>
      </div>
    ) : null,
}));

beforeEach(() => {
  mocks.values = values;
  mocks.rules = [];
  mocks.payees = [];
  mocks.create.mockReset().mockResolvedValue(undefined);
  mocks.createPayee.mockReset();
});

it("lists the rules that set no payee, and those whose payee is gone", async () => {
  const rule = (id: string, more: Partial<CategorizationRule>): CategorizationRule => ({
    id,
    name: id,
    pattern: id.toUpperCase(),
    matchType: "contains",
    priority: 0,
    isGlobal: true,
    createdAt: "2026-11-01T00:00:00Z",
    updatedAt: "2026-11-01T00:00:00Z",
    ...more,
  });
  mocks.rules = [
    rule("coffee", { taxonomyId: "spending_categories", categoryId: "cat_food" }),
    rule("cafe", { payeeId: "p-cafe" }),
    rule("orphan", { payeeId: "p-gone" }),
  ];
  mocks.payees = [{ id: "p-cafe", name: "Cafe", mergedIds: [] }];
  render(
    <QueryClientProvider client={new QueryClient()}>
      <MemoryRouter>
        <SpendingRulesPage />
      </MemoryRouter>
    </QueryClientProvider>,
  );
  // A deleted payee has no sheet: its rules stay here, to be deleted.
  expect(await screen.findByText("orphan")).toBeInTheDocument();
  expect(screen.getByText("coffee")).toBeInTheDocument();
  expect(screen.queryByText("cafe")).not.toBeInTheDocument();
});

it("saves the payees of a rule, creating a new one, and only those its type uses", async () => {
  const save = async (changes: Partial<RuleFormValues>) => {
    mocks.values = { ...values, ...changes };
    const view = render(
      <QueryClientProvider client={new QueryClient()}>
        <MemoryRouter>
          <SpendingRulesPage />
        </MemoryRouter>
      </QueryClientProvider>,
    );
    fireEvent.click(screen.getAllByRole("button", { name: "Add rule" })[0]);
    fireEvent.click(screen.getByRole("button", { name: "Save rule" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    view.unmount();
    return mocks.create.mock.lastCall?.[0];
  };

  expect(await save({})).toMatchObject({ payeeId: null, matchPayeeId: null });

  mocks.createPayee.mockResolvedValue({ id: "p-new", name: "New Cafe" });
  expect(await save({ payee: { name: "New Cafe" } })).toMatchObject({
    pattern: "STARBUCKS",
    payeeId: "p-new",
    matchPayeeId: null,
  });
  expect(mocks.createPayee).toHaveBeenCalledExactlyOnceWith({ name: "New Cafe" });

  expect(
    await save({
      matchType: "payee",
      matchPayee: { id: "p-cafe" },
      payee: { name: "Left over" },
    }),
  ).toMatchObject({ pattern: "", payeeId: null, matchPayeeId: "p-cafe" });
  expect(mocks.createPayee).toHaveBeenCalledOnce();
});

it("says when a rule's new payee could not be created, and keeps the rule open", async () => {
  const error = vi.spyOn(toast, "error");
  mocks.values = { ...values, payee: { name: "New Cafe" } };
  mocks.createPayee.mockRejectedValue(new Error("offline"));
  render(
    <QueryClientProvider client={new QueryClient()}>
      <MemoryRouter>
        <SpendingRulesPage />
      </MemoryRouter>
    </QueryClientProvider>,
  );
  fireEvent.click(screen.getAllByRole("button", { name: "Add rule" })[0]);
  fireEvent.click(screen.getByRole("button", { name: "Save rule" }));
  await waitFor(() => expect(error).toHaveBeenCalledOnce());
  expect(mocks.create).not.toHaveBeenCalled();
  expect(screen.getByRole("dialog")).toBeInTheDocument();
});

it("closes the new rule once its save ends while the screen is out of sight", async () => {
  // On a phone, a screen kept under another one is a hidden <Activity>; a save
  // left open there would be saved again from the same form.
  let finish: () => void = () => undefined;
  mocks.create.mockReturnValue(new Promise<void>((resolve) => (finish = resolve)));
  const client = new QueryClient();
  const page = (hidden: boolean) => (
    <QueryClientProvider client={client}>
      <MemoryRouter>
        <Activity mode={hidden ? "hidden" : "visible"}>
          <SpendingRulesPage />
        </Activity>
      </MemoryRouter>
    </QueryClientProvider>
  );
  const saveStatus = () => client.getMutationCache().getAll()[0]?.state.status;
  const { rerender } = render(page(false));
  fireEvent.click(screen.getAllByRole("button", { name: "Add rule" })[0]);
  fireEvent.click(screen.getByRole("button", { name: "Save rule" }));
  await waitFor(() => expect(saveStatus()).toBe("pending"));

  rerender(page(true));
  act(() => finish());
  await waitFor(() => expect(saveStatus()).toBe("success"));
  rerender(page(false));

  await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
});
