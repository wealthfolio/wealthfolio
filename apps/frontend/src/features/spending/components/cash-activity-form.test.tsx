import { createInstance } from "i18next";
import { I18nextProvider, initReactI18next } from "react-i18next";
import { useTaxonomy } from "@/hooks/use-taxonomies";
import enActivity from "@/i18n/locales/en/activity.json";
import enCommon from "@/i18n/locales/en/common.json";
import enCommonTaxonomies from "@/i18n/locales/en/taxonomies.json";
import zhCommon from "@/i18n/locales/zh/common.json";
import zhCommonTaxonomies from "@/i18n/locales/zh/taxonomies.json";
import enSpending from "@/i18n/locales/en/spending.json";
import zhSpending from "@/i18n/locales/zh/spending.json";
import { act, render, screen, waitFor } from "@/test/render";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { toast } from "sonner";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { createActivity, findTransferMatchCandidates, updateActivity } from "@/adapters";
import { ActivityStatus } from "@/lib/constants";
import type { Activity } from "@/lib/types";
import { CashActivityForm } from "./cash-activity-form";

// jsdom has neither; the phone layout's lists use both.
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

async function chooseAccount(user: ReturnType<typeof userEvent.setup>, name: RegExp) {
  await user.click(screen.getByRole("combobox", { name: "Account" }));
  await user.click(await screen.findByRole("option", { name }));
}

vi.mock("@/adapters", () => ({
  createActivity: vi.fn(),
  findTransferMatchCandidates: vi.fn(() => Promise.resolve([])),
  updateActivity: vi.fn((payload: unknown) => Promise.resolve(payload)),
  logger: { error: vi.fn(), warn: vi.fn(), info: vi.fn(), debug: vi.fn() },
}));
// Each factory builds its value ONCE and hands back the same reference. The
// real hooks are React Query-backed and stable; a mock that returns a fresh
// array every render makes `spendingAccounts` a new identity each pass, which
// re-fires the reset effect that depends on it and never settles.
vi.mock("@/hooks/use-accounts", () => {
  const accounts = [
    {
      id: "card",
      name: "WS Visa Infinite",
      currency: "CAD",
      accountType: "CREDIT_CARD",
      isActive: true,
    },
    { id: "euro", name: "Spending Euro", currency: "EUR", accountType: "CASH", isActive: true },
    { id: "chequing", name: "WS Chequing", currency: "CAD", accountType: "CASH", isActive: true },
  ];
  return { useAccounts: () => ({ accounts }) };
});
vi.mock("@/hooks/use-settings", () => {
  const data = { baseCurrency: "CAD" };
  return { useSettings: () => ({ data }) };
});
const platform = vi.hoisted(() => ({ isMobile: false, isIOS: false }));
vi.mock("@/hooks/use-platform", () => ({
  useIsMobileViewport: () => platform.isMobile,
  usePlatform: () => ({ isIOS: platform.isIOS }),
}));
vi.mock("@/hooks/use-taxonomies", () => {
  const result = { data: null };
  return { useTaxonomy: vi.fn(() => result) };
});
vi.mock("../hooks/use-spending-settings", () => {
  const settings = { accountIds: ["card", "euro", "chequing"] };
  return { useSpendingSettings: () => ({ settings }) };
});
vi.mock("../hooks/use-spending-events", () => {
  const empty = { data: [] };
  const events = {
    data: [
      { id: "trip", eventTypeId: "travel", name: "Weekend trip", startDate: "2026-07-13" },
      { id: "vacation", eventTypeId: "travel", name: "Vacation", startDate: "2026-07-01" },
    ],
  };
  return { useSpendingEvents: () => events, useEventTypes: () => empty };
});
const payeeAdapters = vi.hoisted(() => ({
  createPayee: vi.fn(),
  setActivityPayees: vi.fn(),
  resumeActivityPayees: vi.fn(),
}));
vi.mock("../adapters/payees", () => ({
  ...payeeAdapters,
  listPayees: () => Promise.resolve([{ id: "p-cafe", name: "Corner Cafe", mergedIds: [] }]),
}));
const setActivityEvent = vi.hoisted(() => vi.fn());
const categoryAdapters = vi.hoisted(() => ({
  assignActivityCategory: vi.fn(),
  unassignActivityCategory: vi.fn(),
}));
vi.mock("../adapters/cash-activities", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../adapters/cash-activities")>()),
  ...categoryAdapters,
  setActivityEvent,
}));
// The picker loads its own data; its trigger and clear action are what the
// form wires up.
vi.mock("./quick-categorize-popover", () => ({
  QuickCategorizePopover: ({
    trigger,
    onClear,
    onSelect,
    onSavingChange,
    selectedCategoryId,
    scope,
  }: {
    trigger: ReactNode;
    onClear?: () => void;
    onSelect: (taxonomy: string, id: string) => void;
    onSavingChange?: (id: string | null) => void;
    selectedCategoryId: string | null;
    scope: string;
  }) => (
    <>
      {trigger}
      {selectedCategoryId && <span>{selectedCategoryId}</span>}
      {onSavingChange && (
        <button
          type="button"
          onClick={() => onSavingChange(scope === "saving" ? null : "cat_savings_emergency")}
        >
          {scope === "saving" ? "Use automatic classification" : "Count as savings"}
        </button>
      )}
      {scope === "income" && (
        <button type="button" onClick={() => onSelect("income_sources", "cat_income_cashback")}>
          Pick rewards
        </button>
      )}
      <button type="button" onClick={onClear}>
        Unpick
      </button>
    </>
  ),
}));
vi.mock("./event-dialog-provider", () => ({
  useEventDialog: () => ({ openEventDialog: vi.fn(), openEventTypeDialog: vi.fn() }),
}));

function wrapper({ children }: { children: ReactNode }) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>;
}

/** A charge made abroad: booked in USD on a card denominated in CAD. */
const foreignCharge = {
  id: "act-1",
  accountId: "card",
  activityType: "WITHDRAWAL",
  activityDate: "2026-07-13T12:00:00.000Z",
  amount: "9.59",
  currency: "USD",
  fxRate: "1.37",
  notes: "Sq *Morning Owl",
} as unknown as Activity;

