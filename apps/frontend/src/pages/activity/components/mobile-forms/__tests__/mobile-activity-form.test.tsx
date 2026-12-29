import { ActivityEditCancelled } from "@/features/spending/components/activity-split-review-provider";
import { logger, resolveSymbolQuote } from "@/adapters";
import type TickerSearchInput from "@/components/ticker-search";
import { toast } from "sonner";
import { ActivityType, InstrumentType } from "@/lib/constants";
import type { ActivityDetails, ResolvedQuote, SymbolSearchResult } from "@/lib/types";
import {
  act,
  fireEvent,
  render as renderWithFormatting,
  screen,
  waitFor,
  within,
} from "@/test/render";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import userEvent from "@testing-library/user-event";
import { Activity, type ComponentProps, type ReactElement, type ReactNode } from "react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { AccountSelectOption } from "../../forms/fields";
import { MobileActivityForm } from "../mobile-activity-form";

const mocks = vi.hoisted(() => ({ realDetails: false }));
const { updateActivity } = vi.hoisted(() => ({ updateActivity: vi.fn() }));
const optionSearchResult: SymbolSearchResult = {
  symbol: "MSFT",
  exchange: "NASDAQ",
  exchangeMic: "XNAS",
  currency: "CAD",
  currencySource: "exchange_inferred",
  shortName: "",
  quoteType: "OPTION",
  index: "",
  score: 0,
  typeDisplay: "",
  longName: "",
};

function render(ui: ReactElement) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return renderWithFormatting(ui, {
    wrapper: ({ children }) => (
      <QueryClientProvider client={client}>{children}</QueryClientProvider>
    ),
  });
}

vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ settings: { baseCurrency: "USD" } }),
}));
vi.mock("@/adapters", async () => {
  const actual = await vi.importActual<typeof import("@/adapters")>("@/adapters");
  return { ...actual, resolveSymbolQuote: vi.fn().mockResolvedValue(null), updateActivity };
});
vi.mock("@/components/ticker-search", () => ({
  default: ({ onSelectResult }: ComponentProps<typeof TickerSearchInput>) => (
    <button type="button" onClick={() => onSelectResult("MSFT280121C00200000", optionSearchResult)}>
      Select option contract
    </button>
  ),
}));

// The type step scrolls its options, and the scroll area needs a
// ResizeObserver jsdom does not provide.
beforeAll(() => {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  if (!HTMLElement.prototype.scrollIntoView) HTMLElement.prototype.scrollIntoView = () => undefined;
});

vi.mock("@wealthfolio/ui/components/ui/sheet", () => ({
  Sheet: ({
    children,
    open,
    onOpenChange,
  }: {
    children: ReactNode;
    open?: boolean;
    onOpenChange?: (open: boolean, details?: { reason: string; cancel: () => void }) => void;
  }) =>
    open ? (
      <>
        <button type="button" onClick={() => onOpenChange?.(false)}>
          Close sheet
        </button>
        {/* The sheet's Escape, which Android's Back sends. */}
        <button
          type="button"
          onClick={() => onOpenChange?.(false, { reason: "escape-key", cancel: () => undefined })}
        >
          Escape sheet
        </button>
        {children}
      </>
    ) : null,
  SheetContent: ({ children }: { children: ReactNode }) => <div>{children}</div>,
  SheetDescription: ({ children }: { children: ReactNode }) => <p>{children}</p>,
  SheetFooter: ({ children }: { children: ReactNode }) => <footer>{children}</footer>,
  SheetHeader: ({ children }: { children: ReactNode }) => <header>{children}</header>,
  SheetTitle: ({ children }: { children: ReactNode }) => <h2>{children}</h2>,
}));

// The details step has its own field-level coverage; what matters here is which
// type it is handed, and whether it is reached at all.
vi.mock("../mobile-details-step", async () => {
  const actual =
    await vi.importActual<typeof import("../mobile-details-step")>("../mobile-details-step");
  const { useFormContext } = await import("react-hook-form");
  return {
    MobileDetailsStep: (props: ComponentProps<typeof actual.MobileDetailsStep>) => {
      const { activityType, isEditing, amountWasEdited, typeField } = props;
      const form = useFormContext();
      const currency = form.watch("currency");
      const quoteCcy = form.watch("symbolQuoteCcy");
      if (mocks.realDetails) {
        return (
          <>
            <actual.MobileDetailsStep {...props} />
            <output data-testid="mobile-currency" data-quote-currency={quoteCcy}>
              {currency}
            </output>
          </>
        );
      }
      return (
        <div
          data-testid="details-step"
          data-editing={String(!!isEditing)}
          data-quote-ccy={form.getValues("symbolQuoteCcy")}
          data-fee={String(form.getValues("fee"))}
          data-tax={String(form.getValues("tax"))}
        >
          <span data-testid="details-type">{activityType ?? "no-type"}</span>
          {typeField}
          <input aria-label="Record notes" {...form.register("comment")} />
          <button
            type="button"
            onClick={() => form.setValue("activityDate", new Date("2026-02-01T10:00:00Z"))}
          >
            Correct record date
          </button>
          <button
            type="button"
            onClick={() => form.setValue("fee", undefined, { shouldDirty: true })}
          >
            Clear fee
          </button>
          <button
            type="button"
            onClick={() => {
              form.setValue("feeLines", [], { shouldDirty: true });
              form.setValue("taxLines", [], { shouldDirty: true });
            }}
          >
            Remove fee and tax lines
          </button>
          {[false, true].map((unfinished) => (
            <button
              key={String(unfinished)}
              type="button"
              onClick={() => {
                form.setValue("fee", 5, { shouldDirty: true });
                form.setValue("feeLines", [{ label: unfinished ? "" : "Commission", amount: 5 }], {
                  shouldDirty: true,
                });
                form.setValue("tax", 2, { shouldDirty: true });
                form.setValue("taxLines", [{ label: "Stamp duty", amount: 2 }], {
                  shouldDirty: true,
                });
              }}
            >
              {unfinished ? "Enter an unfinished fee line" : "Enter fee and tax lines"}
            </button>
          ))}
          <button
            type="button"
            onClick={() => {
              form.setValue("accountId", "acc_1");
              form.setValue("currency", "USD");
              form.setValue("fee", 0);
              form.setValue("tax", 0);
              form.setValue("assetId", "AAPL");
              form.setValue("quantity", 2);
              form.setValue("unitPrice", 25);
              form.setValue("amount", 60);
              if (amountWasEdited) amountWasEdited.current = true;
            }}
          >
            Enter a trade with its own total
          </button>
          {[
            { label: "Enter a dividend before tax", grossAmount: 100, tax: 15, fee: 0, amount: 85 },
            {
              label: "Enter a tax above the dividend",
              grossAmount: 10,
              tax: 15,
              fee: 0,
              amount: 0,
            },
            {
              label: "Enter charges above the interest",
              grossAmount: 10,
              tax: 5,
              fee: 10,
              amount: 0,
            },
          ].map(({ label, grossAmount, tax, fee, amount }) => (
            <button
              key={label}
              type="button"
              onClick={() => {
                form.setValue("accountId", "acc_1");
                form.setValue("currency", "USD");
                if (activityType === ActivityType.DIVIDEND) form.setValue("assetId", "AAPL");
                form.setValue("grossAmount", grossAmount);
                form.setValue("tax", tax);
                form.setValue("fee", fee);
                form.setValue("amount", amount);
              }}
            >
              {label}
            </button>
          ))}
        </div>
      );
    },
  };
});

