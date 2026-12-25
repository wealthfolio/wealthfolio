import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { DirectionProvider } from "@wealthfolio/ui/components/ui/direction";
import { FormattingProvider } from "@wealthfolio/ui";
import { TooltipProvider } from "@wealthfolio/ui/components/ui/tooltip";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { RetirementOverview } from "@/lib/types";
import { DEFAULT_RETIREMENT_PLAN } from "../lib/plan-adapter";
import type { RetirementPlan } from "../types";
import { SidebarConfigurator } from "./sidebar-configurator";

const privacy = vi.hoisted(() => ({ hidden: false }));
vi.mock("@/hooks/use-balance-privacy", () => ({
  useBalancePrivacy: () => ({ isBalanceHidden: privacy.hidden }),
}));

function renderConfigurator(
  plan: RetirementPlan,
  onSavePlan: (plan: RetirementPlan) => Promise<unknown> | void,
  locale = "en-US",
  direction: "ltr" | "rtl" = "ltr",
) {
  render(
    <DirectionProvider direction={direction}>
      <FormattingProvider locale={locale}>
        <TooltipProvider>
          <SidebarConfigurator
            plan={plan}
            currency="USD"
            plannerMode="traditional"
            onSavePlan={onSavePlan}
          />
        </TooltipProvider>
      </FormattingProvider>
    </DirectionProvider>,
  );
}

/** Opens the editor on one stream, a fund paying from 65 unless told otherwise. */
function renderFund(
  stream: Partial<RetirementPlan["incomeStreams"][number]>,
  onSavePlan: (plan: RetirementPlan) => void = vi.fn(),
) {
  renderConfigurator(
    {
      ...structuredClone(DEFAULT_RETIREMENT_PLAN),
      incomeStreams: [
        {
          id: "fund",
          label: "RRSP",
          streamType: "dc",
          startAge: 65,
          adjustForInflation: false,
          currentValue: 120_000,
          payoutRate: 0.05,
          ...stream,
        },
      ],
    },
    onSavePlan,
  );
  fireEvent.click(screen.getByRole("button", { name: "Edit Retirement Income" }));
  fireEvent.click(screen.getByText("RRSP").closest("button")!);
}

function saveIncomeSection() {
  fireEvent.click(screen.getAllByRole("button", { name: "Save" })[0]);
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  privacy.hidden = false;
  localStorage.clear();
});

it.each([undefined, {}])("adds distinct income streams without crypto APIs (%j)", (crypto) => {
  vi.stubGlobal("crypto", crypto);
  vi.spyOn(Date, "now").mockReturnValue(1234);
  const onSavePlan = vi.fn<(plan: RetirementPlan) => void>();
  renderConfigurator(structuredClone(DEFAULT_RETIREMENT_PLAN), onSavePlan);
  fireEvent.click(screen.getByRole("button", { name: "Edit Retirement Income" }));
  fireEvent.click(screen.getByRole("button", { name: "Add pension fund" }));
  fireEvent.click(screen.getByRole("button", { name: "Add pension fund" }));
  saveIncomeSection();

  const streams = onSavePlan.mock.calls[0][0].incomeStreams;
  expect(streams).toHaveLength(2);
  expect(streams[0].id).toBeTruthy();
  expect(streams[1].id).toBeTruthy();
  expect(streams[1].id).not.toBe(streams[0].id);
});

it("keeps the editor and its changes open until the save succeeds", async () => {
  const onSavePlan = vi
    .fn<(plan: RetirementPlan) => Promise<unknown>>()
    .mockRejectedValueOnce(new Error("rejected"))
    .mockResolvedValueOnce(undefined);
  renderConfigurator(structuredClone(DEFAULT_RETIREMENT_PLAN), onSavePlan);
  fireEvent.click(screen.getByRole("button", { name: "Edit Retirement Income" }));
  fireEvent.click(screen.getByRole("button", { name: "Add pension fund" }));

  saveIncomeSection();
  await waitFor(() => expect(onSavePlan).toHaveBeenCalledTimes(1));
  expect(screen.getByDisplayValue("Pension fund")).toBeInTheDocument();
  expect(screen.getAllByRole("button", { name: "Save" })[0]).toBeEnabled();

  saveIncomeSection();
  expect(await screen.findByRole("button", { name: "Edit Retirement Income" })).toBeVisible();
  expect(onSavePlan.mock.calls[1][0].incomeStreams).toHaveLength(1);
});