describe("CashActivityForm currency", () => {
  it("directs split category changes to the explicit split editor", () => {
    render(
      <CashActivityForm
        open
        onOpenChange={vi.fn()}
        activity={{ ...foreignCharge, splits: [{ id: "split-1" } as never] }}
      />,
      { wrapper },
    );
    expect(
      screen.getByText(
        "Split allocations are protected. Edit or explicitly replace them in the split editor.",
      ),
    ).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Pick a category" })).not.toBeInTheDocument();
  });

  beforeEach(() => vi.clearAllMocks());

  it("keeps the neutral-transfer label for an existing transfer", () => {
    render(
      <CashActivityForm
        open
        onOpenChange={vi.fn()}
        activity={
          {
            ...foreignCharge,
            accountId: "chequing",
            activityType: "TRANSFER_IN",
            sourceGroupId: "linked-transfer",
            cashFlowBucket: "neutral",
          } as Activity
        }
      />,
      { wrapper },
    );
    expect(screen.getByText("Neutral transfer")).toBeInTheDocument();
  });

  it.each([null, "ADJUSTMENT", "BONUS"])(
    "labels an existing CREDIT/%s accurately and preserves its meaning on save",
    async (subtype) => {
      const user = userEvent.setup();
      render(
        <CashActivityForm
          open
          onOpenChange={vi.fn()}
          activity={
            {
              ...foreignCharge,
              accountId: "chequing",
              activityType: "CREDIT",
              subtype,
              cashFlowBucket: subtype === "BONUS" ? "income" : "neutral",
              metadata: { flow: { is_external: false } },
            } as Activity
          }
        />,
        { wrapper },
      );

      expect(screen.getByRole("combobox", { name: "Type" })).toHaveTextContent(
        subtype === "BONUS" ? "Cashback, rewards or bonus" : "Credit",
      );
      expect(screen.queryByText("Reimbursement / refund")).not.toBeInTheDocument();
      expect(screen.queryByText("Neutral transfer")).not.toBeInTheDocument();
      if (subtype !== "BONUS") expect(screen.getByText("Neutral")).toBeInTheDocument();

      await user.click(screen.getByRole("button", { name: /update/i }));
      await waitFor(() => expect(updateActivity).toHaveBeenCalled());
      expect(vi.mocked(updateActivity).mock.calls[0][0]).toMatchObject({
        activityType: "CREDIT",
        subtype,
        metadata: { flow: { is_external: false } },
      });
    },
  );

  /**
   * The currency used to be recomputed from the account on every save. Saving
   * an untouched foreign charge therefore rewrote it to the account's own
   * currency — the amount stayed 9.59 while its meaning changed from USD to
   * CAD, with nothing on screen to show it had happened.
   */
  it("keeps an existing activity's own currency when nothing was edited", async () => {
    const user = userEvent.setup();
    render(<CashActivityForm open onOpenChange={vi.fn()} activity={foreignCharge} />, { wrapper });

    await user.click(await screen.findByRole("button", { name: /update/i }));

    await waitFor(() => expect(updateActivity).toHaveBeenCalled());
    expect(vi.mocked(updateActivity).mock.calls[0][0]).toMatchObject({
      id: "act-1",
      currency: "USD",
    });
  });

  it.each([
    ["drops a note that repeats the description", undefined, ""],
    ["keeps it on a linked row", "pair", "CARD TESCO 3021"],
  ])("%s when saving", async (_, sourceGroupId, comment) => {
    const user = userEvent.setup();
    const text = "CARD TESCO 3021";
    render(
      <CashActivityForm
        open
        onOpenChange={vi.fn()}
        activity={{ ...foreignCharge, notes: text, description: text, sourceGroupId }}
      />,
      { wrapper },
    );

    await user.click(await screen.findByRole("button", { name: /update/i }));

    await waitFor(() => expect(updateActivity).toHaveBeenCalled());
    expect(vi.mocked(updateActivity).mock.calls[0][0]).toMatchObject({
      description: text,
      comment,
    });
  });

  it("carries the activity's FX rate through an untouched save", async () => {
    const user = userEvent.setup();
    render(<CashActivityForm open onOpenChange={vi.fn()} activity={foreignCharge} />, { wrapper });

    await user.click(await screen.findByRole("button", { name: /update/i }));

    await waitFor(() => expect(updateActivity).toHaveBeenCalled());
    expect(vi.mocked(updateActivity).mock.calls[0][0]).toMatchObject({ fxRate: 1.37 });
  });

  it("clears the FX rate when the activity currency changes", async () => {
    const user = userEvent.setup();
    render(
      <CashActivityForm
        open
        onOpenChange={vi.fn()}
        activity={{ ...foreignCharge, accountId: "euro" } as unknown as Activity}
      />,
      { wrapper },
    );

    await user.click(screen.getByTestId("advanced-options-button"));
    await user.click(screen.getByRole("button", { name: "CAD" }));
    await user.click(screen.getByRole("button", { name: /update/i }));

    await waitFor(() => expect(updateActivity).toHaveBeenCalled());
    expect(vi.mocked(updateActivity).mock.calls[0][0]).toMatchObject({
      accountId: "euro",
      currency: "CAD",
      fxRate: null,
    });
  });

  /**
   * An FX rate converts the activity's currency into the ACCOUNT's. Moving the
   * activity to an account with a different denomination leaves the rate
   * describing a pair that no longer exists — and the field is collapsed by
   * default, so a USD->CAD rate would be silently reread as USD->EUR.
   */
  it("clears the FX rate when the activity moves to a differently-denominated account", async () => {
    const user = userEvent.setup();
    render(<CashActivityForm open onOpenChange={vi.fn()} activity={foreignCharge} />, { wrapper });

    await chooseAccount(user, /Spending Euro/);
    await user.click(screen.getByRole("button", { name: /update/i }));

    await waitFor(() => expect(updateActivity).toHaveBeenCalled());
    expect(vi.mocked(updateActivity).mock.calls[0][0]).toMatchObject({
      accountId: "euro",
      currency: "USD",
      fxRate: null,
    });
  });

  /** The opposite case: same denomination, so the rate still describes the pair. */
  it("keeps the FX rate when the new account has the same currency", async () => {
    const user = userEvent.setup();
    render(<CashActivityForm open onOpenChange={vi.fn()} activity={foreignCharge} />, { wrapper });

    await chooseAccount(user, /WS Chequing/);
    await user.click(screen.getByRole("button", { name: /update/i }));

    await waitFor(() => expect(updateActivity).toHaveBeenCalled());
    expect(vi.mocked(updateActivity).mock.calls[0][0]).toMatchObject({
      accountId: "chequing",
      currency: "USD",
      fxRate: 1.37,
    });
  });

  /**
   * The rate only describes a conversion when one happened. Keeping a stale one
   * on a same-currency row would have the server multiply by it.
   */
  it("drops the FX rate when the activity is in the account's own currency", async () => {
    const user = userEvent.setup();
    render(
      <CashActivityForm
        open
        onOpenChange={vi.fn()}
        activity={{ ...foreignCharge, currency: "CAD" } as unknown as Activity}
      />,
      { wrapper },
    );

    await user.click(await screen.findByRole("button", { name: /update/i }));

    await waitFor(() => expect(updateActivity).toHaveBeenCalled());
    expect(vi.mocked(updateActivity).mock.calls[0][0]).toMatchObject({
      currency: "CAD",
      fxRate: null,
    });
  });
});