// The sheet form records and edits a conversion; a stub shows what it got.
vi.mock("../../activity-form", () => ({
  ActivityForm: ({
    activity,
    hidePicker,
    allowedTypes,
    phoneTypeChange,
  }: {
    activity?: Partial<ActivityDetails>;
    hidePicker?: boolean;
    allowedTypes?: readonly string[];
    phoneTypeChange?: { type: string; onKeep: () => void };
  }) => (
    <div
      data-testid="sheet-form"
      data-subtype={activity?.subtype}
      data-account={activity?.accountId}
      data-hide-picker={String(!!hidePicker)}
      data-allowed-types={allowedTypes?.join()}
      data-type={phoneTypeChange?.type}
    >
      {phoneTypeChange && <button onClick={phoneTypeChange.onKeep}>Keep type</button>}
    </div>
  ),
}));

const noopMutation = { mutateAsync: vi.fn(), isPending: false };
const savePairMutation = { mutateAsync: vi.fn(), isPending: false };

vi.mock(
  "@/features/spending/components/activity-split-review-provider",
  async (importOriginal) => ({
    ...(await importOriginal<
      typeof import("@/features/spending/components/activity-split-review-provider")
    >()),
    useActivitySplitReview: () => (updates: unknown[]) => Promise.resolve(updates),
  }),
);

vi.mock("../../../hooks/use-activity-mutations", () => ({
  useActivityMutations: () => ({
    addActivityMutation: noopMutation,
    updateActivityMutation: noopMutation,
    deleteActivityMutation: noopMutation,
    duplicateActivityMutation: noopMutation,
    saveActivitiesMutation: noopMutation,
    saveInternalTransferPairMutation: savePairMutation,
    linkTransferActivitiesMutation: noopMutation,
    unlinkTransferActivitiesMutation: noopMutation,
  }),
}));

const accounts: AccountSelectOption[] = [
  { value: "acc_1", label: "Brokerage", currency: "USD" } as AccountSelectOption,
];

function activity(activityType: ActivityType): Partial<ActivityDetails> {
  return {
    id: "act_1",
    activityType,
    accountId: "acc_1",
    currency: "USD",
    date: "2026-01-15T00:00:00Z",
  };
}

function renderForm(activityToEdit: Partial<ActivityDetails>) {
  return render(
    <MobileActivityForm accounts={accounts} open onClose={vi.fn()} activity={activityToEdit} />,
  );
}

