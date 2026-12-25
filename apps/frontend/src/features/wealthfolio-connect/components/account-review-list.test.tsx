import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { Activity } from "react";
import { beforeEach, expect, it, vi } from "vitest";
import { toast } from "sonner";
import type { Account, Institution } from "@/lib/types";
import type { BrokerConnection, BrokerConnectionBrokerage } from "../types";
import { AccountReviewList } from "./account-review-list";

const mocks = vi.hoisted(() => ({
  updateAccount: vi.fn(),
  updateSpending: vi.fn(),
  spending: { isEnabled: false, accountIds: [] as string[] },
}));
vi.mock("@/adapters", () => ({
  updateAccount: mocks.updateAccount,
  openUrlInBrowser: vi.fn().mockResolvedValue(undefined),
}));
// The avatar shows an image only once it has loaded, which never happens here.
vi.mock("./brokerage-logo", () => ({
  BrokerageLogo: ({ brokerage }: { brokerage?: BrokerConnectionBrokerage }) => (
    <span
      data-testid="broker-logo"
      data-src={brokerage?.aws_s3_square_logo_url ?? brokerage?.aws_s3_logo_url ?? ""}
    />
  ),
}));
vi.mock("@/features/spending/hooks/use-spending-settings", () => ({
  useSpendingSettings: () => mocks.spending,
  useSpendingSettingsMutation: () => ({ mutateAsync: mocks.updateSpending }),
}));

const account = (fields: Partial<Account>) =>
  ({
    id: "account-1",
    name: "Broker cash",
    accountType: "SECURITIES",
    currency: "USD",
    isDefault: false,
    isActive: true,
    isArchived: false,
    trackingMode: "HOLDINGS",
    ...fields,
  }) as Account;

const pendingMeta = JSON.stringify({ pending_review: true, raw_type: "TFSA" });

const onDone = vi.fn();
const dismissToast = vi.spyOn(toast, "dismiss");
const successToast = vi.spyOn(toast, "success");
const SYNC_STARTING = { description: "Starting sync with your selected settings..." };

function renderList(
  accounts: Account[],
  connections?: BrokerConnection[],
  platforms?: Institution[],
) {
  return render(
    <QueryClientProvider client={new QueryClient()}>
      <AccountReviewList
        accounts={accounts}
        connections={connections}
        platforms={platforms}
        onDone={onDone}
      />
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  vi.clearAllMocks();
  mocks.updateAccount.mockResolvedValue(undefined);
  mocks.updateSpending.mockResolvedValue(undefined);
  mocks.spending = { isEnabled: false, accountIds: [] };
});

it("saves the tracking mode chosen before its phone screen was hidden", async () => {
  // A phone screen kept under another one is a hidden <Activity>, whose
  // effects run again when it is shown.
  const client = new QueryClient();
  const accounts = [account({ trackingMode: "NOT_SET" })];
  const view = (hidden: boolean) => (
    <QueryClientProvider client={client}>
      <Activity mode={hidden ? "hidden" : "visible"}>
        <AccountReviewList accounts={accounts} onDone={onDone} />
      </Activity>
    </QueryClientProvider>
  );
  const { rerender } = render(view(false));
  fireEvent.click(await screen.findByRole("radio", { name: "Holdings" }));
  fireEvent.click(screen.getByRole("button", { name: /Edit name and group/ }));
  fireEvent.change(screen.getByLabelText("Account name"), { target: { value: "IBKR" } });

  rerender(view(true));
  rerender(view(false));
  fireEvent.click(screen.getByRole("button", { name: "Save and sync" }));

  await waitFor(() => expect(mocks.updateAccount).toHaveBeenCalledOnce());
  expect(mocks.updateAccount).toHaveBeenCalledWith(
    expect.objectContaining({ id: "account-1", name: "IBKR", trackingMode: "HOLDINGS" }),
  );
  // The backend starts the sync for a first tracking mode; the page only says so.
  await waitFor(() =>
    expect(successToast).toHaveBeenCalledWith("Accounts configured", SYNC_STARTING),
  );
});