describe("CashActivityForm type change", () => {
  const typeChange = enSpending.cashForm.typeChange;
  const untracked = enSpending.cashForm.linkRow.untracked;

  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(findTransferMatchCandidates).mockResolvedValue([]);
  });

  async function chooseType(user: ReturnType<typeof userEvent.setup>, name: string) {
    await user.click(screen.getByRole("combobox", { name: "Type" }));
    await user.click(await screen.findByRole("option", { name }));
  }

  const cardCredit = {
    ...foreignCharge,
    activityType: "CREDIT",
    subtype: "REFUND",
    currency: "CAD",
    fxRate: null,
  } as unknown as Activity;

  it("reclassifies a refund in place without deleting its old category or rounding the credit", async () => {
    const user = userEvent.setup();
    render(
      <CashActivityForm
        open
        onOpenChange={vi.fn()}
        activity={{
          ...cardCredit,
          amount: "9.59000000000000001",
          categoryTaxonomyId: "spending_categories",
          categoryId: "cat_groceries",
        }}
      />,
      { wrapper },
    );
    await chooseType(user, "Cashback, rewards or bonus");
    expect(screen.getByText(typeChange.income)).toBeInTheDocument();
    expect(screen.getByText("Income Source")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Update" }));
    await waitFor(() => expect(updateActivity).toHaveBeenCalledOnce());
    expect(vi.mocked(updateActivity).mock.lastCall?.[0]).toMatchObject({
      id: "act-1",
      activityType: "CREDIT",
      subtype: "BONUS",
      amount: "9.59000000000000001",
    });
    expect(categoryAdapters.unassignActivityCategory).not.toHaveBeenCalled();
    expect(createActivity).not.toHaveBeenCalled();
  });

  it("keeps the original refund category if a reward selection is cancelled", async () => {
    const user = userEvent.setup();
    render(
      <CashActivityForm
        open
        onOpenChange={vi.fn()}
        activity={{
          ...cardCredit,
          categoryTaxonomyId: "spending_categories",
          categoryId: "cat_groceries",
        }}
      />,
      { wrapper },
    );
    await chooseType(user, "Cashback, rewards or bonus");
    await user.click(screen.getByRole("button", { name: "Pick rewards" }));
    await chooseType(user, "Refund");
    await user.click(screen.getByRole("button", { name: "Update" }));
    await waitFor(() => expect(updateActivity).toHaveBeenCalledOnce());
    expect(categoryAdapters.unassignActivityCategory).not.toHaveBeenCalled();
    expect(categoryAdapters.assignActivityCategory).not.toHaveBeenCalled();
  });

  it("lets a card's refund/credit become its payment, saying how it will count (#2740)", async () => {
    const user = userEvent.setup();
    render(
      <CashActivityForm
        open
        onOpenChange={vi.fn()}
        onLinkTransfer={vi.fn()}
        activity={cardCredit}
      />,
      { wrapper },
    );
    expect(screen.queryByRole("button", { name: /^Change to/ })).not.toBeInTheDocument();
    await user.click(screen.getByRole("combobox", { name: "Type" }));
    expect(screen.queryByRole("option", { name: "Deposit" })).not.toBeInTheDocument();
    await user.click(await screen.findByRole("option", { name: "Payment" }));

    expect(screen.getByText(typeChange.cardPayment)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: new RegExp(untracked) })).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Update" }));
    await waitFor(() => expect(updateActivity).toHaveBeenCalled());
    const update = vi.mocked(updateActivity).mock.lastCall?.[0];
    expect(update).toMatchObject({ id: "act-1", activityType: "TRANSFER_IN", subtype: null });
    // Its other side is not tracked until it is linked.
    expect(update?.metadata).toEqual({ flow: { is_external: true } });
  });

  it("edits a synced row as the type it shows, not its source type", async () => {
    const user = userEvent.setup();
    render(
      <CashActivityForm
        open
        onOpenChange={vi.fn()}
        activity={
          { ...cardCredit, subtype: undefined, activityTypeOverride: "TRANSFER_IN" } as Activity
        }
      />,
      { wrapper },
    );
    expect(screen.getByRole("combobox", { name: "Type" })).toHaveTextContent("Payment");
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();

    await user.type(screen.getByRole("textbox", { name: /notes/i }), " paid");
    await user.click(screen.getByRole("button", { name: "Update" }));
    await waitFor(() => expect(updateActivity).toHaveBeenCalled());
    expect(vi.mocked(updateActivity).mock.lastCall?.[0].activityType).toBe("TRANSFER_IN");
  });

  it("keeps a manual saving in the savings picker when changed to a one-sided transfer", async () => {
    const user = userEvent.setup();
    render(
      <CashActivityForm
        open
        onOpenChange={vi.fn()}
        activity={{
          ...foreignCharge,
          accountId: "chequing",
          currency: "CAD",
          status: ActivityStatus.POSTED,
          metadata: { manual_saving: true },
          cashFlowBucket: "saving",
          categoryTaxonomyId: "savings_categories",
          categoryId: "cat_savings_emergency",
        }}
      />,
      { wrapper },
    );
    await chooseType(user, "Transfer Out");
    expect(screen.getByText("Savings Category")).toBeInTheDocument();
    expect(screen.queryByText(typeChange.transferOut)).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Update" }));
    await waitFor(() => expect(updateActivity).toHaveBeenCalledOnce());
    expect(vi.mocked(updateActivity).mock.lastCall?.[0]).toMatchObject({
      activityType: "TRANSFER_OUT",
      metadata: { manual_saving: true, flow: { is_external: true } },
    });
    expect(categoryAdapters.unassignActivityCategory).not.toHaveBeenCalled();
  });

  it("says a bank's one-sided transfer still counts as spending until linked", async () => {
    const user = userEvent.setup();
    render(
      <CashActivityForm
        open
        onOpenChange={vi.fn()}
        activity={
          {
            ...foreignCharge,
            accountId: "chequing",
            currency: "CAD",
            fxRate: null,
          } as unknown as Activity
        }
      />,
      { wrapper },
    );
    await chooseType(user, "Transfer Out");
    expect(screen.getByText(typeChange.transferOut)).toBeInTheDocument();
    // Its category still counts, so it stays visible and editable.
    expect(screen.getByRole("button", { name: /category/i })).toBeInTheDocument();
  });

  it("links a card payment with the suggested side from the Paid from row", async () => {
    vi.mocked(findTransferMatchCandidates).mockResolvedValue([
      {
        activity: {
          id: "bank-withdrawal",
          accountId: "chequing",
          activityType: "WITHDRAWAL",
          activityDate: "2026-07-13T12:00:00.000Z",
          amount: "450",
          currency: "CAD",
        } as Activity,
        matchKind: "cash",
        confidence: "high",
        score: 100,
        reasons: [],
        warnings: [],
      },
    ]);
    const user = userEvent.setup();
    const onOpenChange = vi.fn();
    const onLinkTransfer = vi.fn();
    render(
      <CashActivityForm
        open
        onOpenChange={onOpenChange}
        onLinkTransfer={onLinkTransfer}
        activity={{ ...cardCredit, activityType: "TRANSFER_IN", subtype: undefined } as Activity}
      />,
      { wrapper },
    );
    expect(await screen.findByText(/Suggested: WS Chequing/)).toBeInTheDocument();
    expect(findTransferMatchCandidates).toHaveBeenCalledWith(
      expect.objectContaining({ activityId: "act-1", includeCashFlows: true }),
    );

    await user.click(screen.getByRole("button", { name: "Link" }));
    expect(onOpenChange).toHaveBeenCalledWith(false);
    expect(onLinkTransfer).toHaveBeenCalledWith("bank-withdrawal");
  });

  it("drops the suggestion once the chosen transfer needs saving first", async () => {
    vi.mocked(findTransferMatchCandidates).mockResolvedValue([
      {
        activity: {
          id: "bank-withdrawal",
          accountId: "chequing",
          activityType: "WITHDRAWAL",
          activityDate: "2026-07-13T12:00:00.000Z",
          amount: "450",
          currency: "CAD",
        } as Activity,
        matchKind: "cash",
        confidence: "high",
        score: 100,
        reasons: [],
        warnings: [],
      },
    ]);
    const user = userEvent.setup();
    render(
      <CashActivityForm
        open
        onOpenChange={vi.fn()}
        onLinkTransfer={vi.fn()}
        activity={cardCredit}
      />,
      { wrapper },
    );
    await chooseType(user, "Payment");
    expect(await screen.findByText(/Suggested: WS Chequing/)).toBeInTheDocument();

    await chooseType(user, "Cash Advance / Balance Transfer");
    expect(screen.getByText(enSpending.cashForm.linkRow.savesFirst)).toBeInTheDocument();
    expect(screen.queryByText(/Suggested:/)).not.toBeInTheDocument();
  });

  it("asks before leaving typed edits for the link sheet", async () => {
    const user = userEvent.setup();
    const onLinkTransfer = vi.fn();
    render(
      <CashActivityForm
        open
        onOpenChange={vi.fn()}
        onLinkTransfer={onLinkTransfer}
        activity={{ ...cardCredit, activityType: "TRANSFER_IN", subtype: undefined } as Activity}
      />,
      { wrapper },
    );
    await user.type(screen.getByRole("textbox", { name: /notes/i }), " paid");
    await user.click(screen.getByRole("button", { name: new RegExp(untracked) }));

    expect(await screen.findByRole("alertdialog")).toBeInTheDocument();
    expect(onLinkTransfer).not.toHaveBeenCalled();
  });

  it("saves a charge made a payment before linking where it was paid from", async () => {
    const user = userEvent.setup();
    const onOpenChange = vi.fn();
    const onLinkTransfer = vi.fn();
    render(
      <CashActivityForm
        open
        onOpenChange={onOpenChange}
        onLinkTransfer={onLinkTransfer}
        activity={{ ...foreignCharge, currency: "CAD", fxRate: null } as unknown as Activity}
      />,
      { wrapper },
    );
    await chooseType(user, "Payment");

    // The payment note already says the balance now goes down.
    expect(screen.getByText(typeChange.cardPayment)).toBeInTheDocument();
    expect(screen.getByText(enSpending.cashForm.linkRow.savesFirst)).toBeInTheDocument();
    // The saved charge would link as an outflow, so no suggestion is fetched for it.
    expect(findTransferMatchCandidates).not.toHaveBeenCalled();

    await user.click(screen.getByRole("button", { name: new RegExp(untracked) }));
    await waitFor(() => expect(onLinkTransfer).toHaveBeenCalled());
    expect(vi.mocked(updateActivity).mock.lastCall?.[0]).toMatchObject({
      id: "act-1",
      activityType: "TRANSFER_IN",
    });
    expect(onLinkTransfer).toHaveBeenCalledWith(
      undefined,
      expect.objectContaining({ id: "act-1", activityType: "TRANSFER_IN" }),
    );
    expect(onOpenChange).toHaveBeenCalledWith(false);
  });

  it("says a card's payment made a purchase adds to what is owed", async () => {
    const user = userEvent.setup();
    render(
      <CashActivityForm
        open
        onOpenChange={vi.fn()}
        activity={{ ...cardCredit, activityType: "TRANSFER_IN", subtype: undefined } as Activity}
      />,
      { wrapper },
    );
    await chooseType(user, "Purchase");

    expect(screen.getByText(`${typeChange.spending} ${typeChange.owesMore}`)).toBeInTheDocument();
  });

  it("lets a one-sided bank transfer become a withdrawal again", async () => {
    const user = userEvent.setup();
    render(
      <CashActivityForm
        open
        onOpenChange={vi.fn()}
        activity={
          {
            ...foreignCharge,
            accountId: "chequing",
            activityType: "TRANSFER_OUT",
            currency: "CAD",
            fxRate: null,
          } as unknown as Activity
        }
      />,
      { wrapper },
    );
    await chooseType(user, "Withdrawal");
    expect(screen.getByText(typeChange.spending)).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Update" }));
    await waitFor(() =>
      expect(updateActivity).toHaveBeenCalledWith(
        expect.objectContaining({ activityType: "WITHDRAWAL" }),
      ),
    );
  });

  it("keeps a saved transfer's external flag on an ordinary edit", async () => {
    const user = userEvent.setup();
    const metadata = { flow: { is_external: true }, transfer: { source: "wealthfolio" } };
    render(
      <CashActivityForm
        open
        onOpenChange={vi.fn()}
        activity={
          {
            ...foreignCharge,
            accountId: "chequing",
            activityType: "TRANSFER_OUT",
            currency: "CAD",
            fxRate: null,
            metadata,
          } as unknown as Activity
        }
      />,
      { wrapper },
    );
    await user.type(screen.getByRole("textbox", { name: /notes/i }), " rent");
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Update" }));
    await waitFor(() => expect(updateActivity).toHaveBeenCalled());
    expect(vi.mocked(updateActivity).mock.lastCall?.[0].metadata).toEqual(metadata);
  });
});

