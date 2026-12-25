import { ActivityType } from "@/lib/constants";
import { render, screen, waitFor } from "@/test/render";
import userEvent from "@testing-library/user-event";
import { useRef, type ReactElement } from "react";
import { FormProvider, useForm } from "react-hook-form";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ActivityDetails } from "@/lib/types";
import type { AccountSelectOption } from "../../forms/fields";
import type { NewActivityFormValues } from "../../forms/schemas";
import type { IncomeAmountTypedLast } from "../../forms/use-income-amounts";
import { MobileDetailsStep } from "../mobile-details-step";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { zodResolver } from "@hookform/resolvers/zod";
import { baseActivitySchema } from "../../forms/schemas";
import { useActivityMutations } from "../../../hooks/use-activity-mutations";
import { SheetNavigation } from "@wealthfolio/ui";

const updateActivity = vi.hoisted(() => vi.fn());
const settings = vi.hoisted(() => ({ baseCurrency: "CAD" }));
vi.mock("@/adapters", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/adapters")>()),
  updateActivity,
}));

vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ settings }),
}));

// The account picker's command list scrolls its highlighted row into view.
if (!HTMLElement.prototype.scrollIntoView) {
  HTMLElement.prototype.scrollIntoView = () => undefined;
}

const accounts: AccountSelectOption[] = [
  { value: "cad-account", label: "CAD account", currency: "CAD" },
  { value: "other-account", label: "Other CAD account", currency: "CAD" },
];

function renderWithQueries(ui: ReactElement) {
  const queryClient = new QueryClient();
  return render(ui, {
    wrapper: ({ children }) => (
      <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
    ),
  });
}

function TestForm({
  currency,
  options = accounts,
  onSubmit = vi.fn(),
  isEditing = true,
  fxRate,
  activityType = ActivityType.DEPOSIT,
  defaults,
  originalActivity,
}: {
  currency: string;
  options?: AccountSelectOption[];
  onSubmit?: (values: NewActivityFormValues) => void;
  isEditing?: boolean;
  fxRate?: number;
  activityType?:
    | typeof ActivityType.DEPOSIT
    | typeof ActivityType.TRANSFER_OUT
    | typeof ActivityType.INTEREST
    | typeof ActivityType.BUY;
  defaults?: {
    assetId?: string;
    symbolQuoteCcy?: string;
    toAccountId?: string;
    transferMode?: "cash" | "securities";
    isExternal?: boolean;
    sourceCurrency?: string;
    destinationCurrency?: string;
  };
  originalActivity?: Partial<ActivityDetails>;
}) {
  const form = useForm<NewActivityFormValues>({
    resolver: zodResolver(baseActivitySchema.passthrough()) as never,
    defaultValues: {
      activityType,
      accountId: "cad-account",
      activityDate: new Date("2026-09-01T12:00:00Z"),
      amount: 100,
      currency,
      fxRate,
      ...defaults,
    },
  });
  const amountWasEdited = useRef(false);
  const incomeAmountTypedLast = useRef<IncomeAmountTypedLast>("gross");
  // The form's phone sheet, where the account picker opens as a screen.
  return (
    <SheetNavigation>
      <FormProvider {...form}>
        <form onSubmit={form.handleSubmit(onSubmit)}>
          <MobileDetailsStep
            accounts={options}
            activityType={activityType}
            isEditing={isEditing}
            originalActivity={originalActivity}
            amountWasEdited={amountWasEdited}
            incomeAmountTypedLast={incomeAmountTypedLast}
          />
          <output data-testid="currency">{form.watch("currency")}</output>
          <button type="submit">Save test activity</button>
        </form>
      </FormProvider>
    </SheetNavigation>
  );
}

function TestEdit({ options }: { options: AccountSelectOption[] }) {
  const { updateActivityMutation } = useActivityMutations();
  return (
    <TestForm
      currency="USD"
      fxRate={1.2}
      options={options}
      onSubmit={(values) => {
        void updateActivityMutation.mutateAsync({ ...values, id: "synthetic-mobile" });
      }}
    />
  );
}