describe("mobile option premium", () => {
  const quote = vi.mocked(resolveSymbolQuote);
  beforeEach(() => {
    mocks.realDetails = true;
    quote.mockReset().mockResolvedValue(null);
  });
  afterEach(() => {
    mocks.realDetails = false;
  });

  function pendingQuote() {
    let resolve!: (quote: ResolvedQuote | null) => void;
    return { promise: new Promise<ResolvedQuote | null>((done) => void (resolve = done)), resolve };
  }

  const buyOption = { activityType: ActivityType.BUY, instrumentType: InstrumentType.OPTION };
  const sellOption = { activityType: ActivityType.SELL, instrumentType: InstrumentType.OPTION };
  const optionForm = (type: ActivityType = ActivityType.BUY, open = true, direct = false) => (
    <MobileActivityForm
      accounts={accounts}
      activity={type === ActivityType.SELL ? sellOption : buyOption}
      open={open}
      startOnDetails={direct}
    />
  );

  const click = (name: string) =>
    void fireEvent.click(screen.getByText(name, { exact: true, selector: "button, span" }));
  const next = () => act(async () => click("Next"));
  async function openOption(startOnDetails = false) {
    if (!startOnDetails) await next();
    await act(async () => click("Select option contract"));
  }

  const premium = () => screen.getByLabelText<HTMLInputElement>("Premium/Share");
  const currency = () => screen.getByTestId("mobile-currency");
  function expectCurrency(activity: string, quote: string) {
    expect(currency()).toHaveTextContent(activity);
    expect(currency()).toHaveAttribute("data-quote-currency", quote);
  }

  it("keeps a cleared BUY premium across Back and Next", async () => {
    const first = pendingQuote();
    const second = pendingQuote();
    quote.mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise);
    render(optionForm());
    await openOption();
    const price = premium();
    fireEvent.change(price, { target: { value: "9" } });
    fireEvent.change(price, { target: { value: "" } });
    click("Back");
    await next();

    await act(async () => first.resolve({ currency: "EUR", price: 21 }));
    expectCurrency("CAD", "CAD");
    await act(async () => second.resolve({ currency: "USD", price: 42 }));
    expect(premium()).toHaveValue("");
    expectCurrency("USD", "USD");
  });

  it("discards a completed BUY currency confirmation on Back", async () => {
    const first = pendingQuote();
    quote.mockReturnValueOnce(first.promise).mockResolvedValueOnce({ currency: "GBP" });
    render(optionForm());
    await openOption();
    await act(async () => first.resolve({ currency: "CAD" }));
    click("Back");
    await next();
    await waitFor(() => expectCurrency("CAD", "GBP"));
  });

  it("keeps a running lookup when the listing is picked again after Back and Next", async () => {
    const second = pendingQuote();
    quote.mockResolvedValueOnce({ currency: "USD" }).mockReturnValueOnce(second.promise);
    render(optionForm());
    await openOption();
    await waitFor(() => expectCurrency("USD", "USD"));
    click("Back");
    await next();
    await waitFor(() => expect(quote).toHaveBeenCalledTimes(2));
    act(() => click("Select option contract"));
    expectCurrency("CAD", "CAD");
    await act(async () => {
      second.resolve({ currency: "USD" });
      await second.promise;
    });
    expectCurrency("USD", "USD");
    expect(quote).toHaveBeenCalledTimes(2);
  });

  it("clears an armed mobile currency choice from the picker", async () => {
    const put = pendingQuote();
    quote.mockResolvedValueOnce({ currency: "CAD" }).mockReturnValueOnce(put.promise);
    render(optionForm(ActivityType.BUY, true, true));
    await openOption(true);
    click("Put");
    fireEvent.click(screen.getByTestId("advanced-options-button"));
    fireEvent.click(screen.getByTestId("advanced-currency-input"));
    fireEvent.click(
      screen.getByText("Canadian dollar (CAD)", {
        selector: '[role="option"][data-value="CAD"]',
      }),
    );
    await act(async () => put.resolve({ currency: "USD" }));
    expectCurrency("CAD", "USD");
  });

  it("keeps a mobile currency quick choice across Back and Next", async () => {
    quote.mockReturnValueOnce(pendingQuote().promise).mockResolvedValueOnce({ currency: "EUR" });
    render(optionForm());
    await openOption();
    fireEvent.click(screen.getByTestId("advanced-options-button"));
    fireEvent.click(screen.getByText("CAD", { exact: true, selector: "button" }));
    click("Back");
    await next();
    await waitFor(() => expectCurrency("CAD", "EUR"));
  });

  it("clears pending confirmation when SELL leaves for Deposit and Stock", async () => {
    quote
      .mockReturnValueOnce(pendingQuote().promise)
      .mockResolvedValueOnce({ currency: "USD" })
      .mockReturnValueOnce(pendingQuote().promise)
      .mockResolvedValueOnce({ currency: "EUR" });
    render(optionForm(ActivityType.SELL));
    await openOption();
    click("Back");
    fireEvent.click(screen.getByLabelText("Deposit", { selector: "input" }));
    await next();
    click("Back");
    fireEvent.click(screen.getByLabelText("Sell", { selector: "input" }));
    await next();
    await waitFor(() => expectCurrency("CAD", "USD"));

    click("Select option contract");
    click("Stock");
    click("Option");
    await waitFor(() => expectCurrency("CAD", "EUR"));
  });

  it("keeps a typed mobile premium through Stock and releases it on reset", async () => {
    const user = userEvent.setup({ skipHover: true });
    const put = pendingQuote();
    quote
      .mockResolvedValueOnce({ price: 21 })
      .mockResolvedValueOnce(null)
      .mockReturnValueOnce(put.promise)
      .mockResolvedValue({ price: 42 });
    const view = render(optionForm(ActivityType.BUY, true, true));
    await openOption(true);
    await waitFor(() => expect(premium()).toHaveValue("21"));
    click("Stock");
    const stockPrice = screen.getByLabelText("Price");
    await user.clear(stockPrice);
    await user.type(stockPrice, "9");
    click("Option");
    click("Put");
    await waitFor(() => expect(quote).toHaveBeenCalledTimes(3));
    expect(premium()).toHaveValue("9");
    await user.clear(premium());
    await act(async () => put.resolve({ price: 30 }));
    expect(premium()).toHaveValue("");

    view.rerender(optionForm(ActivityType.BUY, false, true));
    view.rerender(optionForm(ActivityType.BUY, true, true));
    await openOption(true);
    await waitFor(() => expect(premium()).toHaveValue("42"));
  });

  it("keeps a new pending listing after a completed mobile currency response", async () => {
    quote
      .mockResolvedValueOnce({ currency: "CAD" })
      .mockResolvedValueOnce({ currency: "USD" })
      .mockReturnValueOnce(pendingQuote().promise)
      .mockResolvedValueOnce({ currency: "EUR" });
    render(optionForm());
    await openOption();
    click("Put");
    await waitFor(() => expectCurrency("USD", "USD"));
    await act(async () => click("Select option contract"));
    click("Back");
    await next();
    await waitFor(() => expectCurrency("EUR", "EUR"));
  });

  it("clears option refs when keeping the stored type after a change", async () => {
    const user = userEvent.setup({ skipHover: true });
    const first = pendingQuote();
    const fresh = pendingQuote();
    quote.mockReturnValueOnce(first.promise).mockReturnValueOnce(fresh.promise);
    render(
      <MobileActivityForm
        accounts={accounts}
        open
        activity={{
          ...activity(ActivityType.BUY),
          currency: "CAD",
          instrumentType: InstrumentType.OPTION,
          assetSymbol: "MSFT280121C00200000",
          assetId: "MSFT280121C00200000",
          assetQuoteCcy: "CAD",
          exchangeMic: "XNAS",
          unitPrice: null,
        }}
        allowedTypes={["BUY", "FEE"]}
      />,
    );
    await waitFor(() => expect(quote).toHaveBeenCalledOnce());
    await act(async () => first.resolve({ price: 21 }));
    expect(premium()).toHaveValue("21");
    fireEvent.change(premium(), { target: { value: "9" } });
    click("Select option contract");

    await user.click(screen.getByLabelText("Activity Type"));
    await user.click(await screen.findByRole("option", { name: "Fee" }));
    await waitFor(() =>
      expect(
        screen.queryByTestId("sheet-form") ?? screen.queryByRole("button", { name: "Discard" }),
      ).not.toBeNull(),
    );
    const discard = screen.queryByRole("button", { name: "Discard" });
    if (discard) await user.click(discard);
    await screen.findByTestId("sheet-form");
    click("Keep type");
    await waitFor(() => expect(quote).toHaveBeenCalledTimes(2));
    await act(async () => fresh.resolve({ currency: "EUR", price: 42 }));
    await waitFor(() =>
      expect({
        price: premium().value,
        currency: currency().textContent,
        quote: currency().dataset.quoteCurrency,
      }).toEqual({ price: "42", currency: "CAD", quote: "EUR" }),
    );
  });
});

