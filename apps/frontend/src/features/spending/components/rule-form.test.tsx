import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor, within } from "@/test/render";
import userEvent from "@testing-library/user-event";
import { useState, type ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";

import type { CategorizationRule } from "../types/rule";

import { RuleForm, buildRuleFormSchema, ruleAmountPayload, type RuleFormValues } from "./rule-form";

const preview = vi.hoisted(() => vi.fn());
vi.mock("../adapters/rules", () => ({ previewCategorizationRule: preview }));

vi.mock("../adapters/payees", () => ({
  listPayees: vi.fn().mockResolvedValue([
    { id: "p-cafe", name: "Corner Cafe", mergedIds: ["p-old"] },
    { id: "p-bakery", name: "Bakery", mergedIds: [] },
  ]),
}));

vi.mock("@/hooks/use-taxonomies", () => {
  const categories = {
    spending_categories: [{ id: "cat_food", name: "Food", parentId: null, sortOrder: 0 }],
    income_sources: [{ id: "cat_salary", name: "Salary", parentId: null, sortOrder: 0 }],
    savings_categories: [
      {
        id: "cat_savings_investments",
        name: "Investment Contributions",
        parentId: null,
        sortOrder: 0,
      },
    ],
  };
  return {
    useTaxonomy: (id: keyof typeof categories) => ({ data: { categories: categories[id] } }),
  };
});

if (typeof ResizeObserver === "undefined") {
  globalThis.ResizeObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as typeof ResizeObserver;
}
if (!HTMLElement.prototype.scrollIntoView) {
  HTMLElement.prototype.scrollIntoView = () => undefined;
}

function QueryWrapper({ children }: { children: ReactNode }) {
  const [client] = useState(() => new QueryClient());
  return <QueryClientProvider client={client}>{children}</QueryClientProvider>;
}

const t = (key: string) => key;
const schema = buildRuleFormSchema(t);

const baseValues: RuleFormValues = {
  name: "Coffee",
  pattern: "STARBUCKS",
  matchType: "contains",
  matchPayee: null,
  payee: null,
  taxonomyId: "",
  categoryId: "spending_categories:cat_food",
  activityType: "",
  amountOp: "",
  amountValue: "",
  amountValue2: "",
  priority: 0,
  accountId: null,
};

const errorPaths = (values: RuleFormValues): string[][] => {
  const result = schema.safeParse(values);
  return result.success ? [] : result.error.issues.map((i) => i.path.map(String));
};

it("offers Savings categories when editing a categorization rule", async () => {
  const user = userEvent.setup();
  render(
    <RuleForm
      categoryOptions={[
        {
          value: "savings_categories:cat_savings_investments",
          label: "Investment Contributions",
          taxonomyId: "savings_categories",
          categoryId: "cat_savings_investments",
        },
      ]}
      accountOptions={[]}
      onSubmit={vi.fn()}
      onCancel={vi.fn()}
    />,
    { wrapper: QueryWrapper },
  );

  await user.click(screen.getByRole("button", { name: "Select category" }));
  await user.type(screen.getByPlaceholderText("Search categories..."), "Investment Contributions");
  expect(screen.getByText("Investment Contributions")).toBeInTheDocument();
  expect(screen.getByText(/Categories follow the transaction's cash flow/)).toBeInTheDocument();
});

describe("rule form payees", () => {
  const renderForm = (
    rule?: Partial<CategorizationRule>,
    initialValues?: Partial<RuleFormValues>,
  ) => {
    const onSubmit = vi.fn<(values: RuleFormValues) => void>();
    render(
      <RuleForm
        rule={rule as CategorizationRule | undefined}
        initialValues={initialValues}
        categoryOptions={[]}
        accountOptions={[]}
        onSubmit={onSubmit}
        onCancel={vi.fn()}
      />,
      { wrapper: QueryWrapper },
    );
    return { onSubmit, user: userEvent.setup() };
  };
  const payeeRule = {
    name: "Coffee",
    pattern: "",
    matchType: "payee" as const,
    taxonomyId: "spending_categories",
    categoryId: "cat_food",
    priority: 0,
    isGlobal: true,
  };

  it("sets a category, and never a payee", () => {
    renderForm();
    expect(screen.getByRole("button", { name: "Select category" })).toBeInTheDocument();
    expect(screen.queryByLabelText("Set payee")).not.toBeInTheDocument();
  });

  it("sets the payee it is made for, without a category", async () => {
    const { onSubmit, user } = renderForm(undefined, { name: "Cafe", payee: { id: "p-cafe" } });
    expect(screen.queryByRole("button", { name: "Select category" })).not.toBeInTheDocument();
    await user.type(screen.getByLabelText("Pattern"), "SQ COFFEE");
    await user.click(screen.getByRole("button", { name: "Create rule" }));

    await waitFor(() => expect(onSubmit).toHaveBeenCalled());
    expect(onSubmit.mock.calls[0][0]).toMatchObject({
      name: "Cafe",
      pattern: "SQ COFFEE",
      matchType: "contains",
      payee: { id: "p-cafe" },
      categoryId: "",
    });
  });

  it("matches an existing payee in place of text, also one that was merged", async () => {
    const { onSubmit, user } = renderForm({ ...payeeRule, matchPayeeId: "p-old" });
    const field = await screen.findByRole("button", { name: /Payee/ });
    await waitFor(() => expect(field).toHaveTextContent("Corner Cafe"));
    expect(screen.queryByLabelText("Pattern")).not.toBeInTheDocument();
    expect(screen.queryByLabelText("Set payee")).not.toBeInTheDocument();

    await user.click(field);
    await user.type(await screen.findByPlaceholderText("Search payees"), "unknown");
    expect(screen.getByText("No payee matches.")).toBeInTheDocument();
    expect(screen.queryByText('Add "unknown"')).not.toBeInTheDocument();
    await user.clear(screen.getByPlaceholderText("Search payees"));
    expect(screen.queryByText("No payee")).not.toBeInTheDocument();
    await user.click(screen.getByText("Bakery"));
    await user.click(screen.getByRole("button", { name: "Update rule" }));

    await waitFor(() => expect(onSubmit).toHaveBeenCalled());
    expect(onSubmit.mock.calls[0][0]).toMatchObject({
      matchType: "payee",
      matchPayee: { id: "p-bakery" },
    });
  });

  it("says that the rule's payee is missing", async () => {
    renderForm({ ...payeeRule, matchPayeeId: "p-gone" });
    expect(await screen.findByText("Payee missing")).toBeInTheDocument();
  });

  it("asks for what the rule needs", () => {
    const matchesPayee = { ...baseValues, matchType: "payee" as const, pattern: "" };
    expect(errorPaths(matchesPayee)).toEqual([["matchPayee"]]);
    expect(errorPaths({ ...matchesPayee, matchPayee: { id: "p-cafe" } })).toEqual([]);
    expect(errorPaths({ ...baseValues, pattern: "" })).toEqual([["pattern"]]);

    const noCategory = { ...baseValues, categoryId: "" };
    expect(errorPaths(noCategory)).toEqual([["categoryId"]]);
    expect(errorPaths({ ...noCategory, payee: { id: "p-cafe" } })).toEqual([]);
    // It sets no payee, so one left over from another type is no action.
    expect(
      errorPaths({
        ...noCategory,
        matchType: "payee",
        matchPayee: { id: "p-cafe" },
        payee: { id: "p-bakery" },
      }),
    ).toEqual([["categoryId"]]);
  });
});

describe("rule form preview", () => {
  const renderForm = (initialValues?: Partial<RuleFormValues>) => {
    render(
      <RuleForm
        initialValues={initialValues}
        categoryOptions={[]}
        accountOptions={[]}
        onSubmit={vi.fn()}
        onCancel={vi.fn()}
      />,
      { wrapper: QueryWrapper },
    );
    return userEvent.setup();
  };

  it("shows what the pattern would match as it is typed", async () => {
    preview.mockReset().mockResolvedValue({
      matchCount: 2,
      otherPayeeCount: 1,
      examples: [
        {
          activityId: "a-1",
          date: "2026-11-02T00:00:00Z",
          text: "AMAZON.COM*2K4LM0AB3",
          amount: -12.5,
          currency: "USD",
          payeeId: null,
        },
      ],
    });
    const user = renderForm({ payee: { id: "p-cafe" } });
    expect(preview).not.toHaveBeenCalled();

    await user.type(screen.getByLabelText("Pattern"), "amazon");
    expect(await screen.findByText("Matches 2 transactions")).toBeInTheDocument();
    expect(screen.getByText("1 of them shows another payee.")).toBeInTheDocument();
    // Each example is a row of the table the count names.
    const examples = screen.getByRole("table", { name: "Matches 2 transactions" });
    expect(within(examples).getAllByRole("row")).toHaveLength(1);
    expect(within(examples).getByText("AMAZON.COM*2K4LM0AB3")).toBeInTheDocument();
    // Asked once the typing stops, for the rule the form describes.
    expect(preview).toHaveBeenCalledTimes(1);
    expect(preview.mock.calls[0][0]).toMatchObject({
      pattern: "amazon",
      matchType: "contains",
      payeeId: "p-cafe",
      isGlobal: true,
    });
  });

  it("says how many uncategorized transactions saving the rule categorizes", async () => {
    preview.mockReset().mockResolvedValue({
      matchCount: 3,
      otherPayeeCount: 0,
      withoutPayeeCount: 0,
      uncategorizedCount: 2,
      examples: [],
    });
    renderForm({ pattern: "CAFE", taxonomyId: "spending_categories", categoryId: "c-1" });
    const text =
      "Saving also categorizes 2 uncategorized transactions. Others keep their category.";
    expect(await screen.findByText(text)).toBeInTheDocument();
    expect(preview.mock.calls[0][0]).toMatchObject({
      taxonomyId: "spending_categories",
      categoryId: "c-1",
    });
  });

  it("sends a payee typed as a new name as none, and says when nothing matches", async () => {
    preview.mockReset().mockResolvedValue({ matchCount: 0, otherPayeeCount: 0, examples: [] });
    renderForm({ pattern: "ZZZ", payee: { name: "Brand New" } });
    expect(await screen.findByText("Matches no transactions yet")).toBeInTheDocument();
    expect(preview.mock.calls[0][0]).toMatchObject({ pattern: "ZZZ", payeeId: null });
  });
});

describe("rule form priority validation", () => {
  it("asks for a whole number of 0 or more", () => {
    for (const priority of [-1, 1.5]) {
      const result = schema.safeParse({ ...baseValues, priority });
      expect(result.success).toBe(false);
      if (!result.success) {
        expect(result.error.issues.map((issue) => issue.message)).toContain(
          "spending:rules.priorityInvalid",
        );
      }
    }
  });
});

describe("rule form amount validation", () => {
  it("accepts 'Any amount' with blank value fields", () => {
    expect(schema.safeParse(baseValues).success).toBe(true);
  });

  it.each(["eq", "gt", "gte", "lt", "lte"] as const)("accepts %s with a single value", (op) => {
    expect(schema.safeParse({ ...baseValues, amountOp: op, amountValue: "10.50" }).success).toBe(
      true,
    );
  });

  it("accepts between with from < to and from == to", () => {
    expect(
      schema.safeParse({
        ...baseValues,
        amountOp: "between",
        amountValue: "45",
        amountValue2: "55",
      }).success,
    ).toBe(true);
    expect(
      schema.safeParse({
        ...baseValues,
        amountOp: "between",
        amountValue: "45",
        amountValue2: "45",
      }).success,
    ).toBe(true);
  });

  it("rejects an operator with a blank value", () => {
    expect(errorPaths({ ...baseValues, amountOp: "gt" })).toContainEqual(["amountValue"]);
  });

  it("rejects non-numeric and negative values", () => {
    expect(errorPaths({ ...baseValues, amountOp: "gt", amountValue: "abc" })).toContainEqual([
      "amountValue",
    ]);
    expect(errorPaths({ ...baseValues, amountOp: "gt", amountValue: "-5" })).toContainEqual([
      "amountValue",
    ]);
  });

  it("rejects between without an upper value and flags it on the 'to' field", () => {
    expect(errorPaths({ ...baseValues, amountOp: "between", amountValue: "45" })).toContainEqual([
      "amountValue2",
    ]);
  });

  it("rejects between with from > to and flags it on the 'to' field", () => {
    expect(
      errorPaths({
        ...baseValues,
        amountOp: "between",
        amountValue: "100",
        amountValue2: "25",
      }),
    ).toContainEqual(["amountValue2"]);
  });
});

describe("ruleAmountPayload", () => {
  it("maps 'Any amount' to explicit nulls so updates clear the condition", () => {
    expect(ruleAmountPayload({ amountOp: "", amountValue: "50", amountValue2: "60" })).toEqual({
      amountOp: null,
      amountValue: null,
      amountValue2: null,
    });
  });

  it("maps single-value operators and drops the stale upper value", () => {
    expect(
      ruleAmountPayload({ amountOp: "gt", amountValue: "1000", amountValue2: "9999" }),
    ).toEqual({ amountOp: "gt", amountValue: 1000, amountValue2: null });
  });

  it("keeps both values for between and parses decimals", () => {
    expect(
      ruleAmountPayload({ amountOp: "between", amountValue: "45.5", amountValue2: "55" }),
    ).toEqual({ amountOp: "between", amountValue: 45.5, amountValue2: 55 });
  });
});

// The amount condition and the account scope are independent; neither should
// constrain the other in the schema.
describe("amount condition combined with account scope", () => {
  it("accepts an amount condition on an account-scoped rule", () => {
    expect(
      schema.safeParse({
        ...baseValues,
        accountId: "acct-1",
        amountOp: "between",
        amountValue: "10",
        amountValue2: "50",
      }).success,
    ).toBe(true);
  });

  it("still rejects a bad amount range on an account-scoped rule", () => {
    expect(
      errorPaths({
        ...baseValues,
        accountId: "acct-1",
        amountOp: "between",
        amountValue: "50",
        amountValue2: "10",
      }),
    ).toContainEqual(["amountValue2"]);
  });

  it("accepts a scoped rule with no amount condition", () => {
    expect(schema.safeParse({ ...baseValues, accountId: "acct-1" }).success).toBe(true);
  });
});