it("takes no further edits or saves while one is being saved", async () => {
  let finish = () => {};
  const onSavePlan = vi.fn(() => new Promise<void>((resolve) => (finish = resolve)));
  renderConfigurator(structuredClone(DEFAULT_RETIREMENT_PLAN), onSavePlan);
  fireEvent.click(screen.getByRole("button", { name: "Edit Retirement Income" }));
  fireEvent.click(screen.getByRole("button", { name: "Add pension fund" }));
  saveIncomeSection();

  await waitFor(() => expect(screen.getAllByRole("button", { name: "Save" })[0]).toBeDisabled());
  expect(screen.getByDisplayValue("Pension fund")).toBeDisabled();
  expect(onSavePlan).toHaveBeenCalledTimes(1);

  finish();
  expect(await screen.findByRole("button", { name: "Edit Retirement Income" })).toBeEnabled();
});

describe("SidebarConfigurator pension fund returns", () => {
  it("leaves a newly added fund return unset so it inherits the plan net return", () => {
    const onSavePlan = vi.fn<(plan: RetirementPlan) => void>();
    renderConfigurator(structuredClone(DEFAULT_RETIREMENT_PLAN), onSavePlan);

    fireEvent.click(screen.getByRole("button", { name: "Edit Retirement Income" }));
    fireEvent.click(screen.getByRole("button", { name: "Add pension fund" }));
    saveIncomeSection();

    const savedPlan = onSavePlan.mock.calls[0][0];
    expect(savedPlan.incomeStreams[0].accumulationReturn).toBeUndefined();
  });

  it("leaves an unset return inherited when switching an income stream to a fund", () => {
    const onSavePlan = vi.fn<(plan: RetirementPlan) => void>();
    const plan: RetirementPlan = {
      ...structuredClone(DEFAULT_RETIREMENT_PLAN),
      incomeStreams: [
        {
          id: "pension",
          label: "Pension",
          streamType: "db",
          startAge: 65,
          adjustForInflation: true,
          monthlyAmount: 1_000,
        },
      ],
    };
    renderConfigurator(plan, onSavePlan);

    fireEvent.click(screen.getByRole("button", { name: "Edit Retirement Income" }));
    fireEvent.click(screen.getByText("Pension").closest("button")!);
    fireEvent.click(screen.getByRole("button", { name: "Fund" }));
    saveIncomeSection();

    const savedPlan = onSavePlan.mock.calls[0][0];
    expect(savedPlan.incomeStreams[0].streamType).toBe("dc");
    expect(savedPlan.incomeStreams[0].accumulationReturn).toBeUndefined();
  });

  it("drops the income amount only when income really becomes a fund", () => {
    const onSavePlan = vi.fn<(plan: RetirementPlan) => void>();
    renderFund(
      { streamType: "db", monthlyAmount: 1_000, currentValue: undefined, startAge: 30 },
      onSavePlan,
    );

    fireEvent.click(screen.getByRole("button", { name: "Income" }));
    expect(
      screen.getByLabelText("Monthly income after tax", { selector: "input[type=text]" }),
    ).toHaveValue("1,000");
    fireEvent.click(screen.getByRole("button", { name: "Fund" }));
    saveIncomeSection();

    expect(onSavePlan.mock.calls[0][0].incomeStreams[0]).toMatchObject({ streamType: "dc" });
    expect(onSavePlan.mock.calls[0][0].incomeStreams[0].monthlyAmount).toBeUndefined();
  });

  it.each([
    {
      name: "a fund still growing",
      stream: {},
      shown: ["balance", "contribution", "return before", "rate"],
    },
    {
      name: "a fund already paying",
      stream: { startAge: 30 },
      shown: ["balance", "rate", "payout"],
    },
    {
      name: "an annuity with an entered payout",
      stream: { startAge: 30, monthlyAmount: 900 },
      shown: ["payout"],
    },
    {
      name: "a drawdown with an entered payout",
      stream: { startAge: 30, monthlyAmount: 900, payoutMode: "drawdown" as const },
      shown: ["balance", "payout"],
    },
    {
      name: "a future fund with an unused payout",
      stream: { monthlyAmount: 900 },
      shown: ["balance", "contribution", "return before", "rate"],
    },
  ])("shows only the fields that count for $name", ({ stream, shown }) => {
    renderFund(stream);

    const labels = {
      balance: "Current fund balance",
      contribution: "Monthly fund contribution",
      "return before": "Fund return before payout",
      rate: "Payout rate",
      payout: "Monthly payout after tax",
    };
    const visible = Object.entries(labels)
      .filter(([, label]) => screen.queryByText(label))
      .map(([key]) => key);
    expect(visible).toEqual(shown);
  });

  it("returns a fund's return to the plan default", () => {
    const onSavePlan = vi.fn<(plan: RetirementPlan) => void>();
    renderFund({ accumulationReturn: 0.07 }, onSavePlan);

    fireEvent.click(screen.getByRole("button", { name: "Reset Fund return before payout" }));
    expect(screen.queryByRole("button", { name: /^Reset/ })).not.toBeInTheDocument();
    saveIncomeSection();

    expect(onSavePlan.mock.calls[0][0].incomeStreams[0].accumulationReturn).toBeUndefined();
  });

  it("keeps a negative inherited payout return available in the control", () => {
    const plan: RetirementPlan = {
      ...structuredClone(DEFAULT_RETIREMENT_PLAN),
      investment: {
        ...structuredClone(DEFAULT_RETIREMENT_PLAN.investment),
        retirementAnnualReturn: 0.01,
        annualInvestmentFeeRate: 0.03,
      },
      incomeStreams: [
        {
          id: "drawdown",
          label: "RRSP",
          streamType: "dc",
          startAge: 65,
          adjustForInflation: false,
          currentValue: 100_000,
          payoutRate: 0.05,
          payoutMode: "drawdown",
        },
      ],
    };
    renderConfigurator(plan, vi.fn());

    fireEvent.click(screen.getByRole("button", { name: "Edit Retirement Income" }));
    fireEvent.click(screen.getByText("RRSP").closest("button")!);
    const row = screen.getByText("Fund return during payout").closest(".py-4")!;
    const slider = row.querySelector<HTMLInputElement>('input[type="range"]')!;

    expect(Number(slider.value)).toBeCloseTo(-0.02);
  });
});

vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ settings: { timezone: "Asia/Shanghai" } }),
}));

describe("SidebarConfigurator income and spending timing", () => {
  const amountInput = (label: string) =>
    screen.getByLabelText(label, { selector: "input[type=text]" });
  const typeInto = (input: HTMLElement, value: string) => {
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value } });
    fireEvent.blur(input);
  };

  function renderJob(onSavePlan: (plan: RetirementPlan) => void) {
    renderFund({ streamType: "db", monthlyAmount: 1_000, currentValue: undefined }, onSavePlan);
  }

  it("ends ordinary income at an age and shows the last year it pays", () => {
    const onSavePlan = vi.fn<(plan: RetirementPlan) => void>();
    renderJob(onSavePlan);

    typeInto(screen.getByLabelText("Until age"), "70");
    expect(screen.getByText("Last paid at age 69")).toBeVisible();
    saveIncomeSection();

    expect(onSavePlan.mock.calls[0][0].incomeStreams[0]).toMatchObject({
      startAge: 65,
      endAge: 70,
    });
  });

  it("offers no end age for a fund and drops one when income becomes a fund", () => {
    const onSavePlan = vi.fn<(plan: RetirementPlan) => void>();
    renderFund(
      { streamType: "db", monthlyAmount: 1_000, currentValue: undefined, endAge: 70 },
      onSavePlan,
    );

    fireEvent.click(screen.getByRole("button", { name: "Fund" }));
    expect(screen.queryByLabelText("Until age")).toBeNull();
    expect(screen.queryByRole("button", { name: "One time" })).toBeNull();
    saveIncomeSection();

    expect(onSavePlan.mock.calls[0][0].incomeStreams[0].endAge).toBeUndefined();
  });

  it("enters a one-time receipt at its full amount", () => {
    const onSavePlan = vi.fn<(plan: RetirementPlan) => void>();
    renderJob(onSavePlan);

    fireEvent.click(screen.getByRole("button", { name: "One time" }));
    expect(amountInput("Amount after tax")).toHaveValue("12,000");
    expect(screen.queryByLabelText("Until age")).toBeNull();
    expect(screen.getByText(/Once at age 65/)).toBeVisible();
    typeInto(amountInput("Amount after tax"), "6000");
    saveIncomeSection();

    expect(onSavePlan.mock.calls[0][0].incomeStreams[0]).toMatchObject({
      startAge: 65,
      endAge: 66,
      monthlyAmount: 500,
    });
  });

  it("types amounts per year and saves them per month", () => {
    const onSavePlan = vi.fn<(plan: RetirementPlan) => void>();
    renderFund(
      { streamType: "db", monthlyAmount: 10_001 / 12, currentValue: undefined },
      onSavePlan,
    );

    // Switching the unit back and forth changes what is shown, not what is saved.
    fireEvent.click(screen.getByRole("button", { name: "Year" }));
    expect(amountInput("Yearly income after tax")).toHaveValue("10,001");
    fireEvent.click(screen.getByRole("button", { name: "Month" }));
    fireEvent.click(screen.getByRole("button", { name: "Year" }));
    expect(amountInput("Yearly income after tax")).toHaveValue("10,001");
    expect(screen.getAllByRole("button", { name: "Save" })[0]).toBeDisabled();

    typeInto(amountInput("Yearly income after tax"), "12000");
    saveIncomeSection();
    expect(onSavePlan.mock.calls[0][0].incomeStreams[0].monthlyAmount).toBe(1_000);
  });

  it("saves a yearly spending amount per month and a one-time bill in one year", () => {
    const onSavePlan = vi.fn<(plan: RetirementPlan) => void>();
    renderConfigurator(structuredClone(DEFAULT_RETIREMENT_PLAN), onSavePlan);
    fireEvent.click(screen.getByRole("button", { name: "Edit Retirement Spending" }));
    fireEvent.click(screen.getByText("Living").closest("button")!);

    fireEvent.click(screen.getByRole("button", { name: "Year" }));
    typeInto(amountInput("Yearly spending"), "24000");
    fireEvent.click(screen.getByText("Healthcare").closest("button")!);
    fireEvent.click(screen.getByRole("button", { name: "One time" }));
    typeInto(amountInput("Amount"), "2000");
    fireEvent.click(screen.getAllByRole("button", { name: "Save" })[0]);

    const [living, healthcare] = onSavePlan.mock.calls[0][0].expenses.items;
    const retireAge = DEFAULT_RETIREMENT_PLAN.personal.targetRetirementAge;
    expect(living.monthlyAmount).toBe(2_000);
    expect(healthcare).toMatchObject({ startAge: retireAge, endAge: retireAge + 1 });
    expect(healthcare.monthlyAmount).toBeCloseTo(2_000 / 12, 10);
  });
});