describe("MobileActivityForm reclassification", () => {
  it("keeps provider-only types out of the ordinary creation picker", () => {
    render(<MobileActivityForm accounts={accounts} open onClose={vi.fn()} />);

    expect(screen.queryByRole("radio", { name: /Credit/i })).not.toBeInTheDocument();
    expect(screen.queryByRole("radio", { name: /^Adjustment\b/i })).not.toBeInTheDocument();
  });

  it("starts an activity with no editable type on the type step", () => {
    renderForm(activity(ActivityType.UNKNOWN));

    expect(screen.getByText("Select Transaction Type")).toBeInTheDocument();
    expect(screen.queryByTestId("details-step")).not.toBeInTheDocument();
  });

  it("reaches the details step for the type picked to replace UNKNOWN", async () => {
    const user = userEvent.setup();
    renderForm(activity(ActivityType.UNKNOWN));

    await user.click(screen.getByRole("radio", { name: /Deposit/i }));
    await user.click(screen.getByRole("button", { name: /Next/i }));

    const details = await screen.findByTestId("details-step");
    expect(details).toHaveTextContent(ActivityType.DEPOSIT);
    // Still an edit of the existing row, not a new activity.
    expect(details).toHaveAttribute("data-editing", "true");
  });

  it("can reclassify UNKNOWN as CREDIT", async () => {
    const user = userEvent.setup();
    renderForm(activity(ActivityType.UNKNOWN));

    await user.click(screen.getByRole("radio", { name: /Credit/i }));
    await user.click(screen.getByRole("button", { name: /Next/i }));

    expect(await screen.findByTestId("details-step")).toHaveTextContent(ActivityType.CREDIT);
  });

  it.each([ActivityType.CREDIT, ActivityType.ADJUSTMENT])(
    "edits a %s row on its own type without a type step",
    (activityType) => {
      renderForm(activity(activityType));

      expect(screen.queryByText("Select Transaction Type")).not.toBeInTheDocument();
      expect(screen.getByTestId("details-step")).toHaveTextContent(activityType);
    },
  );
});

describe("Changing a saved activity's type", () => {
  const pickType = async (user: ReturnType<typeof userEvent.setup>, name: string) => {
    await user.click(screen.getByRole("combobox", { name: "Activity Type" }));
    await user.click(await screen.findByRole("option", { name }));
  };

  it("opens the sheet form on the picked type, and keeping the type comes back", async () => {
    const user = userEvent.setup();
    render(
      <MobileActivityForm
        accounts={accounts}
        open
        onClose={vi.fn()}
        activity={activity(ActivityType.WITHDRAWAL)}
        allowedTypes={["WITHDRAWAL", "FEE"]}
      />,
    );
    // One field for the type: no separate button for one of the choices.
    expect(screen.queryByRole("button", { name: /Change to/ })).not.toBeInTheDocument();

    await pickType(user, "Fee");
    const sheetForm = await screen.findByTestId("sheet-form");
    expect(sheetForm).toHaveAttribute("data-type", ActivityType.FEE);
    expect(sheetForm).toHaveAttribute("data-allowed-types", "WITHDRAWAL,FEE");

    await user.click(screen.getByRole("button", { name: "Keep type" }));
    expect(screen.getByTestId("details-type")).toHaveTextContent(ActivityType.WITHDRAWAL);
  });

  it("asks before dropping unsaved edits", async () => {
    const user = userEvent.setup();
    renderForm(activity(ActivityType.WITHDRAWAL));
    await user.type(screen.getByLabelText("Record notes"), "Rent");

    await pickType(user, "Fee");
    expect(screen.queryByTestId("sheet-form")).not.toBeInTheDocument();

    await user.click(await screen.findByRole("button", { name: "Discard" }));
    expect(await screen.findByTestId("sheet-form")).toHaveAttribute("data-type", ActivityType.FEE);
  });

  it.each([
    [ActivityType.WITHDRAWAL, "Transfer", ActivityType.TRANSFER_OUT],
    [ActivityType.DEPOSIT, "Transfer", ActivityType.TRANSFER_IN],
    [ActivityType.TRANSFER_OUT, "Withdrawal", ActivityType.WITHDRAWAL],
    [ActivityType.TRANSFER_IN, "Deposit", ActivityType.DEPOSIT],
  ])("saves only the type when a cash %s becomes a %s", async (from, picked, target) => {
    updateActivity.mockReset().mockResolvedValue({});
    const user = userEvent.setup();
    const onClose = vi.fn();
    render(
      <MobileActivityForm
        accounts={accounts}
        open
        onClose={onClose}
        activity={{ ...activity(from), currency: "USD", amount: "40.12345", fee: "2" }}
      />,
    );

    await pickType(user, picked);
    const dialog = await screen.findByRole("alertdialog", { name: `Change to ${picked}` });
    expect(screen.queryByTestId("sheet-form")).not.toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "Save" }));

    await waitFor(() => expect(onClose).toHaveBeenCalled());
    const [sent] = updateActivity.mock.calls[0];
    expect(sent).toMatchObject({ id: "act_1", activityType: target });
    // Left out, so what is stored stays as it is.
    expect(sent).not.toHaveProperty("fee");
    expect(sent).not.toHaveProperty("amount");
  });

  it("opens the sheet form for a linked transfer, which it unlinks", async () => {
    const user = userEvent.setup();
    renderForm({
      ...activity(ActivityType.TRANSFER_OUT),
      sourceGroupId: "pair",
      counterpartActivityId: "act_2",
    });

    await pickType(user, "Withdrawal");
    expect(await screen.findByTestId("sheet-form")).toHaveAttribute(
      "data-type",
      ActivityType.WITHDRAWAL,
    );
  });

  it("is not offered for a new activity or a row that has no type yet", () => {
    const { unmount } = render(<MobileActivityForm accounts={accounts} open onClose={vi.fn()} />);
    expect(screen.queryByRole("combobox", { name: "Activity Type" })).not.toBeInTheDocument();
    unmount();

    renderForm(activity(ActivityType.UNKNOWN));
    expect(screen.queryByRole("combobox", { name: "Activity Type" })).not.toBeInTheDocument();
  });
});

