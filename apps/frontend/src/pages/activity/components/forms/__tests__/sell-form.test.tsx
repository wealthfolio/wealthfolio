import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, waitFor } from "@/test/render";
import userEvent from "@testing-library/user-event";
import { SellForm } from "../sell-form";
import { ACTIVITY_SUBTYPES, ActivityStatus, ActivityType } from "@/lib/constants";
import type { AccountSelectOption } from "../fields";
import type { ActivityDetails, Holding } from "@/lib/types";

interface UseHoldingsResult {
  holdings: Holding[];
  isLoading: boolean;
  isFetching?: boolean;
  isError?: boolean;
}

const holdingsHook = vi.hoisted(() => ({
  useHoldings: vi.fn<() => UseHoldingsResult>(() => ({
    holdings: [],
    isLoading: false,
  })),
}));

// Mock useSettings hook to avoid AuthProvider dependency
vi.mock("@/hooks/use-settings", () => ({
  useSettings: () => ({
    data: { baseCurrency: "USD" },
    isLoading: false,
    error: null,
  }),
}));

// Mock the useHoldings hook
vi.mock("@/hooks/use-holdings", () => ({
  useHoldings: holdingsHook.useHoldings,
}));

// Mock the fields components
vi.mock("../fields", async () => {
  const { useFormContext } =
    await vi.importActual<typeof import("react-hook-form")>("react-hook-form");
  // Like MoneyInput, an empty amount is undefined rather than NaN.
  const emptyAsUndefined = (value: string) => (value === "" ? undefined : Number(value));

  return {
    AccountSelect: ({ name, accounts }: { name: string; accounts: AccountSelectOption[] }) => {
      const { register } = useFormContext();

      return (
        <select data-testid={`select-${name}`} {...register(name)}>
          <option value="">Select account...</option>
          {accounts.map((acc) => (
            <option key={acc.value} value={acc.value}>
              {acc.label}
            </option>
          ))}
        </select>
      );
    },
    SymbolSearch: ({ name }: { name: string }) => {
      const { register } = useFormContext();

      return <input data-testid={`symbol-search-${name}`} {...register(name)} />;
    },
    DatePicker: ({ name, label }: { name: string; label: string }) => (
      <div data-testid={`date-picker-${name}`}>{label}</div>
    ),
    AmountInput: ({
      name,
      label,
      maxDecimalPlaces,
    }: {
      name: string;
      label: string;
      maxDecimalPlaces?: number;
    }) => {
      const { register } = useFormContext();

      return (
        <div>
          <label htmlFor={name}>{label}</label>
          <input
            data-testid={`input-${name}`}
            data-max-decimal-places={maxDecimalPlaces}
            type="number"
            id={name}
            {...register(name, { setValueAs: emptyAsUndefined })}
          />
        </div>
      );
    },
    // The lines editor is left out; its total renders like an amount input.
    ChargeLinesField: ({
      totalName: name,
      label,
      maxDecimalPlaces,
    }: {
      totalName: string;
      label: string;
      maxDecimalPlaces?: number;
    }) => {
      const { register } = useFormContext();

      return (
        <div>
          <label htmlFor={name}>{label}</label>
          <input
            data-testid={`input-${name}`}
            data-max-decimal-places={maxDecimalPlaces}
            type="number"
            id={name}
            {...register(name, { setValueAs: emptyAsUndefined })}
          />
        </div>
      );
    },
    QuantityInput: ({
      name,
      label,
      action,
    }: {
      name: string;
      label: string;
      action?: React.ReactNode;
    }) => {
      const { register } = useFormContext();

      return (
        <div>
          <label htmlFor={name}>{label}</label>
          {action}
          <input
            data-testid={`input-${name}`}
            type="number"
            id={name}
            step="any"
            {...register(name, { valueAsNumber: true })}
          />
        </div>
      );
    },
    DescriptionInput: () => null,
    NotesInput: ({ name, label }: { name: string; label: string }) => {
      const { register } = useFormContext();

      return (
        <div>
          <label htmlFor={name}>{label}</label>
          <textarea data-testid={`textarea-${name}`} id={name} {...register(name)} />
        </div>
      );
    },
    OptionContractFields: () => {
      const { register } = useFormContext();
      return (
        <div data-testid="option-contract-fields">
          <input data-testid="input-underlyingSymbol" {...register("underlyingSymbol")} />
          <input
            data-testid="input-strikePrice"
            type="number"
            {...register("strikePrice", { valueAsNumber: true })}
          />
          <input data-testid="input-expirationDate" {...register("expirationDate")} />
        </div>
      );
    },
    PositionIntentSelector: ({ name = "subtype" }: { name?: string }) => {
      const { setValue, watch } = useFormContext();
      const value = watch(name);
      return (
        <div data-testid="position-intent-selector" data-value={value ?? ""}>
          <button type="button" onClick={() => setValue(name, "POSITION_OPEN")}>
            Open
          </button>
          <button type="button" onClick={() => setValue(name, "POSITION_CLOSE")}>
            Close
          </button>
        </div>
      );
    },
    StockTradeIntentSelector: () => <div data-testid="stock-trade-intent-selector" />,
    AssetTypeSelector: ({ name }: { name: string }) => (
      <div data-testid={`asset-type-selector-${name}`} />
    ),
    AdvancedOptionsSection: ({ children }: { children?: React.ReactNode }) => (
      <div data-testid="advanced-options-section">{children}</div>
    ),
    FormSection: ({
      action,
      children,
    }: {
      action?: React.ReactNode;
      children?: React.ReactNode;
    }) => (
      <div data-testid="form-section">
        {action}
        {children}
      </div>
    ),
    TradeTotalInput: ({
      calculatedAmount,
      onCustomChange,
      maxDecimalPlaces,
    }: {
      calculatedAmount?: number;
      onCustomChange: (isCustom: boolean) => void;
      maxDecimalPlaces?: number;
    }) => {
      const { register } = useFormContext();
      return (
        <input
          data-testid="input-amount"
          data-calculated-amount={calculatedAmount ?? ""}
          data-max-decimal-places={maxDecimalPlaces}
          type="number"
          {...register("amount", {
            setValueAs: (value) => (value === "" ? undefined : Number(value)),
          })}
          onInput={() => onCustomChange(true)}
        />
      );
    },
    createValidatedSubmit: vi.fn((form, handler) => form.handleSubmit(handler)),
  };
});