describe("mobile activity currency backfill", () => {
  it("opens an edited foreign cash currency, not the account currency", () => {
    renderWithQueries(
      <TestForm
        currency="EUR"
        defaults={{ symbolQuoteCcy: "EUR" }}
        originalActivity={{ assetQuoteCcy: null }}
      />,
    );
    expect(screen.getByTestId("advanced-options-button")).toHaveAttribute("aria-expanded", "true");
  });

  it("keeps an edited cash activity in the account currency closed", () => {
    renderWithQueries(<TestForm currency="CAD" />);
    expect(screen.getByTestId("advanced-options-button")).toHaveAttribute("aria-expanded", "false");
  });

  it.each([
    ["CAD", false],
    ["USD", true],
  ])(
    "uses an excluded card's own currency for an edited interest activity in %s",
    (currency, open) => {
      settings.baseCurrency = "USD";
      renderWithQueries(
        <TestForm
          currency={currency}
          activityType={ActivityType.INTEREST}
          options={[
            {
              ...accounts[0],
              accountType: "CREDIT_CARD",
              restrictionLevel: "blocked",
            },
          ]}
        />,
      );
      expect(screen.getByTestId("advanced-options-button")).toHaveAttribute(
        "aria-expanded",
        String(open),
      );
      if (open) expect(screen.queryByRole("button", { name: "CAD" })).not.toBeInTheDocument();
    },
  );

  it.each([
    ["EUR", false],
    ["USD", true],
  ])("compares an edited trade in %s with its actual asset quote currency", (currency, open) => {
    renderWithQueries(
      <TestForm
        currency={currency}
        activityType={ActivityType.BUY}
        defaults={{ assetId: "SYNTHETIC", symbolQuoteCcy: "CAD" }}
        originalActivity={{ assetId: "synthetic", assetQuoteCcy: "EUR" }}
      />,
    );
    expect(screen.getByTestId("advanced-options-button")).toHaveAttribute(
      "aria-expanded",
      String(open),
    );
  });

  it.each([
    ["source", "HKD", "CAD", true],
    ["destination", "CAD", "HKD", true],
    ["neither", "CAD", "CAD", false],
  ])(
    "opens for an edited internal transfer's %s currency override",
    (_field, sourceCurrency, destinationCurrency, open) => {
      renderWithQueries(
        <TestForm
          currency={sourceCurrency}
          activityType={ActivityType.TRANSFER_OUT}
          defaults={{
            toAccountId: "other-account",
            transferMode: "cash",
            isExternal: false,
            sourceCurrency,
            destinationCurrency,
          }}
        />,
      );
      expect(screen.getByTestId("advanced-options-button")).toHaveAttribute(
        "aria-expanded",
        String(open),
      );
    },
  );

  it.each([
    ["CAD", false],
    ["USD", true],
  ])(
    "compares USD-to-CAD transfer legs to their own accounts (destination %s)",
    (destinationCurrency, open) => {
      renderWithQueries(
        <TestForm
          currency="USD"
          activityType={ActivityType.TRANSFER_OUT}
          options={[
            { ...accounts[0], currency: "USD" },
            { ...accounts[1], currency: "CAD" },
          ]}
          defaults={{
            toAccountId: "other-account",
            transferMode: "cash",
            isExternal: false,
            sourceCurrency: "USD",
            destinationCurrency,
          }}
        />,
      );
      expect(screen.getByTestId("advanced-options-button")).toHaveAttribute(
        "aria-expanded",
        String(open),
      );
    },
  );

  it.each(["CAD", "EUR"])("submits the correct FX patch for an account in %s", async (currency) => {
    updateActivity.mockReset().mockResolvedValue({ id: "synthetic-mobile" });
    renderWithQueries(<TestEdit options={[accounts[0], { ...accounts[1], currency }]} />);
    const user = userEvent.setup();
    await user.click(screen.getByRole("combobox", { name: "Account" }));
    await user.click(screen.getByRole("option", { name: /Other CAD account/ }));
    await user.click(screen.getByRole("button", { name: "Save test activity" }));
    await waitFor(() => expect(updateActivity).toHaveBeenCalled());
    expect(JSON.parse(JSON.stringify(updateActivity.mock.calls[0][0]))).toMatchObject({
      currency: "USD",
      fxRate: currency === "CAD" ? "1.2" : null,
    });
  });
  beforeEach(() => {
    localStorage.clear();
    settings.baseCurrency = "CAD";
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
  });
  afterEach(() => vi.unstubAllGlobals());
  it.each([true, false])(
    "handles an explicit account change with isEditing=%s",
    async (isEditing) => {
      const onSubmit = vi.fn();
      renderWithQueries(<TestForm currency="USD" isEditing={isEditing} onSubmit={onSubmit} />);
      const user = userEvent.setup();
      await user.click(screen.getByRole("combobox", { name: "Account" }));
      await user.click(screen.getByRole("option", { name: /Other CAD account/ }));
      await user.click(screen.getByRole("button", { name: "Save test activity" }));
      await waitFor(() => expect(onSubmit).toHaveBeenCalled());
      expect(onSubmit.mock.calls[0][0].accountId).toBe("other-account");
      expect(onSubmit.mock.calls[0][0].currency).toBe(isEditing ? "USD" : "CAD");
    },
  );
  it("preserves a stored activity currency when saving without edits", async () => {
    const onSubmit = vi.fn();
    renderWithQueries(<TestForm currency="USD" onSubmit={onSubmit} />);
    await userEvent.setup().click(screen.getByRole("button", { name: "Save test activity" }));
    await waitFor(() => expect(onSubmit).toHaveBeenCalled());
    expect(onSubmit.mock.calls[0][0].currency).toBe("USD");
  });

  it("preserves the stored currency when account options arrive later", async () => {
    const { rerender } = renderWithQueries(<TestForm currency="USD" options={[]} />);
    rerender(<TestForm currency="USD" />);
    await waitFor(() => expect(screen.getByTestId("currency")).toHaveTextContent("USD"));
  });

  it("still fills an empty currency when account options arrive later", async () => {
    const { rerender } = renderWithQueries(<TestForm currency="" options={[]} />);
    rerender(<TestForm currency="" />);
    await waitFor(() => expect(screen.getByTestId("currency")).toHaveTextContent("CAD"));
  });
});

vi.mock("@/features/spending/components/activity-split-review-provider", () => ({
  useActivitySplitReview: () => async (updates: unknown[]) => updates,
  useInternalTransferPairSplitReview: () => async (request: unknown) => request,
  isActivityEditCancelled: () => false,
}));