describe("Escape on the steps of a new activity", () => {
  it("goes back from the details step to the type step, keeping the sheet open", async () => {
    const user = userEvent.setup();
    const onClose = vi.fn();
    render(<MobileActivityForm accounts={accounts} open onClose={onClose} />);
    await user.click(screen.getByRole("radio", { name: /^Buy\b/i }));
    await user.click(screen.getByRole("button", { name: /Next/i }));
    await screen.findByTestId("details-step");

    await user.click(screen.getByRole("button", { name: "Escape sheet" }));
    expect(await screen.findByText("Select Transaction Type")).toBeInTheDocument();
    expect(screen.queryByTestId("details-step")).not.toBeInTheDocument();
    expect(onClose).not.toHaveBeenCalled();
  });

  it("does not go back a step while a save runs, closing as before", async () => {
    const user = userEvent.setup();
    const onClose = vi.fn();
    savePairMutation.isPending = true;
    try {
      render(<MobileActivityForm accounts={accounts} open onClose={onClose} />);
      await user.click(screen.getByRole("radio", { name: /^Buy\b/i }));
      await user.click(screen.getByRole("button", { name: /Next/i }));
      await screen.findByTestId("details-step");

      await user.click(screen.getByRole("button", { name: "Escape sheet" }));
      expect(onClose).toHaveBeenCalled();
    } finally {
      savePairMutation.isPending = false;
    }
  });

  it("closes the sheet from the type step", async () => {
    const user = userEvent.setup();
    const onClose = vi.fn();
    render(<MobileActivityForm accounts={accounts} open onClose={onClose} />);
    await user.click(screen.getByRole("radio", { name: /^Buy\b/i }));

    await user.click(screen.getByRole("button", { name: "Escape sheet" }));
    await waitFor(() => expect(onClose).toHaveBeenCalled());
  });
});

describe("MobileActivityForm conversions", () => {
  it("hands a new conversion to the sheet form, which records both rows", async () => {
    const user = userEvent.setup();
    render(
      <MobileActivityForm
        accounts={accounts}
        open
        onClose={vi.fn()}
        activity={{ accountId: "acc_1" }}
      />,
    );

    await user.click(screen.getByRole("radio", { name: /Conversion/i }));

    const sheet = await screen.findByTestId("sheet-form");
    expect(sheet).toHaveAttribute("data-subtype", "CONVERSION_OUT");
    expect(sheet).toHaveAttribute("data-account", "acc_1");
    expect(sheet).toHaveAttribute("data-hide-picker", "true");
  });

  it("edits a conversion row in the sheet form", () => {
    renderForm({
      ...activity(ActivityType.ADJUSTMENT),
      subtype: "CONVERSION_IN",
      sourceGroupId: "conv-1",
    });

    expect(screen.getByTestId("sheet-form")).toHaveAttribute("data-subtype", "CONVERSION_IN");
  });

  it("keeps a conversion, which is two rows, out of reclassifying one row", () => {
    renderForm(activity(ActivityType.UNKNOWN));

    expect(screen.getByText("Select Transaction Type")).toBeInTheDocument();
    expect(screen.queryByRole("radio", { name: /Conversion/i })).not.toBeInTheDocument();
  });
});

describe("mobile linked transfer edits", () => {
  it.each([ActivityType.TRANSFER_OUT, ActivityType.TRANSFER_IN])(
    "sends the selected %s record with date and notes corrections in one pair save",
    async (activityType) => {
      savePairMutation.mutateAsync.mockReset().mockResolvedValue({});
      const incoming = activityType === ActivityType.TRANSFER_IN;
      const selectedId = incoming ? "pair-in" : "pair-out";
      const user = userEvent.setup();
      render(
        <MobileActivityForm
          accounts={[...accounts, { value: "acc_2", label: "Other account", currency: "CAD" }]}
          open
          onClose={vi.fn()}
          activity={{
            id: selectedId,
            activityType,
            accountId: incoming ? "acc_2" : "acc_1",
            counterpartAccountId: incoming ? "acc_1" : "acc_2",
            currency: incoming ? "CAD" : "USD",
            counterpartCurrency: incoming ? "USD" : "CAD",
            amount: incoming ? "130" : "100",
            counterpartAmount: incoming ? "100" : "130",
            transferOutId: "pair-out",
            transferInId: "pair-in",
            sourceRecordId: "provider-record",
            sourceGroupId: "wf-transfer-pair",
            date: "2026-01-18T00:00:00Z",
            comment: "Original reference",
          }}
        />,
      );
      await user.clear(screen.getByRole("textbox", { name: "Record notes" }));
      await user.click(screen.getByRole("button", { name: "Correct record date" }));
      await user.click(screen.getByRole("button", { name: "Update Activity" }));
      await waitFor(() =>
        expect(savePairMutation.mutateAsync).toHaveBeenCalledExactlyOnceWith(
          expect.objectContaining({
            editedActivityId: selectedId,
            transferOutId: "pair-out",
            transferInId: "pair-in",
            fromAccountId: "acc_1",
            toAccountId: "acc_2",
            sourceAmount: 100,
            destinationAmount: 130,
            activityDate: new Date("2026-02-01T10:00:00Z"),
            notes: "",
          }),
        ),
      );
    },
  );
});

describe("MobileActivityForm option defaults", () => {
  const option = {
    ...activity(ActivityType.BUY),
    instrumentType: "OPTION",
    assetSymbol: "AAPL270618C01234500",
    currency: "CAD",
  };

  it("starts the quote currency from the option's, not the activity's", () => {
    renderForm({ ...option, assetQuoteCcy: "USD" });

    expect(screen.getByTestId("details-step")).toHaveAttribute("data-quote-ccy", "USD");
  });

  it("starts the quote currency from the activity's when the option's is unknown", () => {
    renderForm(option);

    expect(screen.getByTestId("details-step")).toHaveAttribute("data-quote-ccy", "CAD");
  });
});