it("keeps each account's own tracking mode and saves only what needs it", async () => {
  renderList([
    account({ id: "pending", meta: pendingMeta }),
    account({ id: "reviewed", name: "Old account" }),
  ]);

  fireEvent.click(await screen.findByRole("button", { name: "Save" }));

  await waitFor(() => expect(mocks.updateAccount).toHaveBeenCalledOnce());
  const saved = mocks.updateAccount.mock.calls[0][0] as { meta?: string };
  expect(saved).toMatchObject({
    id: "pending",
    trackingMode: "HOLDINGS",
    clearPendingReview: true,
  });
  // The stored metadata is left to the backend, which removes only the mark.
  expect(saved.meta).toBeUndefined();
  // Nothing changed how the account syncs, so no sync is announced.
  expect(successToast).toHaveBeenCalledWith("Accounts reviewed");
  expect(onDone).toHaveBeenCalledOnce();
  // The toast that announced the accounts is closed with the review.
  expect(dismissToast).toHaveBeenCalledWith("new-accounts");
});

it("locks the rows while a save is being written", async () => {
  let finishSave = () => {};
  mocks.updateAccount.mockReturnValue(
    new Promise<void>((resolve) => {
      finishSave = resolve;
    }),
  );
  renderList([account({ meta: pendingMeta })]);

  fireEvent.click(await screen.findByRole("button", { name: /Edit name and group/ }));
  fireEvent.click(screen.getByRole("button", { name: "Save" }));

  // The save writes what was chosen at the click; a later change would be lost.
  await waitFor(() =>
    expect(screen.getByRole("radio", { name: "Transactions" })).toHaveAttribute(
      "aria-disabled",
      "true",
    ),
  );
  expect(screen.getByLabelText("Account name")).toBeDisabled();
  expect(screen.getByLabelText("Group (optional)")).toBeDisabled();
  expect(screen.getByRole("button", { name: /Edit name and group/ })).toBeDisabled();
  expect(onDone).not.toHaveBeenCalled();

  finishSave();
  await waitFor(() => expect(onDone).toHaveBeenCalledOnce());
});

it("says a sync is starting when an account switches to Transactions", async () => {
  renderList([account({ meta: pendingMeta })]);

  expect(screen.queryByRole("note")).toBeNull();
  fireEvent.click(await screen.findByRole("radio", { name: "Transactions" }));
  // Leaving Holdings rebuilds the account from its activities; the row says so.
  expect(screen.getByRole("note")).toHaveTextContent("Transactions mode needs an accurate ledger");
  fireEvent.click(screen.getByRole("button", { name: "Save" }));

  await waitFor(() =>
    expect(mocks.updateAccount).toHaveBeenCalledWith(
      expect.objectContaining({ trackingMode: "TRANSACTIONS" }),
    ),
  );
  await waitFor(() =>
    expect(successToast).toHaveBeenCalledWith("Accounts configured", SYNC_STARTING),
  );
});

it("announces no sync when an account switches back to Holdings", async () => {
  renderList([account({ trackingMode: "TRANSACTIONS", meta: pendingMeta })]);

  fireEvent.click(await screen.findByRole("radio", { name: "Holdings" }));
  fireEvent.click(screen.getByRole("button", { name: "Save" }));

  await waitFor(() =>
    expect(mocks.updateAccount).toHaveBeenCalledWith(
      expect.objectContaining({ trackingMode: "HOLDINGS" }),
    ),
  );
  // The backend starts no sync for this switch; holdings come with the next one.
  await waitFor(() => expect(successToast).toHaveBeenCalledWith("Accounts reviewed"));
});

it("holds a changed name to the account form's rule before saving", async () => {
  renderList([account({ meta: pendingMeta })]);

  fireEvent.click(await screen.findByRole("button", { name: /Edit name and group/ }));
  fireEvent.change(screen.getByLabelText("Account name"), { target: { value: "X" } });
  fireEvent.click(screen.getByRole("button", { name: "Save" }));

  expect(await screen.findByText("Name must be at least 2 characters.")).toBeVisible();
  expect(screen.getByLabelText("Account name")).toHaveAttribute("aria-invalid", "true");
  expect(mocks.updateAccount).not.toHaveBeenCalled();

  fireEvent.change(screen.getByLabelText("Account name"), { target: { value: "IBKR" } });
  fireEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() =>
    expect(mocks.updateAccount).toHaveBeenCalledWith(expect.objectContaining({ name: "IBKR" })),
  );
});

