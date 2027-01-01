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
  retirementOverview?: RetirementOverview,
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
            retirementOverview={retirementOverview}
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

  it("saves a typed end age on the first click without tabbing out", async () => {
    const user = userEvent.setup();
    const onSavePlan = vi.fn<(plan: RetirementPlan) => void>();
    renderJob(onSavePlan);
    await user.type(screen.getByLabelText("Until age"), "70");
    expect(screen.getByText("Last paid at age 69")).toBeVisible();
    const save = screen.getAllByRole("button", { name: "Save" })[0];
    expect(save).toBeEnabled();
    await user.click(save);
    expect(onSavePlan).toHaveBeenCalledTimes(1);
    expect(onSavePlan.mock.calls[0][0].incomeStreams[0].endAge).toBe(70);
  });

  it("does not mark untouched or escaped ages dirty and commits Enter and clearing", async () => {
    const user = userEvent.setup();
    const onSavePlan = vi.fn<(plan: RetirementPlan) => void>();
    renderJob(onSavePlan);
    const age = screen.getByLabelText("Until age");
    const save = screen.getAllByRole("button", { name: "Save" })[0];
    await user.click(age);
    await user.tab();
    expect(save).toBeDisabled();
    await user.type(age, "70{Escape}");
    expect(age).toHaveValue("");
    expect(save).toBeDisabled();
    await user.type(age, "61{Enter}");
    expect(age).toHaveValue("67");
    await user.clear(age);
    await user.click(save);
    expect(onSavePlan.mock.calls[0][0].incomeStreams[0].endAge).toBeUndefined();
  });

  it("keeps a removal made before the age field blurs", () => {
    const onSavePlan = vi.fn<(plan: RetirementPlan) => void>();
    renderConfigurator(structuredClone(DEFAULT_RETIREMENT_PLAN), onSavePlan);
    fireEvent.click(screen.getByRole("button", { name: "Edit Retirement Spending" }));
    fireEvent.click(screen.getByRole("button", { name: /^Living/ }));
    fireEvent.change(screen.getByLabelText(/^To age/), { target: { value: "80" } });
    fireEvent.click(screen.getByRole("button", { name: "Remove Healthcare" }));
    fireEvent.click(screen.getAllByRole("button", { name: "Save" })[0]);

    expect(onSavePlan.mock.calls[0][0].expenses.items).toEqual([
      expect.objectContaining({ id: "living", endAge: 80 }),
    ]);
  });

  it("keeps a conversion to a fund made before the age field blurs", () => {
    const onSavePlan = vi.fn<(plan: RetirementPlan) => void>();
    renderJob(onSavePlan);
    fireEvent.change(screen.getByLabelText("Until age"), { target: { value: "70" } });
    fireEvent.click(screen.getByRole("button", { name: "Fund" }));
    saveIncomeSection();

    const stream = onSavePlan.mock.calls[0][0].incomeStreams[0];
    expect(stream.streamType).toBe("dc");
    expect(stream.endAge).toBeUndefined();
  });

  it("includes a pending age if Save fires before blur and preserves it for retry", async () => {
    const onSavePlan = vi
      .fn<(plan: RetirementPlan) => Promise<void>>()
      .mockRejectedValueOnce(new Error("rejected"))
      .mockResolvedValueOnce(undefined);
    renderJob(onSavePlan);
    const age = screen.getByLabelText("Until age");
    fireEvent.change(age, { target: { value: "71" } });
    saveIncomeSection();
    await waitFor(() => expect(age).toBeEnabled());
    expect(age).toHaveValue("71");
    saveIncomeSection();
    expect(await screen.findByRole("button", { name: "Edit Retirement Income" })).toBeVisible();
    expect(onSavePlan.mock.calls.map(([plan]) => plan.incomeStreams[0].endAge)).toEqual([71, 71]);
    fireEvent.click(screen.getByRole("button", { name: "Edit Retirement Income" }));
    fireEvent.click(screen.getByText("RRSP").closest("button")!);
    expect(screen.getByLabelText(/^Until age/)).toHaveValue("71");
  });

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
    expect(amountInput("Amount after tax")).toHaveValue("1,000");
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

  it.each(["Month", "Year"])(
    "keeps the amount typed per %s when the row becomes one time and back",
    (unit) => {
      const onSavePlan = vi.fn<(plan: RetirementPlan) => void>();
      renderConfigurator(structuredClone(DEFAULT_RETIREMENT_PLAN), onSavePlan);
      fireEvent.click(screen.getByRole("button", { name: "Edit Retirement Spending" }));
      fireEvent.click(screen.getByText("Living").closest("button")!);
      fireEvent.click(screen.getByRole("button", { name: unit }));
      const recurring = unit === "Year" ? "Yearly spending" : "Monthly spending";
      typeInto(amountInput(recurring), "20000");

      fireEvent.click(screen.getByRole("button", { name: "One time" }));
      expect(amountInput("Amount")).toHaveValue("20,000");
      fireEvent.click(screen.getByRole("button", { name: "Repeats" }));
      expect(amountInput(recurring)).toHaveValue("20,000");
      fireEvent.click(screen.getByRole("button", { name: "One time" }));
      fireEvent.click(screen.getAllByRole("button", { name: "Save" })[0]);

      const saved = onSavePlan.mock.calls[0][0].expenses.items[0];
      expect(saved.monthlyAmount * 12).toBeCloseTo(20_000, 6);
    },
  );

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

  const retireAge = DEFAULT_RETIREMENT_PLAN.personal.targetRetirementAge;
  const horizonAge = DEFAULT_RETIREMENT_PLAN.personal.planningHorizonAge;
  const currentAge = DEFAULT_RETIREMENT_PLAN.personal.currentAge;

  const countSwitch = () => screen.getByRole("switch", { name: "Count it before retirement" });

  it("takes a new one-time bill at an age before retirement and counts it there", () => {
    const onSavePlan = vi.fn<(plan: RetirementPlan) => void>();
    renderConfigurator(structuredClone(DEFAULT_RETIREMENT_PLAN), onSavePlan);
    fireEvent.click(screen.getByRole("button", { name: "Edit Retirement Spending" }));
    fireEvent.click(screen.getByText("Healthcare").closest("button")!);

    // The rule is on the screen before anything is saved.
    fireEvent.click(screen.getByRole("button", { name: "One time" }));
    expect(countSwitch()).toBeChecked();
    typeInto(screen.getByLabelText(/^At age/), String(retireAge - 10));
    expect(
      screen.getByText(
        new RegExp(`^Paid from your savings at age ${retireAge - 10}, retired or not`),
      ),
    ).toBeVisible();
    fireEvent.click(screen.getAllByRole("button", { name: "Save" })[0]);

    expect(onSavePlan.mock.calls[0][0].expenses.items[1]).toMatchObject({
      startAge: retireAge - 10,
      endAge: retireAge - 9,
      appliesWhileSaving: true,
    });
  });

  it("keeps the start of income that becomes one time, and counts it there", () => {
    const onSavePlan = vi.fn<(plan: RetirementPlan) => void>();
    renderFund(
      { streamType: "db", monthlyAmount: 1_000, currentValue: undefined, startAge: retireAge - 5 },
      onSavePlan,
    );

    fireEvent.click(screen.getByRole("button", { name: "One time" }));
    expect(countSwitch()).toBeChecked();
    expect(
      screen.getByText(
        new RegExp(
          `^Counted at age ${retireAge - 5}, retired or not: it first pays what is due that year`,
        ),
      ),
    ).toBeVisible();
    typeInto(amountInput("At age"), String(retireAge - 3));
    saveIncomeSection();

    expect(onSavePlan.mock.calls[0][0].incomeStreams[0]).toMatchObject({
      startAge: retireAge - 3,
      endAge: retireAge - 2,
      appliesWhileSaving: true,
    });
  });

  // A one-time amount saved before it could be counted while saving, which is every
  // one saved by an earlier version: it has no marker.
  const legacyBill = (at: number): RetirementPlan => ({
    ...structuredClone(DEFAULT_RETIREMENT_PLAN),
    expenses: {
      items: [{ id: "roof", label: "Roof", monthlyAmount: 500, startAge: at, endAge: at + 1 }],
    },
  });
  const editRoof = () => {
    fireEvent.click(screen.getByRole("button", { name: "Edit Retirement Spending" }));
    fireEvent.click(screen.getByText("Roof").closest("button")!);
  };

  it("moves a one-time amount saved without the marker without counting it", () => {
    const onSavePlan = vi.fn<(plan: RetirementPlan) => void>();
    renderConfigurator(legacyBill(retireAge + 2), onSavePlan);
    editRoof();

    // Moving it before retirement is not a decision to count it there.
    expect(countSwitch()).not.toBeChecked();
    typeInto(screen.getByLabelText(/^At age/), String(retireAge - 3));
    expect(
      screen.getByText(`Counted only if you have retired by age ${retireAge - 3}.`),
    ).toBeVisible();
    fireEvent.click(screen.getAllByRole("button", { name: "Save" })[0]);

    const saved = onSavePlan.mock.calls[0][0].expenses.items[0];
    expect(saved).toMatchObject({ startAge: retireAge - 3, endAge: retireAge - 2 });
    expect(saved.appliesWhileSaving).toBeUndefined();
  });

  it("keeps the age of a new bill that is switched off and then moved", () => {
    const onSavePlan = vi.fn<(plan: RetirementPlan) => void>();
    renderConfigurator(structuredClone(DEFAULT_RETIREMENT_PLAN), onSavePlan);
    fireEvent.click(screen.getByRole("button", { name: "Edit Retirement Spending" }));
    fireEvent.click(screen.getByText("Healthcare").closest("button")!);
    fireEvent.click(screen.getByRole("button", { name: "One time" }));
    typeInto(screen.getByLabelText(/^At age/), String(retireAge - 10));

    // Switched off because something else covers it, then moved by two years: it
    // stays out of the plan, and is not pushed into retirement.
    fireEvent.click(countSwitch());
    typeInto(screen.getByLabelText(/^At age/), String(retireAge - 8));
    fireEvent.click(screen.getAllByRole("button", { name: "Save" })[0]);

    const saved = onSavePlan.mock.calls[0][0].expenses.items[1];
    expect(saved).toMatchObject({ startAge: retireAge - 8, endAge: retireAge - 7 });
    expect(saved.appliesWhileSaving).toBeUndefined();
  });

  it("moves an age already past to this year when an amount becomes one time", () => {
    const onSavePlan = vi.fn<(plan: RetirementPlan) => void>();
    const plan = structuredClone(DEFAULT_RETIREMENT_PLAN);
    plan.expenses.items[1].startAge = currentAge - 5;
    renderConfigurator(plan, onSavePlan);
    fireEvent.click(screen.getByRole("button", { name: "Edit Retirement Spending" }));
    fireEvent.click(screen.getByText("Healthcare").closest("button")!);
    fireEvent.click(screen.getByRole("button", { name: "One time" }));
    fireEvent.click(screen.getAllByRole("button", { name: "Save" })[0]);
    expect(onSavePlan.mock.calls[0][0].expenses.items[1]).toMatchObject({
      startAge: currentAge,
      endAge: currentAge + 1,
      appliesWhileSaving: true,
    });
  });

  it("says an age already past is not counted, whichever way the switch is set", () => {
    const plan = structuredClone(DEFAULT_RETIREMENT_PLAN);
    plan.expenses.items[1] = {
      ...plan.expenses.items[1],
      startAge: currentAge - 5,
      endAge: currentAge - 4,
      appliesWhileSaving: true,
    };
    renderConfigurator(plan, vi.fn());
    fireEvent.click(screen.getByRole("button", { name: "Edit Retirement Spending" }));
    fireEvent.click(screen.getByText("Healthcare").closest("button")!);
    const past = `Age ${currentAge - 5} has passed, so this amount is no longer counted.`;
    expect(screen.getByText(past)).toBeInTheDocument();
    expect(screen.queryByText(/Paid from your savings/)).toBeNull();
    fireEvent.click(screen.getByRole("switch", { name: "Count it before retirement" }));
    expect(screen.getByText(past)).toBeInTheDocument();
  });

  it("does the same for income that started in the past", () => {
    const onSavePlan = vi.fn<(plan: RetirementPlan) => void>();
    renderFund(
      { streamType: "db", monthlyAmount: 1_000, currentValue: undefined, startAge: currentAge - 5 },
      onSavePlan,
    );
    fireEvent.click(screen.getByRole("button", { name: "One time" }));
    saveIncomeSection();
    expect(onSavePlan.mock.calls[0][0].incomeStreams[0]).toMatchObject({
      startAge: currentAge,
      endAge: currentAge + 1,
      appliesWhileSaving: true,
    });
  });

  it("does the same for income saved without the marker", () => {
    const onSavePlan = vi.fn<(plan: RetirementPlan) => void>();
    renderFund(
      {
        streamType: "db",
        monthlyAmount: 1_000,
        currentValue: undefined,
        startAge: retireAge + 2,
        endAge: retireAge + 3,
      },
      onSavePlan,
    );

    expect(countSwitch()).not.toBeChecked();
    typeInto(amountInput("At age"), String(retireAge - 3));
    expect(
      screen.getByText(`Counted only if you have retired by age ${retireAge - 3}.`),
    ).toBeVisible();

    // Switched on and cancelled, nothing is written and it opens off again.
    fireEvent.click(countSwitch());
    expect(countSwitch()).toBeChecked();
    fireEvent.click(countSwitch());
    saveIncomeSection();

    const saved = onSavePlan.mock.calls[0][0].incomeStreams[0];
    expect(saved).toMatchObject({ startAge: retireAge - 3, endAge: retireAge - 2 });
    expect(saved.appliesWhileSaving).toBeUndefined();
  });

  it("leaves a bill that retirement moved past left out until it is switched on", () => {
    // Saved at 66 when retirement was 65. Retirement has since moved to 67.
    const onSavePlan = vi.fn<(plan: RetirementPlan) => void>();
    const at = retireAge + 1;
    const plan = legacyBill(at);
    plan.personal.targetRetirementAge = retireAge + 2;
    const saved = () => onSavePlan.mock.calls.at(-1)![0].expenses.items[0];
    renderConfigurator(plan, onSavePlan);
    expect(screen.getByText(/Before retirement, not counted/)).toBeVisible();
    editRoof();

    // Declined: saving something else writes no decision, and the age stays.
    expect(countSwitch()).not.toBeChecked();
    expect(screen.getByText(`Counted only if you have retired by age ${at}.`)).toBeVisible();
    fireEvent.change(screen.getByDisplayValue("Roof"), { target: { value: "New roof" } });
    fireEvent.click(screen.getAllByRole("button", { name: "Save" })[0]);
    expect(saved()).toMatchObject({ label: "New roof", startAge: at, endAge: at + 1 });
    expect(saved()).not.toHaveProperty("appliesWhileSaving", true);

    // Switched on and off again, it is still not a decision.
    fireEvent.click(countSwitch());
    expect(
      screen.getByText(new RegExp(`^Paid from your savings at age ${at}, retired or not`)),
    ).toBeVisible();
    fireEvent.click(countSwitch());
    fireEvent.click(screen.getAllByRole("button", { name: "Save" })[0]);
    expect(saved().appliesWhileSaving).toBeUndefined();

    // Confirmed: counted at its own age, which is not moved.
    fireEvent.click(countSwitch());
    fireEvent.click(screen.getAllByRole("button", { name: "Save" })[0]);
    expect(saved()).toMatchObject({ startAge: at, endAge: at + 1, appliesWhileSaving: true });
  });

  it("writes nothing when a switched-on bill is cancelled", () => {
    const onSavePlan = vi.fn<(plan: RetirementPlan) => void>();
    renderConfigurator(legacyBill(retireAge + 1), onSavePlan);
    editRoof();
    fireEvent.click(countSwitch());
    fireEvent.click(screen.getAllByRole("button", { name: "Cancel" })[0]);

    expect(onSavePlan).not.toHaveBeenCalled();
    editRoof();
    expect(countSwitch()).not.toBeChecked();
  });

  it("says a counted amount before retirement is counted", () => {
    const at = retireAge - 3;
    const plan = legacyBill(at);
    plan.expenses.items[0].appliesWhileSaving = true;
    plan.incomeStreams = [
      {
        id: "sale",
        label: "Sale",
        streamType: "db",
        startAge: at,
        endAge: at + 1,
        adjustForInflation: false,
        monthlyAmount: 1_000,
        appliesWhileSaving: true,
      },
    ];
    renderConfigurator(plan, vi.fn());

    expect(screen.getAllByText(/Before retirement, counted/)).toHaveLength(2);
    expect(screen.queryByText(/not counted/)).toBeNull();
  });

  it("keeps a new amount and the original age when the age edit is escaped", async () => {
    const user = userEvent.setup();
    const onSavePlan = vi.fn<(plan: RetirementPlan) => void>();
    renderConfigurator(legacyBill(retireAge + 1), onSavePlan);
    editRoof();

    typeInto(amountInput("Amount"), "9000");
    await user.type(screen.getByLabelText(/^At age/), "72{Escape}");
    await user.click(screen.getAllByRole("button", { name: "Save" })[0]);

    expect(onSavePlan.mock.calls[0][0].expenses.items[0]).toMatchObject({
      startAge: retireAge + 1,
      endAge: retireAge + 2,
      monthlyAmount: 750,
    });
  });

  it("uses the pending From age when switching to one time before blur", () => {
    const onSavePlan = vi.fn<(plan: RetirementPlan) => void>();
    const plan = structuredClone(DEFAULT_RETIREMENT_PLAN);
    plan.expenses.items[0].startAge = 65;
    renderConfigurator(plan, onSavePlan);
    fireEvent.click(screen.getByRole("button", { name: "Edit Retirement Spending" }));
    fireEvent.click(screen.getByRole("button", { name: /^Living/ }));
    fireEvent.change(screen.getByLabelText("From age"), { target: { value: "72" } });
    fireEvent.click(screen.getByRole("button", { name: "One time" }));
    fireEvent.click(screen.getAllByRole("button", { name: "Save" })[0]);

    expect(onSavePlan.mock.calls[0][0].expenses.items[0]).toMatchObject({
      startAge: 72,
      endAge: 73,
      monthlyAmount: plan.expenses.items[0].monthlyAmount / 12,
      appliesWhileSaving: true,
    });
  });

  it("keeps the start of spending that becomes one time, and counts it there", () => {
    const onSavePlan = vi.fn<(plan: RetirementPlan) => void>();
    renderConfigurator(
      {
        ...structuredClone(DEFAULT_RETIREMENT_PLAN),
        expenses: {
          items: [{ id: "car", label: "Car", monthlyAmount: 500, startAge: retireAge - 10 }],
        },
      },
      onSavePlan,
    );
    fireEvent.click(screen.getByRole("button", { name: "Edit Retirement Spending" }));
    fireEvent.click(screen.getByText("Car").closest("button")!);

    fireEvent.click(screen.getByRole("button", { name: "One time" }));
    fireEvent.click(screen.getAllByRole("button", { name: "Save" })[0]);

    expect(onSavePlan.mock.calls[0][0].expenses.items[0]).toMatchObject({
      startAge: retireAge - 10,
      endAge: retireAge - 9,
      appliesWhileSaving: true,
    });
  });

  it("keeps a confirmed one-time amount confirmed, and drops that when it stops being one", () => {
    const onSavePlan = vi.fn<(plan: RetirementPlan) => void>();
    const at = retireAge + 2;
    renderConfigurator(
      {
        ...structuredClone(DEFAULT_RETIREMENT_PLAN),
        expenses: {
          items: [
            { id: "roof", label: "Roof", monthlyAmount: 500, startAge: at, endAge: at + 1 },
            {
              id: "car",
              label: "Car",
              monthlyAmount: 500,
              startAge: at,
              endAge: at + 1,
              appliesWhileSaving: true,
            },
          ],
        },
        incomeStreams: [
          {
            id: "sale",
            label: "Sale",
            streamType: "db",
            startAge: at,
            endAge: at + 1,
            adjustForInflation: false,
            monthlyAmount: 1_000,
            appliesWhileSaving: true,
          },
        ],
      },
      onSavePlan,
    );
    const saved = () => onSavePlan.mock.calls.at(-1)![0];

    // Changing the amount or the age leaves both the legacy row and the confirmed one
    // as they were saved.
    fireEvent.click(screen.getByRole("button", { name: "Edit Retirement Spending" }));
    fireEvent.click(screen.getByText("Roof").closest("button")!);
    typeInto(screen.getByLabelText(/^At age/), String(at + 1));
    fireEvent.click(screen.getByText("Roof").closest("button")!);
    fireEvent.click(screen.getByText("Car").closest("button")!);
    typeInto(screen.getByLabelText(/^At age/), String(at + 1));
    fireEvent.click(screen.getAllByRole("button", { name: "Save" })[0]);
    expect(saved().expenses.items[0].appliesWhileSaving).toBeUndefined();
    expect(saved().expenses.items[1]).toMatchObject({
      startAge: at + 1,
      endAge: at + 2,
      appliesWhileSaving: true,
    });

    // Made to repeat, it is no longer the amount that was confirmed. The editor is
    // still open on it.
    fireEvent.click(screen.getByRole("button", { name: "Repeats" }));
    fireEvent.click(screen.getAllByRole("button", { name: "Save" })[0]);
    expect(saved().expenses.items[1].appliesWhileSaving).toBeUndefined();

    // The same for a receipt that becomes a fund.
    fireEvent.click(screen.getByRole("button", { name: "Edit Retirement Income" }));
    fireEvent.click(screen.getByText("Sale").closest("button")!);
    fireEvent.click(screen.getByRole("button", { name: "Fund" }));
    saveIncomeSection();
    expect(saved().incomeStreams[0]).toMatchObject({ streamType: "dc" });
    expect(saved().incomeStreams[0].appliesWhileSaving).toBeUndefined();
  });

  it("keeps amounts that repeat to two years or more", () => {
    const onSavePlan = vi.fn<(plan: RetirementPlan) => void>();
    renderConfigurator(
      {
        ...structuredClone(DEFAULT_RETIREMENT_PLAN),
        incomeStreams: [
          {
            id: "job",
            label: "Job",
            streamType: "db",
            startAge: 40,
            adjustForInflation: false,
            monthlyAmount: 1_000,
          },
        ],
      },
      onSavePlan,
    );
    fireEvent.click(screen.getByRole("button", { name: "Edit Retirement Income" }));
    fireEvent.click(screen.getByText("Job").closest("button")!);
    // One year would make it a one-time amount dated before retirement.
    typeInto(screen.getByLabelText("Until age"), "41");
    saveIncomeSection();
    expect(onSavePlan.mock.calls[0][0].incomeStreams[0]).toMatchObject({
      startAge: 40,
      endAge: 42,
    });

    fireEvent.click(screen.getByRole("button", { name: "Edit Retirement Spending" }));
    fireEvent.click(screen.getByText("Healthcare").closest("button")!);
    typeInto(screen.getByLabelText("From age"), "40");
    typeInto(screen.getByLabelText(/^To age/), "41");
    typeInto(screen.getByLabelText("From age"), "45");
    // The same gap holds from the current age when no start is set.
    const currentAge = DEFAULT_RETIREMENT_PLAN.personal.currentAge;
    fireEvent.click(screen.getByText("Healthcare").closest("button")!);
    fireEvent.click(screen.getByText("Living").closest("button")!);
    typeInto(screen.getByLabelText(/^To age/), String(currentAge + 1));
    typeInto(screen.getByLabelText("From age"), String(currentAge));
    fireEvent.click(screen.getAllByRole("button", { name: "Save" })[0]);

    const [living, healthcare] = onSavePlan.mock.calls[1][0].expenses.items;
    expect(healthcare).toMatchObject({ startAge: 40, endAge: 42 });
    expect(living).toMatchObject({ startAge: currentAge, endAge: currentAge + 2 });
  });

  it("caps the income start using the pending Until age before blur", () => {
    const onSavePlan = vi.fn<(plan: RetirementPlan) => void>();
    renderJob(onSavePlan);
    fireEvent.change(screen.getByLabelText("Until age"), { target: { value: "70" } });
    typeInto(amountInput("Start age"), "75");
    saveIncomeSection();

    expect(onSavePlan.mock.calls[0][0].incomeStreams[0]).toMatchObject({
      startAge: 68,
      endAge: 70,
    });
  });

  it("keeps ending income repeating when its start is moved", () => {
    const onSavePlan = vi.fn<(plan: RetirementPlan) => void>();
    renderFund(
      { streamType: "db", monthlyAmount: 1_000, currentValue: undefined, startAge: 60, endAge: 65 },
      onSavePlan,
    );

    // Past the end: it stops two years short, and the end stays.
    typeInto(amountInput("Start age"), "70");
    saveIncomeSection();

    expect(onSavePlan.mock.calls[0][0].incomeStreams[0]).toMatchObject({
      startAge: 63,
      endAge: 65,
    });
  });

  it("takes an end age for income that starts at the plan's last age", () => {
    const onSavePlan = vi.fn<(plan: RetirementPlan) => void>();
    renderFund(
      { streamType: "db", monthlyAmount: 1_000, currentValue: undefined, startAge: horizonAge },
      onSavePlan,
    );

    typeInto(screen.getByLabelText("Until age"), String(horizonAge));
    saveIncomeSection();

    expect(onSavePlan.mock.calls[0][0].incomeStreams[0].endAge).toBe(horizonAge + 2);
  });

  it("says which items are over before retirement starts", () => {
    const job = (id: string, endAge: number) => ({
      id,
      label: id,
      streamType: "db" as const,
      startAge: retireAge - 5,
      endAge,
      adjustForInflation: false,
      monthlyAmount: 1_000,
    });
    const plan: RetirementPlan = {
      ...structuredClone(DEFAULT_RETIREMENT_PLAN),
      expenses: {
        items: [
          { id: "living", label: "Living", monthlyAmount: 3_000 },
          {
            id: "car",
            label: "Car",
            monthlyAmount: 500,
            startAge: retireAge - 5,
            endAge: retireAge,
          },
        ],
      },
      incomeStreams: [job("Job", retireAge), job("Bridge", retireAge + 2)],
    };
    const note = "Before retirement, not counted";
    const meta = (label: string) => screen.getByText(label).nextElementSibling?.textContent;
    renderConfigurator(plan, vi.fn());

    expect(meta("Car")).toContain(note);
    expect(meta("Job")).toContain(note);
    expect(meta("Living")).not.toContain(note);
    expect(meta("Bridge")).not.toContain(note);

    // Neither total counts a row that says it is not counted.
    const [spendingTotal, incomeTotal] = screen
      .getAllByText("Total")
      .map((label) => label.parentElement?.textContent);
    expect(spendingTotal).toContain("3,000");
    expect(incomeTotal).toContain("1,000");
    expect(incomeTotal).not.toContain("2,000");
  });

  it("counts from the age a late FIRE plan really retires at", () => {
    const plan: RetirementPlan = {
      ...structuredClone(DEFAULT_RETIREMENT_PLAN),
      expenses: {
        items: [
          {
            id: "trip",
            label: "Trip",
            monthlyAmount: 500,
            startAge: retireAge,
            endAge: retireAge + 1,
          },
          { id: "living", label: "Living", monthlyAmount: 3_000 },
          // Still running at the desired age, over by the time the plan retires.
          { id: "rent", label: "Rent", monthlyAmount: 700, endAge: retireAge + 2 },
        ],
      },
    };
    renderConfigurator(plan, vi.fn(), "en-US", "ltr", {
      retirementStartAge: retireAge + 3,
    } as unknown as RetirementOverview);

    expect(screen.getAllByText(/Before retirement, not counted/)).toHaveLength(2);
    const total = screen.getByText("Total").parentElement?.textContent;
    expect(total).toContain("3,000");
    expect(total).not.toContain("3,700");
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

describe("Retirement editor draft preservation", () => {
  function editLiving(
    onSave: (plan: RetirementPlan) => void,
    plan = structuredClone(DEFAULT_RETIREMENT_PLAN),
  ) {
    renderConfigurator(plan, onSave);
    fireEvent.click(screen.getByRole("button", { name: "Edit Retirement Spending" }));
    fireEvent.click(screen.getByText("Living").closest("button")!);
  }

  it("preserves the age of an excluded bill when tabbing through it to rename it", () => {
    const saved = vi.fn<(plan: RetirementPlan) => void>();
    const plan = structuredClone(DEFAULT_RETIREMENT_PLAN);
    const startAge = plan.personal.targetRetirementAge - 3;
    const dates = { startAge, endAge: startAge + 1 };
    Object.assign(plan.expenses.items[0], dates);
    editLiving(saved, plan);
    const age = screen.getByDisplayValue(String(startAge));
    fireEvent.focus(age);
    fireEvent.blur(age);
    fireEvent.change(screen.getByDisplayValue("Living"), { target: { value: "Roof" } });
    fireEvent.click(screen.getAllByRole("button", { name: "Save" })[0]);
    expect(saved.mock.calls[0][0].expenses.items[0]).toMatchObject({ ...dates, label: "Roof" });
  });

  it.each(["income", "spending"])(
    "keeps a yearly %s draft in its original unit across a storage event",
    (kind) => {
      const saved = vi.fn<(plan: RetirementPlan) => void>();
      if (kind === "income") {
        renderFund({ streamType: "db", monthlyAmount: 1000, currentValue: undefined }, saved);
      } else {
        editLiving(saved);
      }
      fireEvent.click(screen.getByRole("button", { name: "Year" }));
      const input = screen.getByLabelText(
        kind === "income" ? "Yearly income after tax" : "Yearly spending",
        { selector: "input[type=text]" },
      );
      fireEvent.focus(input);
      fireEvent.change(input, { target: { value: "24000" } });
      const key = Object.keys(localStorage).find((k) =>
        k.endsWith("retirement-planner-amount-period"),
      );
      expect(key).toBeTruthy();
      fireEvent(window, new StorageEvent("storage", { key, newValue: '"month"' }));
      fireEvent.blur(input);
      fireEvent.click(screen.getAllByRole("button", { name: "Save" })[0]);
      const plan = saved.mock.calls[0][0];
      const item = kind === "income" ? plan.incomeStreams[0] : plan.expenses.items[0];
      expect(item.monthlyAmount).toBe(2000);
    },
  );
});
