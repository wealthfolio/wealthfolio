import { resolveSymbolQuote } from "@/adapters";
import { ACTIVITY_SUBTYPES } from "@/lib/constants";
import type { ResolvedQuote, SymbolSearchResult } from "@/lib/types";
import { act, render, screen, waitFor } from "@/test/render";
import { zodResolver } from "@hookform/resolvers/zod";
import userEvent from "@testing-library/user-event";
import { useRef, useState } from "react";
import { FormProvider, useForm, useWatch, type Resolver } from "react-hook-form";
import { describe, expect, it, vi } from "vitest";
import { BuyForm, buyFormSchema, type BuyFormValues } from "../buy-form";
import { SellForm } from "../sell-form";
import { OptionContractFields, type OptionPremiumState } from "./option-contract-fields";

const searchResult: SymbolSearchResult = {
  symbol: "MSFT",
  exchange: "",
  shortName: "",
  quoteType: "EQUITY",
  index: "",
  score: 0,
  typeDisplay: "",
  longName: "",
};

vi.mock("@/adapters", () => ({
  resolveSymbolQuote: vi.fn(() => Promise.resolve(undefined)),
}));

vi.mock("@/hooks/use-settings", () => ({ useSettings: () => ({}) }));
vi.mock("@/hooks/use-holdings", () => ({ useHoldings: () => ({ holdings: [] }) }));

vi.mock("@/components/ticker-search", () => ({
  default: ({
    value,
    onSelectResult,
  }: {
    value?: string;
    onSelectResult: (symbol: string, searchResult?: SymbolSearchResult) => void;
  }) => (
    <>
      <input aria-label="Option underlying" value={value ?? ""} readOnly />
      <button type="button" onClick={() => onSelectResult("MSFT280121P00200000")}>
        Select option contract
      </button>
      {["XNAS", "XNYS"].map((exchangeMic) => (
        <button
          key={exchangeMic}
          type="button"
          onClick={() =>
            onSelectResult("AAPL271231C00150000", {
              ...searchResult,
              symbol: "AAPL",
              exchangeMic,
              currency: "CAD",
              currencySource: "exchange_inferred",
            })
          }
        >
          Select CAD listing on {exchangeMic}
        </button>
      ))}
      <button type="button" onClick={() => onSelectResult("MSFT", searchResult)}>
        Select underlying without currency
      </button>
      <button
        type="button"
        onClick={() => onSelectResult("MSFT", { ...searchResult, currency: "USD" })}
      >
        Select underlying with currency
      </button>
    </>
  ),
}));

function OptionContractTestForm({
  defaultExpirationDate,
  defaultUnitPrice = 5,
  defaultCurrency = "USD",
  defaultQuoteCcy,
  defaultStrikePrice = 150,
  onSubmit = () => undefined,
}: {
  defaultExpirationDate?: string;
  defaultUnitPrice?: number | null;
  defaultCurrency?: string;
  defaultQuoteCcy?: string;
  defaultStrikePrice?: number;
  onSubmit?: (values: BuyFormValues) => void;
}) {
  const premiumMarker = useRef<OptionPremiumState>(undefined);
  const [showOptionFields, setShowOptionFields] = useState(true);
  const form = useForm<BuyFormValues>({
    resolver: zodResolver(buyFormSchema) as Resolver<BuyFormValues>,
    defaultValues: {
      assetType: "option",
      accountId: "account-1",
      assetId: "",
      activityDate: new Date("2026-09-15T00:00:00Z"),
      quantity: 1,
      unitPrice: defaultUnitPrice ?? undefined,
      fee: 0,
      tax: 0,
      currency: defaultCurrency,
      symbolQuoteCcy: defaultQuoteCcy,
      underlyingSymbol: "AAPL",
      strikePrice: defaultStrikePrice,
      expirationDate: defaultExpirationDate,
      optionType: "CALL",
      contractMultiplier: 100,
      subtype: ACTIVITY_SUBTYPES.POSITION_OPEN,
    },
  });
  const expirationDate = useWatch({
    control: form.control,
    name: "expirationDate",
  });

  const unitPrice = useWatch({ control: form.control, name: "unitPrice" });
  const quoteCcy = useWatch({ control: form.control, name: "symbolQuoteCcy" });
  const currency = useWatch({ control: form.control, name: "currency" });

  return (
    <FormProvider {...form}>
      <form onSubmit={form.handleSubmit(onSubmit)}>
        {showOptionFields && (
          <OptionContractFields
            underlyingName="underlyingSymbol"
            strikePriceName="strikePrice"
            expirationDateName="expirationDate"
            optionTypeName="optionType"
            currencyName="currency"
            exchangeMicName="exchangeMic"
            quoteCcyName="symbolQuoteCcy"
            unitPriceName="unitPrice"
            premiumMarker={premiumMarker}
          />
        )}
        <output data-testid="unit-price">{unitPrice}</output>
        <output data-testid="expiration-value">{expirationDate ?? ""}</output>
        <output data-testid="quote-currency">{quoteCcy ?? ""}</output>
        <output data-testid="activity-currency">{currency}</output>
        <button type="button" onClick={() => setShowOptionFields(false)}>
          Hide option fields
        </button>
        <button
          type="button"
          onClick={() =>
            form.reset({
              ...form.getValues(),
              expirationDate: "2030-06-15",
            })
          }
        >
          Reset expiration
        </button>
        <button
          type="button"
          onClick={() =>
            form.reset({
              ...form.getValues(),
              expirationDate: "",
            })
          }
        >
          Clear expiration
        </button>
        <button type="submit">Save</button>
      </form>
    </FormProvider>
  );
}