it("explains the tracking modes when asked", async () => {
  renderList([account({ meta: pendingMeta })]);

  fireEvent.click(await screen.findByRole("button", { name: "More info about Tracking mode" }));

  expect(await screen.findByText(/positions and balances your broker reports/)).toBeVisible();
  expect(screen.getByText(/review the imported transactions/)).toBeVisible();
  expect(screen.getByRole("link", { name: "Learn more" })).toHaveAttribute(
    "href",
    "https://wealthfolio.app/docs/concepts/tracking-modes/",
  );
});

it("offers no tracking mode for a credit card", async () => {
  renderList([
    account({ accountType: "CREDIT_CARD", trackingMode: "TRANSACTIONS", meta: pendingMeta }),
  ]);

  await screen.findByRole("button", { name: "Save" });
  expect(screen.queryByRole("radio", { name: "Holdings" })).toBeNull();
});

it("keeps the defaults: clears the review mark and drops edits made in the sheet", async () => {
  renderList([account({ meta: pendingMeta })]);

  fireEvent.click(await screen.findByRole("radio", { name: "Transactions" }));
  fireEvent.click(screen.getByRole("button", { name: "Keep defaults" }));

  await waitFor(() => expect(mocks.updateAccount).toHaveBeenCalledOnce());
  const saved = mocks.updateAccount.mock.calls[0][0] as { meta?: string };
  expect(saved).toMatchObject({
    name: "Broker cash",
    trackingMode: "HOLDINGS",
    clearPendingReview: true,
  });
  expect(saved.meta).toBeUndefined();
  expect(successToast).toHaveBeenCalledWith("Accounts reviewed");
});

it("adds a card to Spending when its switch is turned on", async () => {
  mocks.spending = { isEnabled: true, accountIds: ["other"] };
  renderList([
    account({ id: "card", accountType: "CREDIT_CARD", trackingMode: "TRANSACTIONS" }),
    account({ id: "brokerage" }),
  ]);

  // Only accounts Spending can track get the switch.
  const switches = await screen.findAllByRole("switch", { name: "Include in Spending" });
  expect(switches).toHaveLength(1);
  fireEvent.click(switches[0]);
  fireEvent.click(screen.getByRole("button", { name: "Save" }));

  await waitFor(() =>
    expect(mocks.updateSpending).toHaveBeenCalledWith({ accountIds: ["other", "card"] }),
  );
});

it("leaves Spending alone when no switch changed", async () => {
  mocks.spending = { isEnabled: true, accountIds: ["card"] };
  renderList([
    account({
      id: "card",
      accountType: "CREDIT_CARD",
      trackingMode: "TRANSACTIONS",
      meta: pendingMeta,
    }),
  ]);

  fireEvent.click(await screen.findByRole("button", { name: "Save" }));

  await waitFor(() => expect(mocks.updateAccount).toHaveBeenCalledOnce());
  expect(mocks.updateSpending).not.toHaveBeenCalled();
});

it("groups accounts under their connection, with its limitations and their numbers", async () => {
  const viaBroker = JSON.stringify({ pending_review: true, brokerage_authorization: "conn-1" });
  renderList(
    [
      account({ id: "a", name: "Margin", meta: viaBroker, accountNumber: "U774 1209" }),
      account({ id: "b", name: "Roth", meta: viaBroker }),
      account({ id: "c", name: "Elsewhere", meta: pendingMeta }),
    ],
    [
      {
        id: "conn-1",
        brokerage: { display_name: "Interactive Brokers" },
        known_limitations: ["Daily data", "First sync: 24–48 hours"],
      },
    ],
  );

  const broker = await screen.findByRole("region", { name: "Interactive Brokers" });
  expect(broker).toHaveTextContent("2 accounts");
  expect(broker).toHaveTextContent("For Interactive Brokers: Daily data. First sync: 24–48 hours.");
  // Only the end of the account number is shown.
  expect(broker).toHaveTextContent("··1209");
  expect(broker).not.toHaveTextContent("U774");
  // An account with no known connection still gets a group.
  expect(screen.getByRole("region", { name: "Broker" })).toHaveTextContent("Elsewhere");
});