describe("SidebarConfigurator savings goals contribution note", () => {
  function renderWithGoalsMonthly(amount: number) {
    render(
      <FormattingProvider locale="en-US">
        <TooltipProvider>
          <SidebarConfigurator
            plan={structuredClone(DEFAULT_RETIREMENT_PLAN)}
            currency="USD"
            plannerMode="fire"
            onSavePlan={vi.fn()}
            retirementOverview={
              { savingsGoalsMonthlyContribution: amount } as unknown as RetirementOverview
            }
          />
        </TooltipProvider>
      </FormattingProvider>,
    );
  }

  it("shows what savings goals plan beside the retirement contribution", () => {
    renderWithGoalsMonthly(1500);
    expect(screen.getByText("Savings goals also plan $1,500.00/mo")).toBeInTheDocument();
  });

  it("masks the amounts while balances are hidden", () => {
    privacy.hidden = true;
    renderWithGoalsMonthly(1500);
    expect(screen.getByText("Savings goals also plan ••••/mo")).toBeInTheDocument();
    expect(document.body.textContent).not.toMatch(/\$\s?\d/);
  });

  it("stays hidden when no savings goal plans a contribution", () => {
    renderWithGoalsMonthly(0);
    expect(screen.queryByText(/Savings goals also plan/)).not.toBeInTheDocument();
  });
});