describe("CashActivityForm category display", () => {
  it.each([
    { parentName: "Food & Dining", name: "Groceries" },
    { parentName: "My food", name: "My groceries" },
  ])(
    "localizes only unchanged seed names ($name) and retains raw save inputs",
    async ({ parentName, name }) => {
      vi.clearAllMocks();
      const categories = [
        {
          id: "cat_food",
          taxonomyId: "spending_categories",
          name: parentName,
          parentId: null,
          color: "#123456",
        },
        {
          id: "cat_groceries",
          taxonomyId: "spending_categories",
          name,
          parentId: "cat_food",
          color: "#123456",
        },
      ];
      const original = structuredClone(categories);
      const data = { data: { categories } } as ReturnType<typeof useTaxonomy>;
      const empty = { data: null } as unknown as ReturnType<typeof useTaxonomy>;
      vi.mocked(useTaxonomy).mockImplementation((id) =>
        id === "spending_categories" ? data : empty,
      );
      const i18n = createInstance();
      await i18n.use(initReactI18next).init({
        lng: "zh",
        fallbackLng: "en",
        interpolation: { escapeValue: false },
        resources: {
          en: {
            activity: enActivity,
            common: enCommon,
            taxonomies: enCommonTaxonomies,
            spending: enSpending,
          },
          zh: { common: zhCommon, taxonomies: zhCommonTaxonomies, spending: zhSpending },
        },
      });
      const activity = {
        ...foreignCharge,
        categoryTaxonomyId: "spending_categories",
        categoryId: "cat_groceries",
        categoryAssignmentId: "assignment-1",
      };
      const user = userEvent.setup();
      const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
      render(
        <QueryClientProvider client={client}>
          <I18nextProvider i18n={i18n}>
            <CashActivityForm open onOpenChange={vi.fn()} activity={activity} />
          </I18nextProvider>
        </QueryClientProvider>,
      );
      const displayParent =
        parentName === "Food & Dining"
          ? zhCommonTaxonomies.categoryNames.spending_categories.cat_food
          : parentName;
      const displayName =
        name === "Groceries"
          ? zhCommonTaxonomies.categoryNames.spending_categories.cat_groceries
          : name;
      expect(screen.getByText(`${displayParent} / ${displayName}`)).toBeInTheDocument();
      expect(
        screen.getByRole("button", {
          name: i18n.t("spending:transactions.changeCategory", { name: displayName }),
        }),
      ).toBeInTheDocument();
      await act(() => i18n.changeLanguage("en"));
      expect(screen.getByText(`${parentName} / ${name}`)).toBeInTheDocument();
      await user.click(screen.getByRole("button", { name: /update/i }));
      await waitFor(() => expect(updateActivity).toHaveBeenCalled());
      expect(vi.mocked(updateActivity).mock.lastCall?.[0]).toMatchObject({
        id: activity.id,
        amount: 9.59,
        currency: "USD",
        fxRate: 1.37,
      });
      expect(categories).toEqual(original);
      vi.mocked(useTaxonomy).mockReturnValue(empty);
    },
  );
});

vi.mock("@/features/spending/components/activity-split-review-provider", () => ({
  useActivitySplitReview: () => async (updates: unknown[]) => updates,
  isActivityEditCancelled: () => false,
}));

describe("CashActivityForm default account", () => {
  it("starts a new transaction on the given account, not the first", () => {
    const { rerender } = render(
      <CashActivityForm open={false} onOpenChange={vi.fn()} defaultAccountId="chequing" />,
      { wrapper },
    );
    rerender(<CashActivityForm open onOpenChange={vi.fn()} defaultAccountId="chequing" />);

    expect(screen.getByRole("combobox", { name: "Account" })).toHaveTextContent("WS Chequing");
  });
});