it("shows the logo broker sync stored when the connection is not loaded", async () => {
  const meta = (institution: string, connection: string) =>
    JSON.stringify({
      pending_review: true,
      institution_name: institution,
      brokerage_authorization: connection,
    });
  renderList(
    [
      account({
        id: "a",
        name: "Margin",
        meta: meta("Interactive Brokers", "c-1"),
        platformId: "p-1",
      }),
      account({ id: "b", name: "Card", meta: meta("Chase", "c-2"), platformId: "p-2" }),
      account({ id: "c", name: "Other", meta: meta("Unknown", "c-3") }),
    ],
    [
      {
        id: "c-2",
        brokerage: { display_name: "Chase", aws_s3_square_logo_url: "https://cdn/chase.png" },
      },
    ],
    [
      {
        id: "p-1",
        name: "Interactive Brokers",
        url: "",
        externalId: null,
        kind: "BROKERAGE",
        logoUrl: "https://cdn/ibkr.png",
      },
      {
        id: "p-2",
        name: "Chase",
        url: "",
        externalId: null,
        kind: "BROKERAGE",
        logoUrl: "https://cdn/chase-stored.png",
      },
    ],
  );

  const logoOf = async (name: string) =>
    (await screen.findByRole("region", { name })).querySelector("[data-testid=broker-logo]");
  expect(await logoOf("Interactive Brokers")).toHaveAttribute("data-src", "https://cdn/ibkr.png");
  // A loaded connection keeps its own logo.
  expect(await logoOf("Chase")).toHaveAttribute("data-src", "https://cdn/chase.png");
  expect(await logoOf("Unknown")).toHaveAttribute("data-src", "");
});

it("keeps the accounts waiting when the Spending choice cannot be saved", async () => {
  mocks.spending = { isEnabled: true, accountIds: [] };
  mocks.updateSpending.mockRejectedValueOnce(new Error("offline"));
  renderList([
    account({
      id: "card",
      accountType: "CREDIT_CARD",
      trackingMode: "TRANSACTIONS",
      meta: pendingMeta,
    }),
  ]);

  fireEvent.click(await screen.findByRole("switch"));
  fireEvent.click(screen.getByRole("button", { name: "Save" }));

  await waitFor(() => expect(mocks.updateSpending).toHaveBeenCalledTimes(1));
  // The mark is cleared only after the Spending choice is stored.
  expect(mocks.updateAccount).not.toHaveBeenCalled();
  expect(onDone).not.toHaveBeenCalled();

  fireEvent.click(await screen.findByRole("button", { name: "Save" }));
  await waitFor(() => expect(mocks.updateAccount).toHaveBeenCalledTimes(1));
  expect(mocks.updateSpending).toHaveBeenLastCalledWith({ accountIds: ["card"] });
});

it("clears a stored group with null and leaves an untouched one out", async () => {
  renderList([
    account({ id: "a", name: "Margin", group: "Retirement", meta: pendingMeta }),
    account({ id: "b", name: "Roth", group: "Retirement", meta: pendingMeta }),
  ]);

  fireEvent.click(await screen.findByRole("button", { name: "Edit name and group of Margin" }));
  fireEvent.change(screen.getByDisplayValue("Retirement"), { target: { value: "" } });
  fireEvent.click(screen.getByRole("button", { name: "Save" }));

  await waitFor(() => expect(mocks.updateAccount).toHaveBeenCalledTimes(2));
  expect(mocks.updateAccount.mock.calls[0][0]).toMatchObject({ id: "a", group: null });
  expect(mocks.updateAccount.mock.calls[1][0]).not.toHaveProperty("group");
});

it("keeps the stored name when the name field is emptied", async () => {
  renderList([account({ name: "Margin", meta: pendingMeta })]);

  fireEvent.click(await screen.findByRole("button", { name: /Edit name and group/ }));
  fireEvent.change(screen.getByLabelText("Account name"), { target: { value: "  " } });
  fireEvent.click(screen.getByRole("button", { name: "Save" }));

  await waitFor(() => expect(mocks.updateAccount).toHaveBeenCalledOnce());
  expect(mocks.updateAccount.mock.calls[0][0]).toMatchObject({ name: "Margin" });
});