describe("mobile trade asset identity", () => {
  it.each([ActivityType.BUY, ActivityType.SELL])(
    "submits the stored %s instrument type and quote currency without reselection",
    async (type) => {
      noopMutation.mutateAsync.mockReset().mockResolvedValue({});
      const user = userEvent.setup();
      renderForm({
        ...activity(type),
        assetId: "asset-usdt",
        assetSymbol: "USDT",
        instrumentType: InstrumentType.CRYPTO,
        assetQuoteCcy: "USD",
        currency: "CAD",
        quantity: "2",
        unitPrice: "25",
        amount: "50",
      });

      await user.click(screen.getByRole("button", { name: "Update Activity" }));

      await waitFor(() =>
        expect(noopMutation.mutateAsync).toHaveBeenCalledExactlyOnceWith(
          expect.objectContaining({
            id: "act_1",
            assetId: "USDT",
            currentAssetId: "asset-usdt",
            symbolInstrumentType: InstrumentType.CRYPTO,
            symbolQuoteCcy: "USD",
            currency: "CAD",
          }),
        ),
      );
    },
  );
});

describe("a trade total typed on a phone screen left for another tab", () => {
  it("is still submitted when the user comes back and saves", async () => {
    noopMutation.mutateAsync.mockReset().mockResolvedValue({});
    const user = userEvent.setup();
    // On a phone, a screen left for another tab is a hidden <Activity>.
    const form = (hidden: boolean) => (
      <Activity mode={hidden ? "hidden" : "visible"}>
        <MobileActivityForm accounts={accounts} open onClose={vi.fn()} />
      </Activity>
    );
    const { rerender } = render(form(false));
    await user.click(screen.getByRole("radio", { name: /^Buy\b/i }));
    await user.click(screen.getByRole("button", { name: /Next/i }));
    await user.click(
      await screen.findByRole("button", { name: "Enter a trade with its own total" }),
    );

    rerender(form(true));
    rerender(form(false));
    await user.click(screen.getByRole("button", { name: "Add Activity" }));

    await waitFor(() =>
      expect(noopMutation.mutateAsync).toHaveBeenCalledExactlyOnceWith(
        expect.objectContaining({ activityType: ActivityType.BUY, amount: 60 }),
      ),
    );
  });
});

describe("a new activity's date on a phone", () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  // The time field shows hours and minutes only.
  it("starts at the current minute, without seconds", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(new Date(2026, 10, 27, 14, 35, 42, 123));
    noopMutation.mutateAsync.mockReset().mockResolvedValue({});
    const user = userEvent.setup();
    render(<MobileActivityForm accounts={accounts} open onClose={vi.fn()} />);

    await user.click(screen.getByRole("radio", { name: /^Buy\b/i }));
    await user.click(screen.getByRole("button", { name: /Next/i }));
    await user.click(
      await screen.findByRole("button", { name: "Enter a trade with its own total" }),
    );
    await user.click(screen.getByRole("button", { name: "Add Activity" }));

    await waitFor(() =>
      expect(noopMutation.mutateAsync).toHaveBeenCalledExactlyOnceWith(
        expect.objectContaining({ activityDate: new Date(2026, 10, 27, 14, 35, 0, 0) }),
      ),
    );
  });
});

describe("fee and tax lines on a phone edit", () => {
  const buyWithLines = {
    ...activity(ActivityType.BUY),
    assetId: "AAPL",
    assetSymbol: "AAPL",
    quantity: "2",
    unitPrice: "25",
    amount: "61.49",
    fee: "9.99",
    tax: "1.5",
    metadata: {
      charges: [
        { category: "fee", label: "Commission", amount: "8.00" },
        { category: "fee", label: "Exchange fee", amount: "1.99" },
        { category: "tax", label: "Stamp duty", amount: "1.50" },
      ],
    },
  };

  it("saves the lines it opened with", async () => {
    noopMutation.mutateAsync.mockReset().mockResolvedValue({});
    const user = userEvent.setup();
    renderForm(buyWithLines);

    await user.click(screen.getByRole("button", { name: "Update Activity" }));
    await waitFor(() =>
      expect(noopMutation.mutateAsync).toHaveBeenCalledExactlyOnceWith(
        expect.objectContaining({
          id: "act_1",
          metadata: {
            charges: [
              { category: "fee", label: "Commission", amount: "8" },
              { category: "fee", label: "Exchange fee", amount: "1.99" },
              { category: "tax", label: "Stamp duty", amount: "1.5" },
            ],
          },
        }),
      ),
    );
    const sent = noopMutation.mutateAsync.mock.calls[0][0] as Record<string, unknown>;
    for (const field of ["feeLines", "taxLines", "hadChargeLines", "chargeLinesLocked"]) {
      expect(sent).not.toHaveProperty(field);
    }
  });

  it("clears the lines once all are removed", async () => {
    noopMutation.mutateAsync.mockReset().mockResolvedValue({});
    const user = userEvent.setup();
    renderForm(buyWithLines);

    await user.click(screen.getByRole("button", { name: "Remove fee and tax lines" }));
    await user.click(screen.getByRole("button", { name: "Update Activity" }));
    await waitFor(() =>
      expect(noopMutation.mutateAsync).toHaveBeenCalledExactlyOnceWith(
        expect.objectContaining({ id: "act_1", metadata: { charges: null } }),
      ),
    );
  });

  it("sends no lines for a type without a lines editor", async () => {
    noopMutation.mutateAsync.mockReset().mockResolvedValue({});
    const user = userEvent.setup();
    renderForm({ ...activity(ActivityType.DEPOSIT), amount: "100", fee: "5" });

    await user.click(screen.getByRole("button", { name: "Update Activity" }));
    await waitFor(() => expect(noopMutation.mutateAsync).toHaveBeenCalledOnce());
    expect(noopMutation.mutateAsync.mock.calls[0][0]).not.toHaveProperty("metadata");
  });

  it("preserves a stored dividend's locked fee when opening it", async () => {
    noopMutation.mutateAsync.mockReset().mockResolvedValue({});
    const user = userEvent.setup();
    renderForm({
      ...buyWithLines,
      activityType: ActivityType.DIVIDEND,
      amount: "100",
    });

    await user.click(screen.getByRole("button", { name: "Update Activity" }));

    await waitFor(() => expect(noopMutation.mutateAsync).toHaveBeenCalledOnce());
    expect(noopMutation.mutateAsync.mock.calls[0][0]).toMatchObject({
      activityType: ActivityType.DIVIDEND,
      fee: 9.99,
      tax: 1.5,
    });
    expect(noopMutation.mutateAsync.mock.calls[0][0]).not.toHaveProperty("metadata");
  });
});