describe("CashActivityForm direct entry", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(createActivity).mockResolvedValue({ id: "quick-created" } as Activity);
  });

  it("keeps one new card reward when assigning its category fails", async () => {
    vi.spyOn(toast, "error");
    categoryAdapters.assignActivityCategory.mockRejectedValueOnce(new Error("unknown category"));
    const user = userEvent.setup();
    const onOpenChange = vi.fn();
    const onSaved = vi.fn();
    render(
      <CashActivityForm
        open
        onOpenChange={onOpenChange}
        onSaved={onSaved}
        defaultAccountId="card"
      />,
      { wrapper },
    );
    await user.click(screen.getByRole("combobox", { name: "Type" }));
    await user.click(await screen.findByRole("option", { name: "Cashback, rewards or bonus" }));
    await user.type(screen.getByLabelText("Amount"), "12.50");
    await user.click(screen.getByRole("button", { name: "Pick rewards" }));
    await user.click(screen.getByRole("button", { name: "Create" }));
    await waitFor(() => expect(onOpenChange).toHaveBeenCalledWith(false));
    expect(toast.error).toHaveBeenCalledWith(enSpending.cashForm.categoryNotSaved);
    expect(onSaved).toHaveBeenCalledWith("quick-created", { category: undefined, payee: false });
    await waitFor(() =>
      expect(createActivity).toHaveBeenCalledExactlyOnceWith(
        expect.objectContaining({
          accountId: "card",
          activityType: "CREDIT",
          subtype: "BONUS",
          amount: 12.5,
        }),
      ),
    );
  });

  it("requires an explicit expense account and places the amount first", async () => {
    const user = userEvent.setup();
    render(<CashActivityForm open onOpenChange={vi.fn()} intent="expense" />, { wrapper });
    const account = screen.getByRole("combobox", { name: "Account" });
    expect(account).toHaveTextContent("Select an account");
    expect(screen.queryByRole("combobox", { name: "Type" })).not.toBeInTheDocument();
    const amount = screen.getByRole("textbox", { name: "Amount" });
    expect(amount.compareDocumentPosition(account) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Create" }));
    expect(await screen.findByText("Please select an account.")).toBeVisible();
    expect(createActivity).not.toHaveBeenCalled();
    await chooseAccount(user, /WS Visa Infinite/);
    await user.clear(amount);
    await user.type(amount, "12.50");
    await user.click(screen.getByRole("button", { name: "Create" }));
    await waitFor(() =>
      expect(createActivity).toHaveBeenCalledWith(
        expect.objectContaining({
          accountId: "card",
          activityType: "WITHDRAWAL",
          amount: 12.5,
          currency: "CAD",
        }),
      ),
    );
  });

  it("asks before discarding a changed type on an existing transaction", async () => {
    const user = userEvent.setup();
    const onOpenChange = vi.fn();
    render(<CashActivityForm open onOpenChange={onOpenChange} activity={foreignCharge} />, {
      wrapper,
    });
    await user.click(screen.getByRole("combobox", { name: "Type" }));
    const options = await screen.findAllByRole("option");
    const other = options.find((option) => option.getAttribute("aria-selected") !== "true");
    await user.click(other!);

    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(await screen.findByRole("alertdialog")).toBeInTheDocument();
    expect(onOpenChange).not.toHaveBeenCalledWith(false);
  });

  it("reopens on the form, not on the screen it was closed on", async () => {
    const user = userEvent.setup();
    platform.isMobile = true;
    const innerWidth = window.innerWidth;
    Object.defineProperty(window, "innerWidth", { value: 390, configurable: true });
    try {
      const { rerender } = render(
        <CashActivityForm open onOpenChange={vi.fn()} activity={foreignCharge} />,
        { wrapper },
      );
      // Matched loosely: the label may still be its key while translations load.
      await user.click(await screen.findByRole("button", { name: /advanced/i }));
      expect(await screen.findByRole("dialog", { name: /advanced/i })).toBeInTheDocument();

      rerender(<CashActivityForm open={false} onOpenChange={vi.fn()} activity={foreignCharge} />);
      rerender(<CashActivityForm open onOpenChange={vi.fn()} activity={foreignCharge} />);
      await screen.findByRole("dialog", { name: /edit/i });
      expect(screen.queryByRole("dialog", { name: /advanced/i })).not.toBeInTheDocument();
    } finally {
      platform.isMobile = false;
      Object.defineProperty(window, "innerWidth", { value: innerWidth, configurable: true });
    }
  });

  describe("amount caret on a phone", () => {
    const innerWidth = window.innerWidth;
    beforeEach(() => {
      platform.isMobile = true;
      Object.defineProperty(window, "innerWidth", { value: 390, configurable: true });
    });
    afterEach(() => {
      platform.isMobile = false;
      platform.isIOS = false;
      Object.defineProperty(window, "innerWidth", { value: innerWidth, configurable: true });
    });

    it("opens a new entry on the amount, using the real caret", async () => {
      const { container } = render(
        <CashActivityForm open onOpenChange={vi.fn()} intent="expense" />,
        { wrapper },
      );
      const amount = await screen.findByRole("textbox", { name: "Amount" });
      await waitFor(() => expect(amount).toHaveFocus());
      expect(amount).toHaveAttribute("placeholder", "");
      expect(container.ownerDocument.querySelector("[data-amount-caret]")).toBeNull();
    });

    it("draws a caret on iOS until the amount is tapped", async () => {
      platform.isIOS = true;
      const user = userEvent.setup();
      render(<CashActivityForm open onOpenChange={vi.fn()} intent="expense" />, { wrapper });
      const amount = await screen.findByRole("textbox", { name: "Amount" });
      await waitFor(() => expect(document.querySelector("[data-amount-caret]")).not.toBeNull());
      await user.click(amount);
      expect(document.querySelector("[data-amount-caret]")).toBeNull();
    });

    it("drops the iOS caret once another field takes focus", async () => {
      platform.isIOS = true;
      const user = userEvent.setup();
      render(<CashActivityForm open onOpenChange={vi.fn()} intent="expense" />, { wrapper });
      const amount = await screen.findByRole("textbox", { name: "Amount" });
      await user.click(amount);
      await user.click(screen.getByRole("textbox", { name: /notes/i }));
      expect(amount).not.toHaveFocus();
      expect(document.querySelector("[data-amount-caret]")).toBeNull();
    });

    it("focuses the amount on moving on from the type step", async () => {
      const user = userEvent.setup();
      render(<CashActivityForm open onOpenChange={vi.fn()} />, { wrapper });
      expect(screen.queryByRole("textbox", { name: "Amount" })).not.toBeInTheDocument();
      await chooseAccount(user, /WS Visa Infinite/);
      await user.click(screen.getAllByRole("radio")[0]);
      await user.click(screen.getByRole("button", { name: "Next" }));
      const amount = await screen.findByRole("textbox", { name: "Amount" });
      await waitFor(() => expect(amount).toHaveFocus());
    });
  });

  describe("Escape on a phone's steps", () => {
    const innerWidth = window.innerWidth;
    beforeEach(() => {
      platform.isMobile = true;
      Object.defineProperty(window, "innerWidth", { value: 390, configurable: true });
    });
    afterEach(() => {
      platform.isMobile = false;
      Object.defineProperty(window, "innerWidth", { value: innerWidth, configurable: true });
    });

    it("goes back from the details step to the type step, keeping the sheet open", async () => {
      const user = userEvent.setup();
      const onOpenChange = vi.fn();
      render(<CashActivityForm open onOpenChange={onOpenChange} />, { wrapper });
      await chooseAccount(user, /WS Visa Infinite/);
      await user.click(screen.getAllByRole("radio")[0]);
      await user.click(screen.getByRole("button", { name: "Next" }));
      const amount = await screen.findByRole("textbox", { name: "Amount" });
      await waitFor(() => expect(amount).toHaveFocus());

      await user.keyboard("{Escape}");
      expect(await screen.findByRole("button", { name: "Next" })).toBeInTheDocument();
      expect(screen.queryByRole("textbox", { name: "Amount" })).not.toBeInTheDocument();
      expect(onOpenChange).not.toHaveBeenCalled();
    });

    it("closes the sheet from the type step", async () => {
      const user = userEvent.setup();
      const onOpenChange = vi.fn();
      render(<CashActivityForm open onOpenChange={onOpenChange} />, { wrapper });
      await user.click(screen.getAllByRole("radio")[0]);

      await user.keyboard("{Escape}");
      await waitFor(() => expect(onOpenChange).toHaveBeenCalledWith(false));
    });
  });

  it("still asks before discarding after a save fails", async () => {
    const user = userEvent.setup();
    vi.mocked(createActivity).mockRejectedValue(new Error("offline"));
    const onOpenChange = vi.fn();
    render(<CashActivityForm open onOpenChange={onOpenChange} intent="expense" />, { wrapper });
    await chooseAccount(user, /WS Visa Infinite/);
    const amount = screen.getByRole("textbox", { name: "Amount" });
    await user.clear(amount);
    await user.type(amount, "12.50");
    await user.click(screen.getByRole("button", { name: "Create" }));
    await waitFor(() => expect(createActivity).toHaveBeenCalled());

    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(await screen.findByRole("alertdialog")).toBeInTheDocument();
    expect(onOpenChange).not.toHaveBeenCalledWith(false);
  });

  it("records income only in an eligible bank account", async () => {
    const user = userEvent.setup();
    render(<CashActivityForm open onOpenChange={vi.fn()} intent="income" />, { wrapper });
    await user.click(screen.getByRole("combobox", { name: "Account" }));
    expect(screen.queryByRole("option", { name: /WS Visa/ })).not.toBeInTheDocument();
    await user.click(await screen.findByRole("option", { name: /WS Chequing/ }));
    await user.type(screen.getByRole("textbox", { name: "Amount" }), "12.50");
    await user.click(screen.getByRole("button", { name: "Create" }));
    await waitFor(() =>
      expect(createActivity).toHaveBeenCalledWith(
        expect.objectContaining({
          accountId: "chequing",
          activityType: "DEPOSIT",
          currency: "CAD",
        }),
      ),
    );
  });

  it("keeps an existing transaction's type when an intent is also supplied", () => {
    render(
      <CashActivityForm open onOpenChange={vi.fn()} intent="income" activity={foreignCharge} />,
      { wrapper },
    );
    expect(screen.getByRole("combobox", { name: "Type" })).toHaveTextContent("Purchase");
    expect(screen.getByRole("combobox", { name: "Account" })).toHaveTextContent("WS Visa Infinite");
  });
});