describe("SidebarConfigurator regional inputs", () => {
  it("displays and saves investment rates with Spain's decimal separator", () => {
    const onSavePlan = vi.fn<(plan: RetirementPlan) => void>();
    renderConfigurator(structuredClone(DEFAULT_RETIREMENT_PLAN), onSavePlan, "ES");
    fireEvent.click(screen.getByRole("button", { name: "Edit Projection Assumptions" }));
    const input = screen.getByRole("textbox", { name: "Return before retirement" });
    expect(input).toHaveValue("5,8");
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: "6,5" } });
    fireEvent.blur(input);
    fireEvent.click(screen.getAllByRole("button", { name: "Save" })[0]);
    expect(onSavePlan.mock.calls[0][0].investment.preRetirementAnnualReturn).toBeCloseTo(0.065);
  });

  it("preserves decimal commas when editing a spending inflation override", () => {
    const onSavePlan = vi.fn<(plan: RetirementPlan) => void>();
    const plan = structuredClone(DEFAULT_RETIREMENT_PLAN);
    plan.expenses.items![0].inflationRate = 0.025;
    renderConfigurator(plan, onSavePlan, "ES");
    fireEvent.click(screen.getByRole("button", { name: "Edit Retirement Spending" }));
    fireEvent.click(screen.getByText("Living").closest("button")!);
    const input = screen.getByPlaceholderText("Plan 2,0");
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: "3,5" } });
    fireEvent.blur(input);
    fireEvent.click(screen.getAllByRole("button", { name: "Save" })[0]);
    expect(onSavePlan.mock.calls[0][0].expenses.items![0].inflationRate).toBeCloseTo(0.035);
  });
});

it("saves an in-place RTL edit of the localized projection return", async () => {
  const onSavePlan = vi.fn();
  const user = userEvent.setup();
  const plan = structuredClone(DEFAULT_RETIREMENT_PLAN);
  plan.investment.preRetirementAnnualReturn = 0.058;
  render(
    <DirectionProvider direction="rtl">
      <FormattingProvider locale="ES">
        <TooltipProvider>
          <SidebarConfigurator
            plan={plan}
            currency="USD"
            plannerMode="traditional"
            onSavePlan={onSavePlan}
          />
        </TooltipProvider>
      </FormattingProvider>
    </DirectionProvider>,
  );
  await user.click(screen.getByRole("button", { name: "Edit Projection Assumptions" }));
  const input = screen.getByRole("textbox", { name: "Return before retirement" });
  await user.click(input);
  await user.keyboard("{End}{Backspace}9{Tab}");
  await user.click(screen.getAllByRole("button", { name: "Save" })[0]);
  expect(onSavePlan).toHaveBeenCalledOnce();
  expect(onSavePlan.mock.calls[0][0].investment.preRetirementAnnualReturn).toBeCloseTo(0.059);
});

it.each([
  { direction: "ltr" as const, blank: "", expected: undefined },
  { direction: "rtl" as const, blank: "\u2068 \u2069", expected: undefined },
  { direction: "ltr" as const, blank: "0", expected: 0 },
  { direction: "rtl" as const, blank: "0", expected: 0 },
])(
  "preserves empty inheritance and explicit zero for inflation overrides in $direction ($expected)",
  ({ direction, blank, expected }) => {
    const onSavePlan = vi.fn();
    const plan = structuredClone(DEFAULT_RETIREMENT_PLAN);
    plan.expenses.items![0].inflationRate = 0.025;
    renderConfigurator(plan, onSavePlan, "ES", direction);
    fireEvent.click(screen.getByRole("button", { name: "Edit Retirement Spending" }));
    fireEvent.click(screen.getByText("Living").closest("button")!);
    const input = screen.getByPlaceholderText(/Plan.*2,0/);
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: blank } });
    fireEvent.blur(input);
    fireEvent.click(screen.getAllByRole("button", { name: "Save" })[0]);
    expect(onSavePlan).toHaveBeenCalledOnce();
    expect(onSavePlan.mock.calls[0][0].expenses.items[0].inflationRate).toBe(expected);
  },
);