describe("phone charge lines after changing type", () => {
  it("closes without discarding when only dividend was selected", async () => {
    const close = vi.fn();
    render(<MobileActivityForm accounts={accounts} open onClose={close} />);
    await userEvent.click(screen.getByRole("radio", { name: /Dividend/i }));
    await userEvent.click(screen.getByRole("button", { name: "Close sheet" }));
    await waitFor(() => expect(close).toHaveBeenCalledOnce());
  });

  const startBuy = async () => {
    renderForm({
      accountId: "acc_1",
      currency: "USD",
      amount: "100",
      assetId: "AAPL",
      assetSymbol: "AAPL",
      quantity: "2",
      unitPrice: "25",
    });
    await userEvent.click(screen.getByRole("radio", { name: /Buy/i }));
    await userEvent.click(screen.getByRole("button", { name: /Next/i }));
  };

  it("discards an unfinished fee line and its hidden fee when switching to dividend", async () => {
    noopMutation.mutateAsync.mockReset().mockResolvedValue({});
    await startBuy();
    await userEvent.click(screen.getByRole("button", { name: "Enter an unfinished fee line" }));
    await userEvent.click(screen.getByRole("button", { name: /Back/i }));
    await userEvent.click(screen.getByRole("radio", { name: /Dividend/i }));
    await userEvent.click(screen.getByRole("button", { name: /Next/i }));
    await userEvent.click(screen.getByRole("button", { name: "Add Activity" }));

    await waitFor(() => expect(noopMutation.mutateAsync).toHaveBeenCalledOnce());
    expect(noopMutation.mutateAsync.mock.calls[0][0]).toMatchObject({
      activityType: ActivityType.DIVIDEND,
      fee: 0,
      tax: 2,
      metadata: { charges: [{ category: "tax", label: "Stamp duty", amount: "2" }] },
    });
  });

  it("drops trade lines when switching to deposit without submitting metadata", async () => {
    noopMutation.mutateAsync.mockReset().mockResolvedValue({});
    await startBuy();
    await userEvent.click(screen.getByRole("button", { name: "Enter fee and tax lines" }));
    await userEvent.click(screen.getByRole("button", { name: /Back/i }));
    await userEvent.click(screen.getByRole("radio", { name: /Deposit/i }));
    await userEvent.click(screen.getByRole("button", { name: /Next/i }));
    await userEvent.click(screen.getByRole("button", { name: "Add Activity" }));

    await waitFor(() => expect(noopMutation.mutateAsync).toHaveBeenCalledOnce());
    expect(noopMutation.mutateAsync.mock.calls[0][0]).toMatchObject({
      activityType: ActivityType.DEPOSIT,
      fee: 5,
    });
    expect(noopMutation.mutateAsync.mock.calls[0][0]).not.toHaveProperty("metadata");
  });

  it("keeps compatible fee and tax lines when switching from buy to sell", async () => {
    noopMutation.mutateAsync.mockReset().mockResolvedValue({});
    await startBuy();
    await userEvent.click(screen.getByRole("button", { name: "Enter fee and tax lines" }));
    await userEvent.click(screen.getByRole("button", { name: /Back/i }));
    await userEvent.click(screen.getByRole("radio", { name: /Sell/i }));
    await userEvent.click(screen.getByRole("button", { name: /Next/i }));
    await userEvent.click(screen.getByRole("button", { name: "Add Activity" }));

    await waitFor(() => expect(noopMutation.mutateAsync).toHaveBeenCalledOnce());
    expect(noopMutation.mutateAsync.mock.calls[0][0]).toMatchObject({
      activityType: ActivityType.SELL,
      fee: 5,
      tax: 2,
      metadata: {
        charges: [
          { category: "fee", label: "Commission", amount: "5" },
          { category: "tax", label: "Stamp duty", amount: "2" },
        ],
      },
    });
  });
});