describe("CashActivityForm payee", () => {
  const charge = {
    ...foreignCharge,
    currency: "CAD",
    description: "SQ *CORNER 3021",
    cashFlowBucket: "spending",
    payee: { id: "p-cafe", name: "Corner Cafe" },
  } as unknown as Activity;

  beforeEach(() => {
    vi.clearAllMocks();
    vi.spyOn(toast, "error");
    vi.mocked(updateActivity).mockResolvedValue({ id: "act-1" } as Activity);
    vi.mocked(createActivity).mockResolvedValue({ id: "new-1" } as Activity);
    payeeAdapters.createPayee.mockResolvedValue({ id: "p-new", name: "New Cafe" });
  });

  function renderPayeeForm(activity?: Activity) {
    const onOpenChange = vi.fn();
    const onSaved = vi.fn();
    render(
      <CashActivityForm
        open
        onOpenChange={onOpenChange}
        onSaved={onSaved}
        activity={activity}
        intent={activity ? undefined : "expense"}
      />,
      { wrapper },
    );
    return { onOpenChange, onSaved, user: userEvent.setup() };
  }
  const openPayees = async (user: ReturnType<typeof userEvent.setup>) => {
    await user.click(screen.getByText("Payee").parentElement!.querySelector("button")!);
    return screen.findByPlaceholderText("Search or add a payee");
  };
  const save = (user: ReturnType<typeof userEvent.setup>) =>
    user.click(screen.getByRole("button", { name: /^(Update|Create)$/ }));

  it("keeps the new expense and its payee when the event tag fails", async () => {
    vi.spyOn(toast, "warning");
    vi.spyOn(toast, "success");
    setActivityEvent.mockRejectedValueOnce(new Error("Event removed"));
    const { onOpenChange, onSaved, user } = renderPayeeForm();
    await chooseAccount(user, /WS Chequing/);
    await user.type(screen.getByLabelText("Amount"), "12");
    await openPayees(user);
    await user.click(await screen.findByText("Corner Cafe"));
    await user.click(screen.getByRole("button", { name: "Tag an event" }));
    await user.click(await screen.findByText("Weekend trip"));
    await save(user);
    await waitFor(() => expect(setActivityEvent).toHaveBeenCalledExactlyOnceWith("new-1", "trip"));
    await waitFor(() => expect(onOpenChange).toHaveBeenCalledWith(false));
    expect(createActivity).toHaveBeenCalledOnce();
    expect(payeeAdapters.setActivityPayees).toHaveBeenCalledExactlyOnceWith(
      ["new-1"],
      "p-cafe",
      true,
    );
    expect(onSaved).toHaveBeenCalledExactlyOnceWith("new-1", { category: undefined, payee: true });
    expect(toast.warning).toHaveBeenCalledExactlyOnceWith(enSpending.cashForm.expenseAdded, {
      description: enCommon.notifications.failed_to_set_event,
    });
    expect(toast.error).not.toHaveBeenCalled();
    expect(toast.success).not.toHaveBeenCalled();
  });

  it("keeps an edit open when the event tag fails and lets the user retry", async () => {
    setActivityEvent.mockRejectedValueOnce(new Error("Event removed"));
    const { onOpenChange, onSaved, user } = renderPayeeForm(charge);
    await user.click(screen.getByRole("button", { name: "Tag an event" }));
    await user.click(await screen.findByText("Weekend trip"));
    await save(user);
    await waitFor(() => expect(toast.error).toHaveBeenCalledOnce());
    expect(onOpenChange).not.toHaveBeenCalledWith(false);
    expect(onSaved).not.toHaveBeenCalled();
    await save(user);
    await waitFor(() => expect(onOpenChange).toHaveBeenCalledWith(false));
    expect(setActivityEvent).toHaveBeenNthCalledWith(2, "act-1", "trip");
    expect(onSaved).toHaveBeenCalledOnce();
    expect(createActivity).not.toHaveBeenCalled();
  });

  it("sends automatic classification on retry after saving the activity but not its category", async () => {
    categoryAdapters.assignActivityCategory.mockRejectedValueOnce(new Error("Category removed"));
    const { user, onOpenChange } = renderPayeeForm({
      ...charge,
      accountId: "chequing",
      status: ActivityStatus.POSTED,
    });
    await user.click(screen.getByText("Count as savings"));
    await save(user);
    await waitFor(() => expect(toast.error).toHaveBeenCalledOnce());
    expect(vi.mocked(updateActivity).mock.lastCall?.[0].metadata).toMatchObject({
      manual_saving: true,
    });
    await user.click(screen.getByText("Use automatic classification"));
    await save(user);
    await waitFor(() => expect(onOpenChange).toHaveBeenCalledWith(false));
    expect(vi.mocked(updateActivity).mock.lastCall?.[0].metadata).toMatchObject({
      manual_saving: false,
    });
  });

  it("shows the restored expense category and lets a retry undo a category change", async () => {
    setActivityEvent.mockRejectedValueOnce(new Error("Tag unavailable"));
    const { user, onOpenChange } = renderPayeeForm({
      ...charge,
      accountId: "chequing",
      status: ActivityStatus.POSTED,
      cashFlowBucket: "saving",
      metadata: { manual_saving: true },
      categoryTaxonomyId: "savings_categories",
      categoryId: "cat_savings_emergency",
      assignments: [{ taxonomyId: "spending_categories", categoryId: "cat_groceries" }],
    } as Activity);
    await user.click(screen.getByText("Use automatic classification"));
    expect(screen.getByText("cat_groceries")).toBeInTheDocument();
    await user.click(screen.getByText("Count as savings"));
    await user.click(screen.getByText("Unpick"));
    await user.click(screen.getByRole("button", { name: "Tag an event" }));
    await user.click(await screen.findByText("Weekend trip"));
    await save(user);
    await waitFor(() => expect(toast.error).toHaveBeenCalledOnce());
    expect(categoryAdapters.unassignActivityCategory).toHaveBeenCalledWith(
      "act-1",
      "savings_categories",
    );
    await user.click(screen.getByText("Use automatic classification"));
    await user.click(screen.getByText("Count as savings"));
    await save(user);
    await waitFor(() => expect(onOpenChange).toHaveBeenCalledWith(false));
    expect(categoryAdapters.assignActivityCategory).toHaveBeenCalledWith(
      "act-1",
      "savings_categories",
      "cat_savings_emergency",
    );
  });

  it("leaves the payee alone when something else is edited", async () => {
    const { onOpenChange, onSaved, user } = renderPayeeForm(charge);
    expect(await screen.findByText("Corner Cafe")).toBeInTheDocument();
    await user.type(screen.getByRole("textbox", { name: /description/i }), " edited");
    await save(user);
    await waitFor(() => expect(onOpenChange).toHaveBeenCalledWith(false));
    expect(onSaved).toHaveBeenCalledWith("act-1", { category: undefined, payee: false });
    expect(payeeAdapters.setActivityPayees).not.toHaveBeenCalled();
    expect(payeeAdapters.resumeActivityPayees).not.toHaveBeenCalled();
  });

  it("saves the description, then a payee it adds", async () => {
    const { onOpenChange, onSaved, user } = renderPayeeForm(charge);
    await user.type(screen.getByRole("textbox", { name: /description/i }), " edited");
    await user.type(await openPayees(user), "New Cafe");
    await user.click(await screen.findByText('Add "New Cafe"'));
    expect(payeeAdapters.createPayee).not.toHaveBeenCalled();
    await save(user);
    await waitFor(() => expect(onOpenChange).toHaveBeenCalledWith(false));

    expect(updateActivity).toHaveBeenCalledExactlyOnceWith(
      expect.objectContaining({ description: "SQ *CORNER 3021 edited" }),
    );
    expect(onSaved).toHaveBeenCalledWith("act-1", { category: undefined, payee: true });
    expect(payeeAdapters.createPayee).toHaveBeenCalledExactlyOnceWith({ name: "New Cafe" });
    expect(payeeAdapters.setActivityPayees).toHaveBeenCalledExactlyOnceWith(
      ["act-1"],
      "p-new",
      true,
    );
    expect(vi.mocked(updateActivity).mock.invocationCallOrder[0]).toBeLessThan(
      payeeAdapters.createPayee.mock.invocationCallOrder[0],
    );
  });

  it("leaves a category the user cleared in the same edit to them", async () => {
    const { user, onOpenChange } = renderPayeeForm({
      ...charge,
      categoryTaxonomyId: "spending_categories",
      categoryId: "cat_groceries",
    } as unknown as Activity);
    await user.click(screen.getByRole("button", { name: "Unpick" }));
    await user.type(await openPayees(user), "New Cafe");
    await user.click(await screen.findByText('Add "New Cafe"'));
    await save(user);
    await waitFor(() => expect(onOpenChange).toHaveBeenCalledWith(false));

    expect(categoryAdapters.unassignActivityCategory).toHaveBeenCalledExactlyOnceWith(
      "act-1",
      "spending_categories",
    );
    // The payee's rules don't fill the category back in.
    expect(payeeAdapters.setActivityPayees).toHaveBeenCalledExactlyOnceWith(
      ["act-1"],
      "p-new",
      false,
    );
  });

  it("clears the payee, or resets one set by hand to automatic", async () => {
    const { user, onOpenChange } = renderPayeeForm({ ...charge, payeeByHand: true } as Activity);
    await openPayees(user);
    await user.click(await screen.findByText("No payee"));
    await openPayees(user);
    await user.click(await screen.findByText("Reset to automatic"));
    expect(screen.getByText("Select a payee")).toBeInTheDocument();
    await save(user);
    await waitFor(() => expect(onOpenChange).toHaveBeenCalledWith(false));
    expect(payeeAdapters.resumeActivityPayees).toHaveBeenCalledExactlyOnceWith(["act-1"]);
    expect(payeeAdapters.setActivityPayees).not.toHaveBeenCalled();
  });

  it("offers no reset while untouched, and the name its bank text gives", async () => {
    const { user } = renderPayeeForm({
      ...charge,
      payee: null,
      suggestedPayeeName: "Corner",
    } as unknown as Activity);
    await openPayees(user);
    expect(screen.queryByText("Reset to automatic")).not.toBeInTheDocument();
    await user.click(await screen.findByText('Add "Corner"'));
    expect(screen.getByText("Corner")).toBeInTheDocument();
  });

  it("drops an unsaved choice on an automatic payee, and saves the rest", async () => {
    const { onOpenChange, user } = renderPayeeForm(charge);
    await openPayees(user);
    await user.click(await screen.findByText("No payee"));
    await openPayees(user);
    await user.click(await screen.findByText("Reset to automatic"));
    expect(await screen.findByText("Corner Cafe")).toBeInTheDocument();
    await user.type(screen.getByRole("textbox", { name: /description/i }), " edited");
    await save(user);
    await waitFor(() => expect(onOpenChange).toHaveBeenCalledWith(false));
    expect(payeeAdapters.setActivityPayees).not.toHaveBeenCalled();
    expect(payeeAdapters.resumeActivityPayees).not.toHaveBeenCalled();
  });

  it("asks before dropping a changed payee", async () => {
    const { onOpenChange, user } = renderPayeeForm(charge);
    await openPayees(user);
    await user.click(await screen.findByText("No payee"));
    await user.keyboard("{Escape}");
    expect(onOpenChange).not.toHaveBeenCalledWith(false);
    expect(await screen.findByRole("alertdialog")).toBeInTheDocument();
  });

  it("has no payee on a transfer between the user's accounts", () => {
    renderPayeeForm({
      ...charge,
      accountId: "chequing",
      activityType: "TRANSFER_IN",
      sourceGroupId: "pair",
      cashFlowBucket: "neutral",
    } as Activity);
    expect(screen.queryByText("Payee")).not.toBeInTheDocument();
  });

  it("sets a new transaction's payee after creating it", async () => {
    const { onOpenChange, user } = renderPayeeForm();
    await openPayees(user);
    expect(screen.queryByText("No payee")).not.toBeInTheDocument();
    expect(screen.queryByText("Reset to automatic")).not.toBeInTheDocument();
    await user.click(await screen.findByText("Corner Cafe"));
    await chooseAccount(user, /WS Chequing/);
    await user.type(screen.getByLabelText("Amount"), "12");
    await save(user);
    await waitFor(() => expect(onOpenChange).toHaveBeenCalledWith(false));
    expect(payeeAdapters.setActivityPayees).toHaveBeenCalledExactlyOnceWith(
      ["new-1"],
      "p-cafe",
      true,
    );
  });

  it("does not offer to create a transaction again when only its payee failed", async () => {
    payeeAdapters.setActivityPayees.mockRejectedValueOnce(new Error("Payee no longer exists"));
    const { onOpenChange, onSaved, user } = renderPayeeForm();
    await openPayees(user);
    await user.click(await screen.findByText("Corner Cafe"));
    await chooseAccount(user, /WS Chequing/);
    await user.type(screen.getByLabelText("Amount"), "12");
    await save(user);
    await waitFor(() => expect(onOpenChange).toHaveBeenCalledWith(false));
    expect(createActivity).toHaveBeenCalledOnce();
    expect(onSaved).toHaveBeenCalledWith("new-1", { category: undefined, payee: false });
    expect(toast.error).toHaveBeenCalledExactlyOnceWith(
      "Couldn't update the payee. Please try again.",
    );
  });

  it("stays open when an edited transaction's payee failed", async () => {
    payeeAdapters.setActivityPayees.mockRejectedValueOnce(new Error("Payee no longer exists"));
    const { onOpenChange, onSaved, user } = renderPayeeForm(charge);
    await openPayees(user);
    await user.click(await screen.findByText("No payee"));
    await save(user);
    await waitFor(() => expect(toast.error).toHaveBeenCalledOnce());
    expect(onOpenChange).not.toHaveBeenCalledWith(false);
    expect(onSaved).not.toHaveBeenCalled();
  });

  it.each([
    {
      action: "restores the original event",
      original: "vacation",
      choice: "Vacation",
      writes: ["trip", "vacation"],
    },
    {
      action: "clears the newly saved event",
      original: null,
      choice: "Clear event",
      writes: ["trip", null],
    },
    {
      action: "keeps the saved event without rewriting it",
      original: null,
      choice: null,
      writes: ["trip"],
    },
  ])("$action when retrying a failed payee edit", async ({ original, choice, writes }) => {
    payeeAdapters.setActivityPayees.mockRejectedValueOnce(new Error("Payee update failed"));
    const { onOpenChange, onSaved, user } = renderPayeeForm({ ...charge, eventId: original });
    await user.click(
      screen.getByRole("button", { name: original ? "Change event (Vacation)" : "Tag an event" }),
    );
    await user.click(await screen.findByText("Weekend trip"));
    await openPayees(user);
    await user.click(await screen.findByText("No payee"));
    await save(user);
    await waitFor(() => expect(toast.error).toHaveBeenCalledOnce());
    expect(setActivityEvent).toHaveBeenCalledExactlyOnceWith("act-1", "trip");
    expect(onOpenChange).not.toHaveBeenCalledWith(false);

    if (choice) {
      await user.click(screen.getByRole("button", { name: "Change event (Weekend trip)" }));
      await user.click(await screen.findByText(choice));
    }
    await save(user);
    await waitFor(() => expect(onOpenChange).toHaveBeenCalledWith(false));
    expect(setActivityEvent.mock.calls).toEqual(writes.map((id) => ["act-1", id]));
    expect(payeeAdapters.setActivityPayees).toHaveBeenCalledTimes(2);
    expect(onSaved).toHaveBeenCalledOnce();
    expect(createActivity).not.toHaveBeenCalled();
  });
});