// Mock UI components
vi.mock("@wealthfolio/ui/components/ui/button", () => ({
  Button: ({
    children,
    type,
    onClick,
    disabled,
    variant,
  }: {
    children: React.ReactNode;
    type?: string;
    onClick?: () => void;
    disabled?: boolean;
    variant?: string;
  }) => (
    <button
      type={type as "submit" | "button"}
      onClick={onClick}
      disabled={disabled}
      data-variant={variant}
    >
      {children}
    </button>
  ),
}));

vi.mock("@wealthfolio/ui/components/ui/card", () => ({
  Card: ({ children }: { children: React.ReactNode }) => <div data-testid="card">{children}</div>,
  CardContent: ({ children }: { children: React.ReactNode }) => (
    <div data-testid="card-content">{children}</div>
  ),
}));

vi.mock("@wealthfolio/ui/components/ui/alert", () => ({
  Alert: ({ children }: { children: React.ReactNode }) => <div data-testid="alert">{children}</div>,
  AlertDescription: ({ children }: { children: React.ReactNode }) => (
    <div data-testid="alert-description">{children}</div>
  ),
}));

vi.mock("@wealthfolio/ui/components/ui/icons", () => ({
  Icons: {
    Spinner: () => <span data-testid="spinner">Loading...</span>,
    Check: () => <span data-testid="check-icon">Check</span>,
    Plus: () => <span data-testid="plus-icon">Plus</span>,
    AlertTriangle: () => <span data-testid="alert-triangle">Warning</span>,
  },
}));

const mockAccounts: AccountSelectOption[] = [
  { value: "acc-1", label: "Savings Account", currency: "USD" },
  { value: "acc-2", label: "Investment Account", currency: "EUR" },
];