function pendingQuote() {
  let resolve!: (quote: ResolvedQuote | null) => void;
  const promise = new Promise<ResolvedQuote | null>((done) => void (resolve = done));
  return { promise, resolve };
}

function renderTrade(Form: typeof BuyForm | typeof SellForm = BuyForm, onSubmit = vi.fn()) {
  return render(
    <Form
      accounts={[{ value: "account-1", label: "Account", currency: "USD" }]}
      defaultValues={{
        assetType: "option",
        underlyingSymbol: "AAPL",
        strikePrice: 150,
        expirationDate: "2027-12-31",
      }}
      onSubmit={onSubmit}
    />,
  );
}

describe("OptionContractFields", () => {
  it("replaces an auto-filled premium when the contract changes", async () => {
    const user = userEvent.setup();
    const put = pendingQuote();
    vi.mocked(resolveSymbolQuote)
      .mockReset()
      .mockResolvedValueOnce({ price: 21 })
      .mockReturnValueOnce(put.promise);
    render(<OptionContractTestForm defaultExpirationDate="2027-12-31" defaultUnitPrice={null} />);

    await waitFor(() => expect(screen.getByTestId("unit-price")).toHaveTextContent("21"));
    await user.click(screen.getByRole("button", { name: "Put" }));
    expect(screen.getByTestId("unit-price")).toBeEmptyDOMElement();
    await act(async () => put.resolve({ price: 30 }));
    expect(screen.getByTestId("unit-price")).toHaveTextContent("30");
  });

  it.each([
    { name: "BUY", Form: BuyForm },
    { name: "SELL", Form: SellForm },
  ])("keeps a typed premium when the contract changes on $name", async ({ Form }) => {
    const user = userEvent.setup({ skipHover: true });
    vi.mocked(resolveSymbolQuote)
      .mockReset()
      .mockResolvedValueOnce({ price: 21 })
      .mockResolvedValue({ price: 30 });
    renderTrade(Form);

    const premium = () => screen.getByLabelText("Premium/Share");
    await waitFor(() => expect(premium()).toHaveValue("21"));
    await user.click(screen.getByText("Stock", { exact: true }));
    const stockPrice = screen.getByLabelText("Price");
    await user.clear(stockPrice);
    await user.type(stockPrice, "9");
    await user.click(screen.getByText("Option", { exact: true }));
    await user.click(screen.getByText("Put", { exact: true }));
    await waitFor(() => expect(resolveSymbolQuote).toHaveBeenCalledTimes(3));
    expect(premium()).toHaveValue("9");

    await user.clear(premium());
    await user.click(screen.getByText("Call", { exact: true }));
    await waitFor(() => expect(resolveSymbolQuote).toHaveBeenCalledTimes(4));
    expect(premium()).toHaveValue("");
  });

  it("protects typing 0.5 during a pending lookup", async () => {
    const user = userEvent.setup();
    const quote = pendingQuote();
    vi.mocked(resolveSymbolQuote)
      .mockReset()
      .mockReturnValueOnce(quote.promise)
      .mockResolvedValueOnce({ price: 30 });
    renderTrade();
    await waitFor(() => expect(resolveSymbolQuote).toHaveBeenCalledOnce());

    const premium = screen.getByRole("textbox", { name: "Premium/Share" });
    await user.type(premium, "0");
    await act(async () => quote.resolve({ price: 42 }));
    expect(premium).toHaveValue("0");
    await user.keyboard(".5");
    expect(premium).toHaveValue("0.5");
    await user.click(screen.getByRole("button", { name: "Put" }));
    await waitFor(() => expect(resolveSymbolQuote).toHaveBeenCalledTimes(2));
    expect(premium).toHaveValue("0.5");
  });

  it("re-runs an exchange-only lookup and keeps the premium when it returns nothing", async () => {
    const user = userEvent.setup();
    const latest = pendingQuote();
    vi.mocked(resolveSymbolQuote)
      .mockReset()
      .mockResolvedValueOnce({ price: 21 })
      .mockReturnValueOnce(latest.promise);
    render(<OptionContractTestForm defaultUnitPrice={null} />);
    await user.click(screen.getByRole("button", { name: "Select CAD listing on XNAS" }));
    await waitFor(() => expect(screen.getByTestId("unit-price")).toHaveTextContent("21"));

    await user.click(screen.getByRole("button", { name: "Select CAD listing on XNYS" }));
    await waitFor(() =>
      expect(resolveSymbolQuote).toHaveBeenLastCalledWith("AAPL271231C00150000", "XNYS", "OPTION"),
    );
    expect(screen.getByTestId("unit-price")).toHaveTextContent("21");
    await act(async () => latest.resolve(null));
    expect(screen.getByTestId("unit-price")).toHaveTextContent("21");
  });

  it("ignores old responses, including after unmount", async () => {
    const user = userEvent.setup();
    const first = pendingQuote();
    const second = pendingQuote();
    vi.mocked(resolveSymbolQuote)
      .mockReset()
      .mockReturnValueOnce(first.promise)
      .mockReturnValueOnce(second.promise);
    render(<OptionContractTestForm defaultUnitPrice={null} />);
    await user.click(screen.getByRole("button", { name: "Select CAD listing on XNAS" }));
    await waitFor(() => expect(resolveSymbolQuote).toHaveBeenCalledOnce());
    await user.click(screen.getByRole("button", { name: "Select CAD listing on XNYS" }));
    await waitFor(() =>
      expect(resolveSymbolQuote).toHaveBeenLastCalledWith("AAPL271231C00150000", "XNYS", "OPTION"),
    );
    await act(async () => first.resolve({ currency: "EUR", price: 99 }));
    expect(screen.getByTestId("quote-currency")).toHaveTextContent("CAD");
    expect(screen.getByTestId("unit-price")).toBeEmptyDOMElement();
    await user.click(screen.getByRole("button", { name: "Hide option fields" }));
    await act(async () => second.resolve({ currency: "GBP", price: 99 }));
    expect(screen.getByTestId("quote-currency")).toHaveTextContent("CAD");
    expect(screen.getByTestId("unit-price")).toBeEmptyDOMElement();
  });

  it("lets the provider's USD win when the same CAD listing is picked twice pending", async () => {
    const user = userEvent.setup();
    const quote = pendingQuote();
    vi.mocked(resolveSymbolQuote).mockReset().mockReturnValueOnce(quote.promise);
    render(<OptionContractTestForm defaultUnitPrice={null} />);

    const listing = screen.getByRole("button", { name: "Select CAD listing on XNAS" });
    await user.click(listing);
    await user.click(listing);
    await act(async () => quote.resolve({ currency: "USD", price: 42 }));

    expect(screen.getByTestId("quote-currency")).toHaveTextContent("USD");
    expect(screen.getByTestId("activity-currency")).toHaveTextContent("USD");
    expect(screen.getByTestId("unit-price")).toHaveTextContent("42");
  });

  it("looks the currency up again when the same CAD listing is picked again", async () => {
    const user = userEvent.setup();
    const onSubmit = vi.fn();
    const repeat = pendingQuote();
    vi.mocked(resolveSymbolQuote)
      .mockReset()
      .mockResolvedValueOnce({ currency: "USD" })
      .mockReturnValueOnce(repeat.promise);
    render(<OptionContractTestForm onSubmit={onSubmit} />);

    const listing = screen.getByRole("button", { name: "Select CAD listing on XNAS" });
    await user.click(listing);
    await waitFor(() => {
      expect(resolveSymbolQuote).toHaveBeenCalledExactlyOnceWith(
        "AAPL271231C00150000",
        "XNAS",
        "OPTION",
      );
      expect(screen.getByTestId("quote-currency")).toHaveTextContent("USD");
      expect(screen.getByTestId("activity-currency")).toHaveTextContent("USD");
    });

    await user.click(listing);
    await waitFor(() => expect(resolveSymbolQuote).toHaveBeenCalledTimes(2));
    expect(resolveSymbolQuote).toHaveBeenLastCalledWith("AAPL271231C00150000", "XNAS", "OPTION");
    expect(screen.getByTestId("quote-currency")).toHaveTextContent("CAD");
    expect(screen.getByTestId("activity-currency")).toHaveTextContent("CAD");
    await act(async () => repeat.resolve({ currency: "USD" }));
    expect(screen.getByTestId("quote-currency")).toHaveTextContent("USD");
    expect(screen.getByTestId("activity-currency")).toHaveTextContent("USD");

    await user.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(onSubmit).toHaveBeenCalledOnce());
    expect(onSubmit.mock.calls[0][0]).toMatchObject({ currency: "USD", symbolQuoteCcy: "USD" });
  });

  it.each([
    { name: "BUY", Form: BuyForm },
    { name: "SELL", Form: SellForm },
  ])("keeps a manual CAD choice when a late quote confirms USD on $name", async ({ Form }) => {
    localStorage.clear();
    const user = userEvent.setup();
    const onSubmit = vi.fn();
    const first = pendingQuote();
    const repeat = pendingQuote();
    vi.mocked(resolveSymbolQuote)
      .mockReset()
      .mockResolvedValueOnce(null)
      .mockReturnValueOnce(first.promise)
      .mockReturnValueOnce(repeat.promise);
    renderTrade(Form, onSubmit);
    await waitFor(() => expect(resolveSymbolQuote).toHaveBeenCalledOnce());

    const listing = screen.getByRole("button", { name: "Select CAD listing on XNAS" });
    await user.click(listing);
    await waitFor(() => expect(resolveSymbolQuote).toHaveBeenCalledTimes(2));
    expect(screen.getByText("Dec 31 CA$150.00 CALL")).toBeInTheDocument();
    await act(async () => {
      first.resolve({ currency: "USD", price: 5 });
      await first.promise;
    });
    expect(screen.getByText("Dec 31 $150.00 CALL")).toBeInTheDocument();

    await user.click(listing);
    await waitFor(() => expect(resolveSymbolQuote).toHaveBeenCalledTimes(3));
    await user.click(screen.getByTestId("advanced-options-button"));
    expect(screen.getByTestId("advanced-currency-input")).toHaveTextContent("CAD");
    await user.click(screen.getByRole("button", { name: "CAD" }));
    await act(async () => {
      repeat.resolve({ currency: "USD" });
      await repeat.promise;
    });
    expect(screen.getByText("Dec 31 $150.00 CALL")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Open" }));
    await user.type(screen.getByLabelText("Contracts"), "1");
    await user.click(screen.getByRole("button", { name: /to open/i }));
    await waitFor(() => expect(onSubmit).toHaveBeenCalledOnce());
    expect(onSubmit.mock.calls[0][0]).toMatchObject({ currency: "CAD", symbolQuoteCcy: "USD" });
  });

  it("commits the expiration date when the year is entered first", async () => {
    const user = userEvent.setup();
    const onSubmit = vi.fn();
    render(<OptionContractTestForm onSubmit={onSubmit} />);

    await user.click(screen.getByRole("spinbutton", { name: /year/i }));
    await user.keyboard("2027");
    await user.click(screen.getByRole("spinbutton", { name: /month/i }));
    await user.keyboard("12");
    await user.click(screen.getByRole("spinbutton", { name: /day/i }));
    await user.keyboard("31");
    await user.tab();

    await waitFor(() => {
      expect(screen.getByTestId("expiration-value")).toHaveTextContent("2027-12-31");
    });

    await user.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(onSubmit).toHaveBeenCalledOnce());
  });

  it("preserves month and day when they are entered before the year", async () => {
    const user = userEvent.setup();
    const onSubmit = vi.fn();
    render(<OptionContractTestForm onSubmit={onSubmit} />);

    const month = screen.getByRole("spinbutton", { name: /month/i });
    const day = screen.getByRole("spinbutton", { name: /day/i });
    const year = screen.getByRole("spinbutton", { name: /year/i });

    await user.click(month);
    await user.keyboard("12");
    expect(month).toHaveAttribute("aria-valuenow", "12");

    await user.click(day);
    await user.keyboard("31");
    expect(month).toHaveAttribute("aria-valuenow", "12");
    expect(day).toHaveAttribute("aria-valuenow", "31");

    await user.click(year);
    expect(month).toHaveAttribute("aria-valuenow", "12");
    expect(day).toHaveAttribute("aria-valuenow", "31");
    await user.keyboard("2");
    expect(month).toHaveAttribute("aria-valuenow", "12");
    expect(day).toHaveAttribute("aria-valuenow", "31");
    expect(screen.getByTestId("expiration-value")).toHaveTextContent("0002-12-31");

    await user.keyboard("027");
    expect(year).toHaveAttribute("aria-valuenow", "2027");
    await user.tab();

    await waitFor(() => {
      expect(screen.getByTestId("expiration-value")).toHaveTextContent("2027-12-31");
    });
    await user.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(onSubmit).toHaveBeenCalledOnce());
    expect(onSubmit.mock.calls[0][0].expirationDate).toBe("2027-12-31");
  });

  it("keeps an intermediate expiration year editable", async () => {
    const user = userEvent.setup();
    render(<OptionContractTestForm />);

    await user.click(screen.getByRole("spinbutton", { name: /month/i }));
    await user.keyboard("12");
    await user.click(screen.getByRole("spinbutton", { name: /day/i }));
    await user.keyboard("31");
    await user.click(screen.getByRole("spinbutton", { name: /year/i }));
    await user.keyboard("999");
    await user.tab();

    expect(screen.getByRole("spinbutton", { name: /year/i })).toHaveAttribute(
      "aria-valuenow",
      "999",
    );
    expect(screen.getByTestId("expiration-value")).toHaveTextContent("0999-12-31");
  });

  it("replaces an intermediate year when the form loads a different date", async () => {
    const user = userEvent.setup();
    render(<OptionContractTestForm defaultExpirationDate="2027-12-31" />);

    const year = screen.getByRole("spinbutton", { name: /year/i });
    await user.click(year);
    await user.keyboard("999");
    await waitFor(() => {
      expect(screen.getByRole("spinbutton", { name: /year/i })).toHaveAttribute(
        "aria-valuenow",
        "999",
      );
      expect(screen.getByTestId("expiration-value")).toHaveTextContent("0999-12-31");
    });

    await user.click(screen.getByRole("button", { name: "Reset expiration" }));

    await waitFor(() => {
      expect(screen.getByTestId("expiration-value")).toHaveTextContent("2030-06-15");
      expect(screen.getByRole("spinbutton", { name: /year/i })).toHaveAttribute(
        "aria-valuenow",
        "2030",
      );
      expect(screen.getByRole("spinbutton", { name: /month/i })).toHaveAttribute(
        "aria-valuenow",
        "6",
      );
      expect(screen.getByRole("spinbutton", { name: /day/i })).toHaveAttribute(
        "aria-valuenow",
        "15",
      );
    });

    await user.click(screen.getByRole("button", { name: "Clear expiration" }));

    await waitFor(() => {
      expect(screen.getByTestId("expiration-value")).toBeEmptyDOMElement();
      expect(screen.getByRole("spinbutton", { name: /year/i })).not.toHaveAttribute(
        "aria-valuenow",
      );
    });
  });

  it("does not submit a stale existing expiration while the edited year is incomplete", async () => {
    const user = userEvent.setup();
    const onSubmit = vi.fn();
    render(<OptionContractTestForm defaultExpirationDate="2027-12-31" onSubmit={onSubmit} />);

    await user.click(screen.getByRole("spinbutton", { name: /year/i }));
    await user.keyboard("999");
    expect(screen.getByTestId("expiration-value")).toHaveTextContent("0999-12-31");

    await user.click(screen.getByRole("button", { name: "Save" }));

    expect(await screen.findByText("Enter a valid expiration date.")).toBeInTheDocument();
    expect(onSubmit).not.toHaveBeenCalled();
  });

  it("clears an existing expiration date when the form resets", async () => {
    const user = userEvent.setup();
    render(<OptionContractTestForm defaultExpirationDate="2027-12-31" />);

    expect(screen.getByTestId("expiration-value")).toHaveTextContent("2027-12-31");
    await user.click(screen.getByRole("button", { name: "Clear expiration" }));

    await waitFor(() => {
      expect(screen.getByTestId("expiration-value")).toBeEmptyDOMElement();
      expect(screen.getByRole("spinbutton", { name: /year/i })).not.toHaveAttribute(
        "aria-valuenow",
      );
      expect(screen.getByRole("spinbutton", { name: /month/i })).not.toHaveAttribute(
        "aria-valuenow",
      );
      expect(screen.getByRole("spinbutton", { name: /day/i })).not.toHaveAttribute("aria-valuenow");
    });
  });

  it("clears an intermediate year when resetting to empty", async () => {
    const user = userEvent.setup();
    render(<OptionContractTestForm defaultExpirationDate="2027-12-31" />);
    await user.click(screen.getByRole("spinbutton", { name: /year/i }));
    await user.keyboard("999");
    await user.click(screen.getByRole("button", { name: "Clear expiration" }));
    expect(screen.getByTestId("expiration-value")).toBeEmptyDOMElement();
    for (const name of [/year/i, /month/i, /day/i]) {
      expect(screen.getByRole("spinbutton", { name })).not.toHaveAttribute("aria-valuenow");
    }
  });

  it("does not resolve or summarize an intermediate expiration", async () => {
    const user = userEvent.setup();
    vi.mocked(resolveSymbolQuote).mockClear();
    render(<OptionContractTestForm />);
    await user.click(screen.getByRole("spinbutton", { name: /month/i }));
    await user.keyboard("12");
    await user.click(screen.getByRole("spinbutton", { name: /day/i }));
    await user.keyboard("31");
    await user.click(screen.getByRole("spinbutton", { name: /year/i }));
    await user.keyboard("999");
    expect(resolveSymbolQuote).not.toHaveBeenCalled();
    expect(screen.queryByText("Contract", { exact: true })).not.toBeInTheDocument();
  });

  it("clears the form value when all date segments are erased", async () => {
    const user = userEvent.setup();
    const onSubmit = vi.fn();
    render(<OptionContractTestForm defaultExpirationDate="2027-12-31" onSubmit={onSubmit} />);
    for (const name of [/month/i, /day/i, /year/i]) {
      await user.click(screen.getByRole("spinbutton", { name }));
      await user.keyboard("{Backspace}{Backspace}{Backspace}{Backspace}");
    }
    expect(screen.getByTestId("expiration-value")).toBeEmptyDOMElement();
    await user.click(screen.getByRole("button", { name: "Save" }));
    expect(await screen.findByText("Expiration date is required.")).toBeInTheDocument();
    expect(onSubmit).not.toHaveBeenCalled();
  });

  it("ignores a pending quote after expiration becomes invalid", async () => {
    const user = userEvent.setup();
    let resolveQuote!: (quote: { price: number }) => void;
    vi.mocked(resolveSymbolQuote).mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          resolveQuote = resolve;
        }),
    );
    render(<OptionContractTestForm defaultExpirationDate="2027-12-31" defaultUnitPrice={0} />);
    await user.click(screen.getByRole("spinbutton", { name: /year/i }));
    await user.keyboard("999");
    await act(async () => {
      resolveQuote({ price: 123 });
    });
    expect(screen.getByTestId("unit-price")).toHaveTextContent("0");
  });
  it("resolves the completed date only after focus leaves the picker", async () => {
    const user = userEvent.setup();
    vi.mocked(resolveSymbolQuote).mockClear();
    render(<OptionContractTestForm />);
    await user.click(screen.getByRole("spinbutton", { name: /month/i }));
    await user.keyboard("12");
    await user.click(screen.getByRole("spinbutton", { name: /day/i }));
    await user.keyboard("31");
    await user.click(screen.getByRole("spinbutton", { name: /year/i }));
    await user.keyboard("2027");
    expect(screen.getByTestId("expiration-value")).toHaveTextContent("2027-12-31");
    expect(resolveSymbolQuote).not.toHaveBeenCalled();
    await user.click(screen.getByRole("spinbutton", { name: /month/i }));
    await user.keyboard("11");
    expect(resolveSymbolQuote).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() =>
      expect(resolveSymbolQuote).toHaveBeenCalledExactlyOnceWith(
        "AAPL271130C00150000",
        undefined,
        "OPTION",
      ),
    );
  });

  it("resolves a date loaded by the form without requiring a manual edit", async () => {
    const user = userEvent.setup();
    vi.mocked(resolveSymbolQuote).mockClear();
    render(<OptionContractTestForm />);
    await user.click(screen.getByRole("button", { name: "Reset expiration" }));
    await waitFor(() =>
      expect(resolveSymbolQuote).toHaveBeenCalledExactlyOnceWith(
        "AAPL300615C00150000",
        undefined,
        "OPTION",
      ),
    );
  });
  it("autofills and resolves a selected option contract", async () => {
    const user = userEvent.setup();
    vi.mocked(resolveSymbolQuote).mockClear();
    render(<OptionContractTestForm />);
    await user.click(screen.getByRole("button", { name: "Select option contract" }));
    expect(screen.getByTestId("expiration-value")).toHaveTextContent("2028-01-21");
    expect(screen.getByRole("spinbutton", { name: /year/i })).toHaveAttribute(
      "aria-valuenow",
      "2028",
    );
    expect(screen.getByRole("textbox", { name: "Option underlying" })).toHaveValue("MSFT");
    await waitFor(() =>
      expect(resolveSymbolQuote).toHaveBeenCalledExactlyOnceWith(
        "MSFT280121P00200000",
        undefined,
        "OPTION",
      ),
    );
  });

  it("accepts a calendar selection and resolves it when editing ends", async () => {
    const user = userEvent.setup();
    render(<OptionContractTestForm defaultExpirationDate="2027-12-31" />);
    vi.mocked(resolveSymbolQuote).mockClear();
    await user.click(screen.getByRole("button", { name: /Pick a date/ }));
    await user.click(screen.getByRole("button", { name: /December 15, 2027/ }));
    expect(screen.getByTestId("expiration-value")).toHaveTextContent("2027-12-15");
    expect(resolveSymbolQuote).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() =>
      expect(resolveSymbolQuote).toHaveBeenCalledExactlyOnceWith(
        "AAPL271215C00150000",
        undefined,
        "OPTION",
      ),
    );
  });

  it.each([
    { label: "no quote", selection: "without", quote: null, interim: "", expected: "" },
    {
      label: "quote without currency",
      selection: "without",
      quote: { price: 25 },
      interim: "",
      expected: "",
    },
    { label: "search currency", selection: "with", quote: null, interim: "USD", expected: "USD" },
    {
      label: "provider currency",
      selection: "without",
      quote: { currency: "GBP" },
      interim: "",
      expected: "GBP",
    },
  ])(
    "replaces the previous quote currency for a new underlying: $label",
    async ({ selection, quote, interim, expected }) => {
      const user = userEvent.setup();
      vi.mocked(resolveSymbolQuote).mockClear();
      render(
        <OptionContractTestForm
          defaultExpirationDate="2027-06-18"
          defaultCurrency="CAD"
          defaultQuoteCcy="EUR"
        />,
      );
      await waitFor(() => expect(resolveSymbolQuote).toHaveBeenCalledOnce());
      expect(screen.getByTestId("quote-currency")).toHaveTextContent("EUR");
      expect(screen.getByText("Jun 18 €150.00 CALL")).toBeInTheDocument();

      let resolveQuote!: (quote: ResolvedQuote | null) => void;
      vi.mocked(resolveSymbolQuote).mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            resolveQuote = resolve;
          }),
      );
      await user.click(
        screen.getByRole("button", { name: `Select underlying ${selection} currency` }),
      );
      expect(screen.getByTestId("quote-currency").textContent).toBe(interim);
      if (!interim) expect(screen.getByText("Jun 18 CA$150.00 CALL")).toBeInTheDocument();
      await waitFor(() =>
        expect(resolveSymbolQuote).toHaveBeenLastCalledWith(
          "MSFT270618C00150000",
          undefined,
          "OPTION",
        ),
      );

      await act(async () => resolveQuote(quote));
      expect(screen.getByTestId("quote-currency").textContent).toBe(expected);
      if (!expected) expect(screen.getByText("Jun 18 CA$150.00 CALL")).toBeInTheDocument();
    },
  );

  it("keeps a confirmed quote currency and confirms inferred CAD across contracts", async () => {
    const user = userEvent.setup();
    const onSubmit = vi.fn();
    const call = pendingQuote();
    vi.mocked(resolveSymbolQuote)
      .mockReset()
      .mockResolvedValueOnce(null)
      .mockResolvedValueOnce({ currency: "EUR" })
      .mockResolvedValueOnce(null)
      .mockReturnValueOnce(call.promise)
      .mockResolvedValueOnce({ currency: "USD" });
    render(
      <OptionContractTestForm
        defaultExpirationDate="2027-06-18"
        defaultCurrency="CAD"
        onSubmit={onSubmit}
      />,
    );
    await waitFor(() =>
      expect(resolveSymbolQuote).toHaveBeenCalledExactlyOnceWith(
        "AAPL270618C00150000",
        undefined,
        "OPTION",
      ),
    );

    await user.click(screen.getByRole("button", { name: "Select underlying without currency" }));
    await waitFor(() => expect(screen.getByTestId("quote-currency")).toHaveTextContent("EUR"));
    expect(screen.getByText("Jun 18 €150.00 CALL")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Select underlying without currency" }));
    expect(screen.getByTestId("quote-currency")).toHaveTextContent("EUR");
    expect(screen.getByText("Jun 18 €150.00 CALL")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(onSubmit).toHaveBeenCalledOnce());
    expect(onSubmit.mock.calls[0][0]).toMatchObject({ currency: "CAD", symbolQuoteCcy: "EUR" });

    await user.click(screen.getByRole("button", { name: "Select underlying with currency" }));
    expect(screen.getByTestId("quote-currency")).toHaveTextContent("USD");
    expect(resolveSymbolQuote).toHaveBeenCalledTimes(3);
    expect(resolveSymbolQuote).toHaveBeenLastCalledWith("MSFT270618C00150000", undefined, "OPTION");

    await user.click(screen.getByRole("button", { name: "Select CAD listing on XNAS" }));
    await waitFor(() => expect(resolveSymbolQuote).toHaveBeenCalledTimes(4));
    await act(async () => call.resolve({ currency: "CAD" }));
    await user.click(screen.getByRole("button", { name: "Put" }));
    await waitFor(() => expect(screen.getByTestId("activity-currency")).toHaveTextContent("USD"));
    expect(screen.getByTestId("quote-currency")).toHaveTextContent("USD");
  });

  it("summarizes the strike in the option's quote currency, not the activity's", () => {
    render(
      <OptionContractTestForm
        defaultExpirationDate="2027-06-18"
        defaultStrikePrice={1234.5}
        defaultCurrency="CAD"
        defaultQuoteCcy="USD"
      />,
    );

    expect(screen.getByText("Jun 18 $1,234.50 CALL")).toBeInTheDocument();
  });

  it("summarizes the strike in the quote currency the provider confirms", async () => {
    vi.mocked(resolveSymbolQuote).mockResolvedValueOnce({ currency: "EUR" });
    render(
      <OptionContractTestForm
        defaultExpirationDate="2027-06-18"
        defaultStrikePrice={1234.5}
        defaultQuoteCcy="USD"
      />,
    );

    expect(await screen.findByText("Jun 18 €1,234.50 CALL")).toBeInTheDocument();
  });

  it("summarizes the strike in the activity currency without a quote currency", () => {
    render(
      <OptionContractTestForm
        defaultExpirationDate="2027-06-18"
        defaultStrikePrice={1234.5}
        defaultCurrency="CAD"
      />,
    );

    expect(screen.getByText("Jun 18 CA$1,234.50 CALL")).toBeInTheDocument();
  });
});