describe("CashActivityForm review and amount direction", () => {
  beforeEach(() => vi.clearAllMocks());

  const chequingCharge = {
    ...foreignCharge,
    accountId: "chequing",
    currency: "CAD",
    fxRate: null,
    amount: "12.5",
  } as unknown as Activity;

  it("says a transaction needs review, and saving it clears the flag", async () => {
    const user = userEvent.setup();
    render(
      <CashActivityForm
        open
        onOpenChange={vi.fn()}
        activity={{ ...chequingCharge, needsReview: true, status: "POSTED" } as Activity}
      />,
      { wrapper },
    );

    expect(await screen.findByText("Needs review")).toBeInTheDocument();
    expect(
      screen.getByText("Check that the details are correct. Saving marks it as reviewed."),
    ).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: /update/i }));

    await waitFor(() => expect(updateActivity).toHaveBeenCalled());
    expect(vi.mocked(updateActivity).mock.lastCall?.[0]).toMatchObject({ needsReview: false });
  });

  it("leaves a draft in review when it is saved", async () => {
    const user = userEvent.setup();
    render(
      <CashActivityForm
        open
        onOpenChange={vi.fn()}
        activity={{ ...chequingCharge, needsReview: true, status: "DRAFT" } as Activity}
      />,
      { wrapper },
    );

    expect(
      await screen.findByText(
        "Check that the details are correct. Approve it from the list to post it.",
      ),
    ).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: /update/i }));

    await waitFor(() => expect(updateActivity).toHaveBeenCalled());
    expect(vi.mocked(updateActivity).mock.lastCall?.[0]).not.toHaveProperty("needsReview");
  });

  // An import or sync keeps a transaction it got no amount for as a draft.
  // Saving it must not write a 0 nobody typed, which Approve would then post.
  it("asks for the amount of a draft that has none, instead of saving 0", async () => {
    const user = userEvent.setup();
    render(
      <CashActivityForm
        open
        onOpenChange={vi.fn()}
        activity={
          { ...chequingCharge, amount: null, needsReview: true, status: "DRAFT" } as Activity
        }
      />,
      { wrapper },
    );

    await user.click(await screen.findByRole("button", { name: /update/i }));

    expect(await screen.findByText("Amount is required.")).toBeInTheDocument();
    expect(updateActivity).not.toHaveBeenCalled();
  });

  // An empty field is not a 0: clearing one asks for an amount too.
  it("asks for an amount once it is cleared, and still takes a typed 0", async () => {
    const user = userEvent.setup();
    render(<CashActivityForm open onOpenChange={vi.fn()} activity={chequingCharge} />, {
      wrapper,
    });
    const amount = await screen.findByRole("textbox", { name: "Amount" });

    await user.clear(amount);
    await user.click(screen.getByRole("button", { name: /update/i }));
    expect(await screen.findByText("Amount is required.")).toBeInTheDocument();
    expect(updateActivity).not.toHaveBeenCalled();

    await user.type(amount, "0");
    await user.click(screen.getByRole("button", { name: /update/i }));
    await waitFor(() => expect(updateActivity).toHaveBeenCalled());
    expect(vi.mocked(updateActivity).mock.lastCall?.[0]).toMatchObject({ amount: 0 });
  });

  it("shows no notice and leaves the flag alone for a reviewed transaction", async () => {
    const user = userEvent.setup();
    render(<CashActivityForm open onOpenChange={vi.fn()} activity={chequingCharge} />, {
      wrapper,
    });

    await user.click(await screen.findByRole("button", { name: /update/i }));

    await waitFor(() => expect(updateActivity).toHaveBeenCalled());
    expect(screen.queryByText("Needs review")).not.toBeInTheDocument();
    expect(vi.mocked(updateActivity).mock.lastCall?.[0]).not.toHaveProperty("needsReview");
  });

  it.each([
    [
      "a withdrawal",
      "chequing",
      "WITHDRAWAL",
      "−",
      "text-foreground",
      "Money paid from WS Chequing",
    ],
    ["a deposit", "chequing", "DEPOSIT", "+", "text-success", "Money received in WS Chequing"],
    [
      "a card charge",
      "card",
      "WITHDRAWAL",
      "−",
      "text-foreground",
      "Adds to what you owe on WS Visa Infinite",
    ],
    // A synced card can carry a tax charge, which the form keeps as its type.
    [
      "a card tax charge",
      "card",
      "TAX",
      "−",
      "text-foreground",
      "Adds to what you owe on WS Visa Infinite",
    ],
    [
      "a card payment",
      "card",
      "DEPOSIT",
      "+",
      "text-success",
      "Lowers what you owe on WS Visa Infinite",
    ],
  ])(
    "signs %s's amount and says which way it goes",
    async (_, accountId, activityType, sign, color, direction) => {
      render(
        <CashActivityForm
          open
          onOpenChange={vi.fn()}
          activity={{ ...chequingCharge, accountId, activityType } as Activity}
        />,
        { wrapper },
      );

      const amount = await screen.findByRole("textbox", { name: "Amount" });
      expect(amount).toHaveValue(`${sign}12.5`);
      expect(amount).toHaveClass(color);
      expect(amount).toHaveAccessibleDescription(direction);
    },
  );

  it("changes the sign when the type changes", async () => {
    const user = userEvent.setup();
    render(<CashActivityForm open onOpenChange={vi.fn()} activity={chequingCharge} />, {
      wrapper,
    });
    const amount = await screen.findByRole("textbox", { name: "Amount" });
    expect(amount).toHaveValue("−12.5");

    await user.click(screen.getByRole("combobox", { name: "Type" }));
    await user.click(await screen.findByRole("option", { name: /^Deposit/ }));

    expect(amount).toHaveValue("+12.5");
    expect(amount).toHaveAccessibleDescription("Money received in WS Chequing");
  });

  describe("on a phone", () => {
    const innerWidth = window.innerWidth;
    beforeEach(() => {
      platform.isMobile = true;
      Object.defineProperty(window, "innerWidth", { value: 390, configurable: true });
    });
    afterEach(() => {
      platform.isMobile = false;
      Object.defineProperty(window, "innerWidth", { value: innerWidth, configurable: true });
    });

    it("shows the review notice and the direction under the amount", async () => {
      render(
        <CashActivityForm
          open
          onOpenChange={vi.fn()}
          activity={{ ...chequingCharge, needsReview: true, status: "POSTED" } as Activity}
        />,
        { wrapper },
      );

      expect(await screen.findByText("Needs review")).toBeInTheDocument();
      const amount = screen.getByRole("textbox", { name: "Amount" });
      expect(amount).toHaveValue("−12.5");
      expect(screen.getByText("CAD · Money paid from WS Chequing")).toBeInTheDocument();
    });
  });
});