const baseSellDefaults = {
  accountId: "acc-1",
  assetId: "CJR28A",
  assetType: "bond" as const,
  activityDate: new Date("2026-04-16T16:00:00"),
  quantity: 100_000,
  unitPrice: 1,
  fee: 0,
  currency: "USD",
};

const postedSale: Partial<ActivityDetails> = {
  id: "sale-1",
  activityType: ActivityType.SELL,
  status: ActivityStatus.POSTED,
  accountId: "acc-1",
  quantity: "100000",
};

function createHolding(symbol: string, quantity: number, assetId = symbol): Holding {
  return {
    id: `SEC-acc-1-${assetId}`,
    instrument: {
      id: assetId,
      symbol,
    },
    quantity,
  } as Holding;
}

describe("SellForm", () => {
  const mockOnSubmit = vi.fn();
  const mockOnCancel = vi.fn();

  beforeEach(() => {
    vi.clearAllMocks();
    holdingsHook.useHoldings.mockReturnValue({
      holdings: [],
      isLoading: false,
    });
  });

  describe("Trade Total", () => {
    it("does not apply the option contract multiplier to a stock", async () => {
      const user = userEvent.setup();
      render(<SellForm accounts={mockAccounts} onSubmit={mockOnSubmit} />);

      await user.type(screen.getByTestId("input-quantity"), "1");
      await user.type(screen.getByTestId("input-unitPrice"), "12");

      await waitFor(() =>
        expect(screen.getByTestId("input-amount")).toHaveAttribute("data-calculated-amount", "12"),
      );
    });

    it("applies the contract multiplier to an option", async () => {
      const user = userEvent.setup();
      render(
        <SellForm
          accounts={mockAccounts}
          onSubmit={mockOnSubmit}
          defaultValues={{ assetType: "option" }}
        />,
      );

      await user.type(screen.getByTestId("input-quantity"), "1");
      await user.type(screen.getByTestId("input-unitPrice"), "12");

      await waitFor(() =>
        expect(screen.getByTestId("input-amount")).toHaveAttribute(
          "data-calculated-amount",
          "1200",
        ),
      );
    });

    it("uses the existing asset multiplier as read-only when editing an option", async () => {
      render(
        <SellForm
          accounts={mockAccounts}
          onSubmit={mockOnSubmit}
          isEditing
          defaultValues={{
            assetType: "option",
            symbolInstrumentType: "OPTION",
            contractMultiplier: 10,
            quantity: 1,
            unitPrice: 12,
            amount: 120,
          }}
        />,
      );

      expect(screen.getByLabelText(/contract multiplier/i)).toHaveAttribute("readonly");
      await waitFor(() =>
        expect(screen.getByTestId("input-amount")).toHaveAttribute("data-calculated-amount", "120"),
      );
    });

    it("submits a user-typed custom total verbatim", async () => {
      const user = userEvent.setup();
      render(
        <SellForm
          accounts={mockAccounts}
          onSubmit={mockOnSubmit}
          defaultValues={{
            accountId: "acc-1",
            assetId: "AAPL",
            activityDate: new Date("2026-02-01T10:00:00.000Z"),
            currency: "USD",
            quantity: 2,
            unitPrice: 10,
            fee: 1,
          }}
        />,
      );

      await user.type(screen.getByTestId("input-amount"), "30");
      await user.click(screen.getByRole("button", { name: /add sell/i }));

      await waitFor(() => expect(mockOnSubmit).toHaveBeenCalledTimes(1));
      expect(mockOnSubmit).toHaveBeenCalledWith(expect.objectContaining({ amount: 30 }));
    });
  });

  describe("Render Tests", () => {
    it("renders all form fields", () => {
      render(<SellForm accounts={mockAccounts} onSubmit={mockOnSubmit} />);

      expect(screen.getByTestId("select-accountId")).toBeInTheDocument();
      expect(screen.getByTestId("symbol-search-assetId")).toBeInTheDocument();
      expect(screen.getByTestId("date-picker-activityDate")).toBeInTheDocument();
      expect(screen.getByTestId("input-quantity")).toBeInTheDocument();
      expect(screen.getByTestId("input-unitPrice")).toBeInTheDocument();
      expect(screen.getByTestId("input-fee")).toBeInTheDocument();
      // Amount is now calculated and displayed as text, not as an input field
      expect(screen.getByTestId("textarea-comment")).toBeInTheDocument();
    });

    it("gives fee, tax and total 8 decimals in a crypto account or for a crypto asset", () => {
      const accounts: AccountSelectOption[] = [
        { value: "acc-crypto", label: "Exchange", currency: "USD", accountType: "CRYPTOCURRENCY" },
        { value: "acc-1", label: "Brokerage", currency: "USD", accountType: "SECURITIES" },
      ];
      const moneyDecimals = () =>
        ["input-fee", "input-tax", "input-amount"].map((id) =>
          screen.getByTestId(id).getAttribute("data-max-decimal-places"),
        );

      const { unmount } = render(
        <SellForm
          accounts={accounts}
          onSubmit={mockOnSubmit}
          defaultValues={{ accountId: "acc-crypto" }}
        />,
      );
      expect(moneyDecimals()).toEqual(["8", "8", "8"]);
      unmount();

      render(
        <SellForm
          accounts={accounts}
          onSubmit={mockOnSubmit}
          defaultValues={{ accountId: "acc-1", symbolInstrumentType: "CRYPTO" }}
        />,
      );
      expect(moneyDecimals()).toEqual(["8", "8", "8"]);
    });

    it("leaves fee, tax and total to the currency otherwise", () => {
      render(<SellForm accounts={mockAccounts} onSubmit={mockOnSubmit} />);

      for (const id of ["input-fee", "input-tax", "input-amount"]) {
        expect(screen.getByTestId(id)).not.toHaveAttribute("data-max-decimal-places");
      }
    });

    it("lets the price take up to 8 decimals", () => {
      render(<SellForm accounts={mockAccounts} onSubmit={mockOnSubmit} />);

      expect(screen.getByTestId("input-unitPrice")).toHaveAttribute("data-max-decimal-places", "8");
    });

    it("renders submit button with correct text for new sell", () => {
      render(<SellForm accounts={mockAccounts} onSubmit={mockOnSubmit} />);

      expect(screen.getByRole("button", { name: /add sell/i })).toBeInTheDocument();
    });

    it("renders submit button with correct text when editing", () => {
      render(<SellForm accounts={mockAccounts} onSubmit={mockOnSubmit} isEditing={true} />);

      expect(screen.getByRole("button", { name: /update/i })).toBeInTheDocument();
    });

    it("renders cancel button when onCancel is provided", () => {
      render(<SellForm accounts={mockAccounts} onSubmit={mockOnSubmit} onCancel={mockOnCancel} />);

      expect(screen.getByRole("button", { name: /cancel/i })).toBeInTheDocument();
    });

    it("does not render cancel button when onCancel is not provided", () => {
      render(<SellForm accounts={mockAccounts} onSubmit={mockOnSubmit} />);

      expect(screen.queryByRole("button", { name: /cancel/i })).not.toBeInTheDocument();
    });

    it("shows loading spinner when isLoading is true", () => {
      render(<SellForm accounts={mockAccounts} onSubmit={mockOnSubmit} isLoading={true} />);

      expect(screen.getByTestId("spinner")).toBeInTheDocument();
    });

    it("disables submit button when isLoading is true", () => {
      render(<SellForm accounts={mockAccounts} onSubmit={mockOnSubmit} isLoading={true} />);

      const submitButton = screen.getByRole("button", { name: /add sell/i });
      expect(submitButton).toBeDisabled();
    });
  });

  describe("Cancel Button", () => {
    it("calls onCancel when cancel button is clicked", async () => {
      const user = userEvent.setup();
      render(<SellForm accounts={mockAccounts} onSubmit={mockOnSubmit} onCancel={mockOnCancel} />);

      const cancelButton = screen.getByRole("button", { name: /cancel/i });
      await user.click(cancelButton);

      expect(mockOnCancel).toHaveBeenCalledTimes(1);
    });

    it("disables cancel button when isLoading is true", () => {
      render(
        <SellForm
          accounts={mockAccounts}
          onSubmit={mockOnSubmit}
          onCancel={mockOnCancel}
          isLoading={true}
        />,
      );

      const cancelButton = screen.getByRole("button", { name: /cancel/i });
      expect(cancelButton).toBeDisabled();
    });
  });

  describe("Form Structure", () => {
    it("wraps content in a Card component", () => {
      render(<SellForm accounts={mockAccounts} onSubmit={mockOnSubmit} />);

      expect(screen.getAllByTestId("form-section").length).toBeGreaterThan(0);
    });

    it("renders form with proper structure", () => {
      const { container } = render(<SellForm accounts={mockAccounts} onSubmit={mockOnSubmit} />);

      const form = container.querySelector("form");
      expect(form).toBeInTheDocument();
    });
  });

  describe("Loading State", () => {
    it("shows check icon when editing and not loading", () => {
      render(<SellForm accounts={mockAccounts} onSubmit={mockOnSubmit} isEditing={true} />);

      expect(screen.getByTestId("check-icon")).toBeInTheDocument();
    });

    it("shows plus icon when creating new and not loading", () => {
      render(<SellForm accounts={mockAccounts} onSubmit={mockOnSubmit} isEditing={false} />);

      expect(screen.getByTestId("plus-icon")).toBeInTheDocument();
    });
  });

  describe("Holdings Warning", () => {
    it("distinguishes eighth-decimal quantities in the over-holdings warning", () => {
      holdingsHook.useHoldings.mockReturnValue({
        holdings: [createHolding("AAPL", 10.00000001)],
        isLoading: false,
      });
      render(
        <SellForm
          accounts={mockAccounts}
          defaultValues={{ accountId: "acc-1", assetId: "AAPL", quantity: 10.00000002 }}
          onSubmit={mockOnSubmit}
        />,
      );
      expect(screen.getByTestId("alert-description")).toHaveTextContent(
        "selling more shares (10.00000002) than your available holdings (10.00000001)",
      );
    });

    it("retains tiny quantities in the Sell Short warning", () => {
      holdingsHook.useHoldings.mockReturnValue({
        holdings: [createHolding("AAPL", 0.00000001)],
        isLoading: false,
      });
      render(
        <SellForm
          accounts={mockAccounts}
          defaultValues={{
            accountId: "acc-1",
            assetId: "AAPL",
            subtype: ACTIVITY_SUBTYPES.POSITION_OPEN,
          }}
          onSubmit={mockOnSubmit}
        />,
      );
      expect(screen.getByTestId("alert-description")).toHaveTextContent(
        "currently hold 0.00000001 shares",
      );
    });

    it("waits for a holdings refetch before filling Sell all", async () => {
      const user = userEvent.setup();
      holdingsHook.useHoldings.mockReturnValue({
        holdings: [createHolding("AAPL", 10)],
        isLoading: false,
        isFetching: true,
      });
      const defaults = { accountId: "acc-1", assetId: "AAPL" };
      const { rerender } = render(
        <SellForm accounts={mockAccounts} defaultValues={defaults} onSubmit={mockOnSubmit} />,
      );
      expect(screen.getByRole("button", { name: "Sell all" })).toBeDisabled();
      holdingsHook.useHoldings.mockReturnValue({
        holdings: [createHolding("AAPL", 6)],
        isLoading: false,
        isFetching: false,
      });
      rerender(
        <SellForm accounts={mockAccounts} defaultValues={defaults} onSubmit={mockOnSubmit} />,
      );
      await user.click(screen.getByRole("button", { name: "Sell all" }));
      expect(screen.getByTestId("input-quantity")).toHaveValue(6);
    });

    it.each([
      { activityType: ActivityType.UNKNOWN, status: ActivityStatus.POSTED },
      { activityType: ActivityType.SELL, status: ActivityStatus.DRAFT },
      { activityType: ActivityType.SELL, status: ActivityStatus.PENDING },
      { activityType: ActivityType.SELL, status: ActivityStatus.VOID },
    ])("does not restore units from an original $status $activityType row", async (original) => {
      const user = userEvent.setup();
      holdingsHook.useHoldings.mockReturnValue({
        holdings: [createHolding("AAPL", 10)],
        isLoading: false,
      });
      render(
        <SellForm
          accounts={mockAccounts}
          defaultValues={{
            accountId: "acc-1",
            assetId: "AAPL",
            quantity: 2,
            unitPrice: 10,
            currency: "USD",
          }}
          isEditing
          originalActivity={{ ...postedSale, ...original, quantity: "2" }}
          onSubmit={mockOnSubmit}
        />,
      );
      await user.click(screen.getByRole("button", { name: "Sell all" }));
      expect(screen.getByTestId("input-quantity")).toHaveValue(10);
    });

    it("adds back an edited fractional sale at the supported precision", async () => {
      const user = userEvent.setup();
      holdingsHook.useHoldings.mockReturnValue({
        holdings: [createHolding("AAPL", 0.1)],
        isLoading: false,
      });
      render(
        <SellForm
          accounts={mockAccounts}
          defaultValues={{
            accountId: "acc-1",
            assetId: "AAPL",
            quantity: 0.2,
            unitPrice: 10,
            currency: "USD",
          }}
          isEditing
          originalActivity={{ ...postedSale, quantity: "0.2" }}
          onSubmit={mockOnSubmit}
        />,
      );
      await user.click(screen.getByRole("button", { name: "Sell all" }));
      expect(screen.getByTestId("input-quantity")).toHaveValue(0.3);
      expect(screen.getByText("Available: 0.3")).toBeInTheDocument();
    });

    it("fills and submits all eight fractional digits without submitting on Sell all", async () => {
      const user = userEvent.setup();
      holdingsHook.useHoldings.mockReturnValue({
        holdings: [createHolding("AAPL", 1.12345678)],
        isLoading: false,
      });
      render(
        <SellForm
          accounts={mockAccounts}
          defaultValues={{ accountId: "acc-1", assetId: "AAPL", unitPrice: 10, currency: "USD" }}
          onSubmit={mockOnSubmit}
        />,
      );

      await user.click(screen.getByRole("button", { name: "Sell all" }));
      expect(screen.getByTestId("input-quantity")).toHaveValue(1.12345678);
      expect(mockOnSubmit).not.toHaveBeenCalled();
      await user.click(screen.getByRole("button", { name: /add sell/i }));
      await waitFor(() =>
        expect(mockOnSubmit).toHaveBeenCalledWith(
          expect.objectContaining({ accountId: "acc-1", quantity: 1.12345678 }),
        ),
      );
    });

    it("clears a Sell all quantity when the account changes, but preserves a manually changed quantity", async () => {
      const user = userEvent.setup();
      holdingsHook.useHoldings.mockReturnValue({
        holdings: [createHolding("AAPL", 1.12345678)],
        isLoading: false,
      });
      render(
        <SellForm
          accounts={mockAccounts}
          defaultValues={{ accountId: "acc-1", assetId: "AAPL" }}
          onSubmit={mockOnSubmit}
        />,
      );
      await user.click(screen.getByRole("button", { name: "Sell all" }));
      await user.selectOptions(screen.getByTestId("select-accountId"), "acc-2");
      expect(screen.getByTestId("input-quantity")).toHaveValue(null);
      await user.click(screen.getByRole("button", { name: "Sell all" }));
      await user.clear(screen.getByTestId("input-quantity"));
      await user.type(screen.getByTestId("input-quantity"), "0.5");
      await user.selectOptions(screen.getByTestId("select-accountId"), "acc-1");
      expect(screen.getByTestId("input-quantity")).toHaveValue(0.5);
    });

    it.each([
      { quantity: 0, isLoading: false, isError: false },
      { quantity: -1, isLoading: false, isError: false },
      { quantity: 1, isLoading: true, isError: false },
      { quantity: 1, isLoading: false, isError: true },
      { quantity: 0.000000001, isLoading: false, isError: false },
    ])(
      "disables Sell all for unavailable holdings: %j",
      async ({ quantity, isLoading, isError }) => {
        holdingsHook.useHoldings.mockReturnValue({
          holdings: [createHolding("AAPL", quantity)],
          isLoading,
          isError,
        });
        render(
          <SellForm
            accounts={mockAccounts}
            defaultValues={{ accountId: "acc-1", assetId: "AAPL" }}
            onSubmit={mockOnSubmit}
          />,
        );
        expect(screen.getByRole("button", { name: "Sell all" })).toBeDisabled();
      },
    );

    it("does not warn when editing a sell that fully closed the holding", () => {
      render(
        <SellForm
          accounts={mockAccounts}
          defaultValues={baseSellDefaults}
          originalActivity={postedSale}
          onSubmit={mockOnSubmit}
          isEditing={true}
        />,
      );

      expect(screen.queryByTestId("alert")).not.toBeInTheDocument();
      expect(screen.getByText("Available: 100,000")).toBeInTheDocument();
    });

    it("adds back the original sell quantity when editing the same holding", async () => {
      const user = userEvent.setup();
      holdingsHook.useHoldings.mockReturnValue({
        holdings: [createHolding("CJR28A", 60)],
        isLoading: false,
      });

      render(
        <SellForm
          accounts={mockAccounts}
          defaultValues={{ ...baseSellDefaults, quantity: 40 }}
          originalActivity={{ ...postedSale, quantity: "40" }}
          onSubmit={mockOnSubmit}
          isEditing={true}
        />,
      );

      expect(screen.getByText("Available: 100")).toBeInTheDocument();

      const quantityInput = screen.getByTestId("input-quantity");
      await user.clear(quantityInput);
      await user.type(quantityInput, "80");

      await waitFor(() => {
        expect(screen.queryByTestId("alert")).not.toBeInTheDocument();
      });
    });

    it("warns when an edited sell exceeds the adjusted available quantity", async () => {
      const user = userEvent.setup();
      holdingsHook.useHoldings.mockReturnValue({
        holdings: [createHolding("CJR28A", 60)],
        isLoading: false,
      });

      render(
        <SellForm
          accounts={mockAccounts}
          defaultValues={{ ...baseSellDefaults, quantity: 40 }}
          originalActivity={{ ...postedSale, quantity: "40" }}
          onSubmit={mockOnSubmit}
          isEditing={true}
        />,
      );

      const quantityInput = screen.getByTestId("input-quantity");
      await user.clear(quantityInput);
      await user.type(quantityInput, "101");

      await waitFor(() => {
        expect(screen.getByTestId("alert-description")).toHaveTextContent(
          "than your available holdings (100)",
        );
      });
    });

    it("warns for Sell Short while the selected stock is long", () => {
      holdingsHook.useHoldings.mockReturnValue({
        holdings: [createHolding("AAPL", 5)],
        isLoading: false,
      });

      render(
        <SellForm
          accounts={mockAccounts}
          defaultValues={{
            accountId: "acc-1",
            assetId: "AAPL",
            assetType: "stock",
            subtype: ACTIVITY_SUBTYPES.POSITION_OPEN,
          }}
          onSubmit={mockOnSubmit}
        />,
      );

      expect(screen.getByText(/split this into a normal Sell first/i)).toBeInTheDocument();
      expect(screen.getByRole("button", { name: /sell short/i })).toBeEnabled();
    });

    it("warns for a normal Sell while the selected stock is already short", () => {
      holdingsHook.useHoldings.mockReturnValue({
        holdings: [createHolding("AAPL", -5)],
        isLoading: false,
      });

      render(
        <SellForm
          accounts={mockAccounts}
          defaultValues={{
            accountId: "acc-1",
            assetId: "AAPL",
            assetType: "stock",
          }}
          onSubmit={mockOnSubmit}
        />,
      );

      expect(screen.getByText(/already have a short position/i)).toBeInTheDocument();
      expect(screen.getByRole("button", { name: /add sell/i })).toBeEnabled();
    });

    it("does not add back the original sell quantity after changing the asset", async () => {
      const user = userEvent.setup();
      holdingsHook.useHoldings.mockReturnValue({
        holdings: [createHolding("CJR28A", 60)],
        isLoading: false,
      });

      render(
        <SellForm
          accounts={mockAccounts}
          defaultValues={{ ...baseSellDefaults, quantity: 40 }}
          originalActivity={{ ...postedSale, quantity: "40" }}
          onSubmit={mockOnSubmit}
          isEditing={true}
        />,
      );

      const symbolInput = screen.getByTestId("symbol-search-assetId");
      await user.clear(symbolInput);
      await user.type(symbolInput, "MSFT");

      await waitFor(() => {
        expect(screen.getByTestId("alert-description")).toHaveTextContent(
          "than your available holdings (0)",
        );
      });
    });

    it("resets the Sell Short intent when the selected symbol changes", async () => {
      const user = userEvent.setup();

      render(
        <SellForm
          accounts={mockAccounts}
          defaultValues={{
            accountId: "acc-1",
            assetId: "AAPL",
            assetType: "stock",
            subtype: ACTIVITY_SUBTYPES.POSITION_OPEN,
            quantity: 1,
            unitPrice: 10,
            currency: "USD",
          }}
          onSubmit={mockOnSubmit}
        />,
      );

      // Starts as Sell Short.
      expect(screen.getByRole("button", { name: /sell short/i })).toBeInTheDocument();

      const symbolInput = screen.getByTestId("symbol-search-assetId");
      await user.clear(symbolInput);
      await user.type(symbolInput, "MSFT");

      // Intent reset back to normal Sell.
      await waitFor(() => {
        expect(screen.getByRole("button", { name: /add sell/i })).toBeInTheDocument();
      });
    });

    it("matches current holdings by instrument id as well as display symbol", () => {
      holdingsHook.useHoldings.mockReturnValue({
        holdings: [createHolding("CJR28A", 10, "SEC:CJR28A:XTSE")],
        isLoading: false,
      });

      render(
        <SellForm
          accounts={mockAccounts}
          defaultValues={{
            ...baseSellDefaults,
            assetId: "SEC:CJR28A:XTSE",
            assetType: "stock",
            quantity: 5,
          }}
          onSubmit={mockOnSubmit}
        />,
      );

      expect(screen.queryByTestId("alert")).not.toBeInTheDocument();
      expect(screen.getByText("Available: 10")).toBeInTheDocument();
    });
  });

  describe("Option Position Intent", () => {
    const optionDefaults = {
      accountId: "acc-1",
      assetType: "option" as const,
      underlyingSymbol: "AAPL",
      strikePrice: 200,
      expirationDate: "2026-12-19",
      optionType: "CALL" as const,
      quantity: 1,
      unitPrice: 5,
      currency: "USD",
    };

    it("blocks submit for an option with no Open/Close intent chosen", async () => {
      const user = userEvent.setup();

      render(
        <SellForm accounts={mockAccounts} defaultValues={optionDefaults} onSubmit={mockOnSubmit} />,
      );

      // No intent pre-selected.
      expect(screen.getByTestId("position-intent-selector")).toHaveAttribute("data-value", "");

      await user.click(screen.getByRole("button", { name: /add sell/i }));

      await waitFor(() => {
        expect(mockOnSubmit).not.toHaveBeenCalled();
      });
    });

    it("submits an option once an intent is chosen", async () => {
      const user = userEvent.setup();

      render(
        <SellForm accounts={mockAccounts} defaultValues={optionDefaults} onSubmit={mockOnSubmit} />,
      );

      await user.click(screen.getByRole("button", { name: "Open" }));
      await user.click(screen.getByRole("button", { name: /sell to open/i }));

      await waitFor(() => {
        expect(mockOnSubmit).toHaveBeenCalledTimes(1);
      });
      expect(mockOnSubmit.mock.calls[0][0].subtype).toBe(ACTIVITY_SUBTYPES.POSITION_OPEN);
    });
  });
});