describe("saved charges on a phone edit", () => {
  it("opens a saved 0 fee and tax empty and still saves them as 0", async () => {
    noopMutation.mutateAsync.mockReset().mockResolvedValue({});
    const user = userEvent.setup();
    renderForm({ ...activity(ActivityType.DEPOSIT), amount: "100", fee: "0", tax: "0" });

    const details = screen.getByTestId("details-step");
    expect(details).toHaveAttribute("data-fee", "undefined");
    expect(details).toHaveAttribute("data-tax", "undefined");

    await user.click(screen.getByRole("button", { name: "Update Activity" }));
    await waitFor(() =>
      expect(noopMutation.mutateAsync).toHaveBeenCalledExactlyOnceWith(
        expect.objectContaining({ id: "act_1", amount: 100, fee: 0 }),
      ),
    );
  });

  it("saves a cleared fee as 0", async () => {
    noopMutation.mutateAsync.mockReset().mockResolvedValue({});
    const user = userEvent.setup();
    renderForm({ ...activity(ActivityType.DEPOSIT), amount: "100", fee: "5" });

    await user.click(screen.getByRole("button", { name: "Clear fee" }));
    await user.click(screen.getByRole("button", { name: "Update Activity" }));
    await waitFor(() =>
      expect(noopMutation.mutateAsync).toHaveBeenCalledExactlyOnceWith(
        expect.objectContaining({ id: "act_1", amount: 100, fee: 0 }),
      ),
    );
  });

  it("saves an external transfer's cleared fee as 0", async () => {
    noopMutation.mutateAsync.mockReset().mockResolvedValue({});
    const user = userEvent.setup();
    renderForm({
      ...activity(ActivityType.TRANSFER_OUT),
      amount: "100",
      fee: "5",
      metadata: { flow: { is_external: true } },
    });

    await user.click(screen.getByRole("button", { name: "Clear fee" }));
    await user.click(screen.getByRole("button", { name: "Update Activity" }));
    await waitFor(() =>
      expect(noopMutation.mutateAsync).toHaveBeenCalledExactlyOnceWith(
        expect.objectContaining({ id: "act_1", activityType: ActivityType.TRANSFER_OUT, fee: 0 }),
      ),
    );
  });

  it("leaves both legs' fees as stored when a securities transfer's fee is cleared", async () => {
    noopMutation.mutateAsync.mockReset().mockResolvedValue({});
    const user = userEvent.setup();
    render(
      <MobileActivityForm
        accounts={[...accounts, { value: "acc_2", label: "Other account", currency: "USD" }]}
        open
        onClose={vi.fn()}
        activity={{
          id: "pair-out",
          activityType: ActivityType.TRANSFER_OUT,
          accountId: "acc_1",
          counterpartAccountId: "acc_2",
          currency: "USD",
          assetId: "asset-aapl",
          assetSymbol: "AAPL",
          quantity: "2",
          unitPrice: "100",
          fee: "5",
          transferOutId: "pair-out",
          transferInId: "pair-in",
          date: "2026-01-18T00:00:00Z",
        }}
      />,
    );

    await user.click(screen.getByRole("button", { name: "Clear fee" }));
    await user.click(screen.getByRole("button", { name: "Update Activity" }));
    await waitFor(() => expect(noopMutation.mutateAsync).toHaveBeenCalledOnce());
    const { updates } = noopMutation.mutateAsync.mock.calls[0][0];
    expect(updates.map((leg: { id: string }) => leg.id)).toEqual(["pair-out", "pair-in"]);
    for (const leg of updates) expect(leg.fee).toBeUndefined();
  });

  it.each([
    ["drops a note that repeats the description", undefined, null],
    ["keeps it on a grouped row", "pair", "CARD TESCO 3021"],
  ])("%s when saving", async (_, sourceGroupId, comment) => {
    noopMutation.mutateAsync.mockReset().mockResolvedValue({});
    const user = userEvent.setup();
    const text = "CARD TESCO 3021";
    renderForm({
      ...activity(ActivityType.DEPOSIT),
      amount: "100",
      comment: text,
      description: text,
      sourceGroupId,
    });

    await user.click(screen.getByRole("button", { name: "Update Activity" }));
    await waitFor(() =>
      expect(noopMutation.mutateAsync).toHaveBeenCalledExactlyOnceWith(
        expect.objectContaining({ id: "act_1", description: text, comment }),
      ),
    );
  });

  it("opens a saved charge with its value", () => {
    renderForm({ ...activity(ActivityType.DEPOSIT), amount: "100", fee: "1.5", tax: "2" });

    const details = screen.getByTestId("details-step");
    expect(details).toHaveAttribute("data-fee", "1.5");
    expect(details).toHaveAttribute("data-tax", "2");
  });
});

describe("income entered before tax on a phone", () => {
  async function enterIncome(type: RegExp, button: string) {
    noopMutation.mutateAsync.mockReset().mockResolvedValue({});
    const user = userEvent.setup();
    render(<MobileActivityForm accounts={accounts} open onClose={vi.fn()} />);
    await user.click(screen.getByRole("radio", { name: type }));
    await user.click(screen.getByRole("button", { name: /Next/i }));
    await user.click(await screen.findByRole("button", { name: button }));
    await user.click(screen.getByRole("button", { name: "Add Activity" }));
  }

  it("saves the received amount and not the amount before tax", async () => {
    await enterIncome(/^Dividend\b/i, "Enter a dividend before tax");

    await waitFor(() => expect(noopMutation.mutateAsync).toHaveBeenCalledOnce());
    const saved = noopMutation.mutateAsync.mock.calls[0][0];
    expect(saved).toMatchObject({ activityType: ActivityType.DIVIDEND, amount: 85, tax: 15 });
    expect(saved).not.toHaveProperty("grossAmount");
  });

  it("is refused when the tax is more than the amount before tax", async () => {
    await enterIncome(/^Dividend\b/i, "Enter a tax above the dividend");

    // The details step stays open instead of saving.
    expect(await screen.findByTestId("details-step")).toBeInTheDocument();
    expect(noopMutation.mutateAsync).not.toHaveBeenCalled();
  });

  it("is refused when interest's tax and fee together are more than it", async () => {
    await enterIncome(/^Interest\b/i, "Enter charges above the interest");

    expect(await screen.findByTestId("details-step")).toBeInTheDocument();
    expect(noopMutation.mutateAsync).not.toHaveBeenCalled();
  });
});

it("keeps a mobile edit open without a failure toast when split review is cancelled", async () => {
  const previousCalls = noopMutation.mutateAsync.mock.calls.length;
  noopMutation.mutateAsync.mockRejectedValueOnce(new ActivityEditCancelled());
  const errorToast = vi.spyOn(toast, "error");
  const close = vi.fn();
  const user = userEvent.setup();
  render(
    <MobileActivityForm
      accounts={accounts}
      open
      onClose={close}
      activity={{ ...activity(ActivityType.DEPOSIT), amount: "100" }}
    />,
  );
  await user.click(screen.getByRole("button", { name: "Update Activity" }));
  await waitFor(() => expect(noopMutation.mutateAsync).toHaveBeenCalledTimes(previousCalls + 1));
  expect(errorToast).not.toHaveBeenCalled();
  expect(close).not.toHaveBeenCalled();
  expect(screen.getByTestId("details-step")).toBeInTheDocument();
  errorToast.mockRestore();
});

it("logs why a mobile save failed without the values entered", async () => {
  noopMutation.mutateAsync.mockReset().mockRejectedValue(new Error("Save rejected"));
  const logError = vi.spyOn(logger, "error").mockImplementation(() => undefined);
  const user = userEvent.setup();
  renderForm({ ...activity(ActivityType.DEPOSIT), amount: "1234.56", fee: "7.89" });
  await user.type(screen.getByLabelText("Record notes"), "Private note");
  await user.click(screen.getByRole("button", { name: "Update Activity" }));

  await waitFor(() => expect(logError).toHaveBeenCalled());
  const logged = logError.mock.calls.map(([message]) => message).join("\n");
  expect(logged).toContain("Save rejected");
  expect(logged).toContain(ActivityType.DEPOSIT);
  for (const entered of ["1234.56", "7.89", "Private note", "acc_1"]) {
    expect(logged).not.toContain(entered);
  }
  logError.mockRestore();
});
