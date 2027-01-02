import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { Activity } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { toast } from "sonner";
import type { Account, Institution } from "@/lib/types";
import type {
  BrokerAccount,
  BrokerConnectionBrokerage,
  BrokerRelinkPreview,
  PendingBrokerRelink,
} from "../types";
import { AccountReviewList } from "./account-review-list";

const mocks = vi.hoisted(() => ({
  updateAccount: vi.fn(),
  updateSpending: vi.fn(),
  resolveBrokerRelink: vi.fn(),
  previewBrokerRelink: vi.fn(),
  syncBrokerData: vi.fn(),
  spending: { isEnabled: false, accountIds: [] as string[] },
}));

vi.mock("@/adapters", () => ({
  updateAccount: mocks.updateAccount,
  openUrlInBrowser: vi.fn().mockResolvedValue(undefined),
}));
vi.mock("../services/broker-service", () => ({
  resolveBrokerRelink: mocks.resolveBrokerRelink,
  previewBrokerRelink: mocks.previewBrokerRelink,
  syncBrokerData: mocks.syncBrokerData,
}));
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
vi.mock("@wealthfolio/ui", async () => {
  const actual = await vi.importActual<typeof import("@wealthfolio/ui")>("@wealthfolio/ui");
  return {
    ...actual,
    ResponsiveSelect: ({
      id,
      "aria-label": ariaLabel,
      value,
      onValueChange,
      options,
      placeholder,
      disabled,
      triggerClassName,
    }: {
      id?: string;
      "aria-label"?: string;
      value?: string;
      onValueChange?: (value: string) => void;
      options: {
        value: string;
        label: string;
        trailingLabel?: string;
        disabled?: boolean;
      }[];
      placeholder?: string;
      disabled?: boolean;
      triggerClassName?: string;
    }) => (
      <select
        id={id}
        aria-label={ariaLabel}
        value={value ?? ""}
        disabled={disabled}
        className={triggerClassName}
        onChange={(e) => onValueChange?.(e.target.value)}
      >
        <option value="">{placeholder}</option>
        {options.map((opt) => (
          <option key={opt.value} value={opt.value} disabled={opt.disabled}>
            {opt.trailingLabel ? `${opt.label} (${opt.trailingLabel})` : opt.label}
          </option>
        ))}
      </select>
    ),
  };
});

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

const relink = (fields: Partial<PendingBrokerRelink> = {}): PendingBrokerRelink => ({
  providerAccountId: "prov-1",
  institutionAccountId: "inst-1",
  brokerageAuthorization: "conn-1",
  name: "Questrade TFSA",
  accountType: "SECURITIES",
  rawType: "TFSA",
  currency: "CAD",
  institutionName: "Questrade",
  platformId: null,
  accountNumber: "12342901",
  isPaper: false,
  recommendedAccountId: "local-tfsa",
  candidates: [
    {
      localAccountId: "local-tfsa",
      localAccountName: "My TFSA",
      accountType: "SECURITIES",
      currency: "CAD",
      trackingMode: "TRANSACTIONS",
      platformId: null,
      accountNumber: "12342901",
      isArchived: false,
      isCurrentlyConnected: false,
      previousProviderAccountId: "old-prov-1",
      confidence: "high",
      reason: "institution_account_id",
    },
  ],
  ...fields,
});

const pendingMeta = JSON.stringify({ pending_review: true, raw_type: "TFSA" });

const onDone = vi.fn();
const onDismiss = vi.fn();
const dismissToast = vi.spyOn(toast, "dismiss");
const successToast = vi.spyOn(toast, "success");
const errorToast = vi.spyOn(toast, "error");
const SYNC_STARTING = { description: "Starting sync with your selected settings..." };

function renderList(
  props: Partial<React.ComponentProps<typeof AccountReviewList>> & { accounts?: Account[] } = {},
) {
  return render(
    <QueryClientProvider client={new QueryClient()}>
      <AccountReviewList
        accounts={props.accounts ?? []}
        onDone={onDone}
        onDismiss={onDismiss}
        {...props}
      />
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  vi.clearAllMocks();
  mocks.updateAccount.mockResolvedValue(undefined);
  mocks.updateSpending.mockResolvedValue(undefined);
  mocks.syncBrokerData.mockResolvedValue(undefined);
  mocks.resolveBrokerRelink.mockImplementation(
    async (req: { providerAccountId: string; action: string }) => ({
      action: req.action,
      providerAccountId: req.providerAccountId,
      localAccountId: req.action === "skip" ? null : `local-for-${req.providerAccountId}`,
      reconciliation:
        req.action === "link_existing"
          ? {
              providerReady: true,
              fetched: 5,
              matchedExisting: 4,
              newInserted: 1,
              ambiguousStaged: 0,
              preservedUserEdits: 0,
              holdingsUpdated: false,
              warning: null,
            }
          : null,
    }),
  );
  mocks.spending = { isEnabled: false, accountIds: [] };
});

describe("first-time user and already-created accounts", () => {
  it("renders main rows with no dropdowns, no Keep defaults, and Save N accounts", async () => {
    renderList({
      accounts: [
        account({ id: "a1", name: "TFSA", meta: pendingMeta }),
        account({ id: "a2", name: "Margin", meta: pendingMeta }),
      ],
    });

    expect(screen.queryByRole("combobox")).toBeNull();
    expect(screen.queryByRole("button", { name: "Keep defaults" })).toBeNull();
    expect(screen.getByRole("button", { name: "Save 2 accounts" })).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Save 2 accounts" }));
    await waitFor(() => expect(mocks.updateAccount).toHaveBeenCalledTimes(2));
    expect(onDone).toHaveBeenCalledOnce();
    expect(dismissToast).toHaveBeenCalledWith("new-accounts");
    expect(successToast).toHaveBeenCalledWith("Accounts reviewed");
  });

  it("saves the tracking mode chosen before its phone screen was hidden", async () => {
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
    fireEvent.click(screen.getByRole("button", { name: "Save 1 account" }));

    await waitFor(() => expect(mocks.updateAccount).toHaveBeenCalledOnce());
    expect(mocks.updateAccount).toHaveBeenCalledWith(
      expect.objectContaining({ id: "account-1", name: "IBKR", trackingMode: "HOLDINGS" }),
    );
    await waitFor(() =>
      expect(successToast).toHaveBeenCalledWith("Accounts configured", SYNC_STARTING),
    );
  });

  it("keeps each account's own tracking mode and saves only what needs it", async () => {
    renderList({
      accounts: [
        account({ id: "pending", meta: pendingMeta }),
        account({ id: "reviewed", name: "Old account" }),
      ],
    });

    fireEvent.click(await screen.findByRole("button", { name: "Save 2 accounts" }));

    await waitFor(() => expect(mocks.updateAccount).toHaveBeenCalledOnce());
    const saved = mocks.updateAccount.mock.calls[0][0] as { meta?: string };
    expect(saved).toMatchObject({
      id: "pending",
      trackingMode: "HOLDINGS",
      clearPendingReview: true,
    });
    expect(saved.meta).toBeUndefined();
    expect(successToast).toHaveBeenCalledWith("Accounts reviewed");
    expect(onDone).toHaveBeenCalledOnce();
  });

  it("explains tracking modes with the info button and offers no mode for a credit card", async () => {
    renderList({
      accounts: [
        account({ id: "a1", meta: pendingMeta }),
        account({
          id: "cc",
          name: "Visa",
          accountType: "CREDIT_CARD",
          trackingMode: "TRANSACTIONS",
          meta: pendingMeta,
        }),
      ],
    });

    fireEvent.click(screen.getByRole("button", { name: "More info about Tracking mode" }));
    expect(await screen.findByText(/positions and balances your broker reports/)).toBeVisible();
    expect(screen.getByRole("link", { name: "Learn more" })).toHaveAttribute(
      "href",
      "https://wealthfolio.app/docs/concepts/tracking-modes/",
    );
    expect(screen.getAllByRole("radio", { name: "Holdings" })).toHaveLength(1);
  });

  it("validates changed names before saving and keeps empty name as stored", async () => {
    renderList({ accounts: [account({ name: "Margin", meta: pendingMeta })] });

    fireEvent.click(screen.getByRole("button", { name: /Edit name and group/ }));
    fireEvent.change(screen.getByLabelText("Account name"), { target: { value: "X" } });
    fireEvent.click(screen.getByRole("button", { name: "Save 1 account" }));

    expect(await screen.findByText("Name must be at least 2 characters.")).toBeVisible();
    expect(mocks.updateAccount).not.toHaveBeenCalled();

    fireEvent.change(screen.getByLabelText("Account name"), { target: { value: "  " } });
    fireEvent.click(screen.getByRole("button", { name: "Save 1 account" }));
    await waitFor(() =>
      expect(mocks.updateAccount).toHaveBeenCalledWith(expect.objectContaining({ name: "Margin" })),
    );
  });

  it("keeps the accounts waiting when Spending fails, then succeeds on retry", async () => {
    mocks.spending = { isEnabled: true, accountIds: [] };
    mocks.updateSpending.mockRejectedValueOnce(new Error("offline"));
    renderList({
      accounts: [
        account({
          id: "card",
          accountType: "CREDIT_CARD",
          trackingMode: "TRANSACTIONS",
          meta: pendingMeta,
        }),
      ],
    });

    fireEvent.click(screen.getByRole("switch"));
    fireEvent.click(screen.getByRole("button", { name: "Save 1 account" }));

    await waitFor(() => expect(mocks.updateSpending).toHaveBeenCalledTimes(1));
    expect(mocks.updateAccount).not.toHaveBeenCalled();
    expect(onDone).not.toHaveBeenCalled();
    expect(screen.getByRole("alert")).toHaveTextContent("offline");

    fireEvent.click(screen.getByRole("button", { name: "Save 1 account" }));
    await waitFor(() => expect(mocks.updateAccount).toHaveBeenCalledTimes(1));
    expect(mocks.updateSpending).toHaveBeenLastCalledWith({ accountIds: ["card"] });
    expect(onDone).toHaveBeenCalledOnce();
  });

  it("groups accounts and pending matches across several brokers with limitations and logos", () => {
    const viaBroker = (connId: string, inst: string) =>
      JSON.stringify({
        pending_review: true,
        brokerage_authorization: connId,
        institution_name: inst,
      });

    renderList({
      accounts: [
        account({
          id: "a1",
          name: "USD Margin",
          meta: viaBroker("conn-q", "Questrade"),
          accountNumber: "U7747712",
          platformId: "p-q",
        }),
        account({
          id: "a2",
          name: "Checking",
          meta: viaBroker("conn-w", "Wealthsimple"),
          platformId: "p-w",
        }),
      ],
      pendingRelinks: [
        relink({
          providerAccountId: "prov-q",
          brokerageAuthorization: "conn-q",
          institutionName: "Questrade",
          name: "Questrade TFSA",
        }),
      ],
      localAccounts: [account({ id: "local-tfsa", name: "My TFSA", currency: "CAD" })],
      connections: [
        {
          id: "conn-q",
          brokerage: { display_name: "Questrade" },
          known_limitations: ["Daily data", "First sync: 24 to 48 hours"],
        },
        {
          id: "conn-w",
          brokerage: { display_name: "Wealthsimple", aws_s3_square_logo_url: "https://cdn/ws.png" },
        },
      ],
      platforms: [
        {
          id: "p-q",
          name: "Questrade",
          url: "",
          externalId: null,
          kind: "BROKERAGE",
          logoUrl: "https://cdn/q.png",
        } as Institution,
      ],
    });

    const questrade = screen.getByRole("region", { name: "Questrade" });
    expect(questrade).toHaveTextContent("2 accounts");
    expect(questrade).toHaveTextContent("For Questrade: Daily data. First sync: 24 to 48 hours.");
    expect(questrade).toHaveTextContent("Questrade TFSA");
    expect(questrade).toHaveTextContent("USD Margin");

    const wealthsimple = screen.getByRole("region", { name: "Wealthsimple" });
    expect(wealthsimple).toHaveTextContent("1 account");
    expect(wealthsimple).toHaveTextContent("Checking");
  });
});

describe("pending relink matching and unified save", () => {
  it("preselects recommended matches, resolves with syncAfterResolve: true, and leaves when all done", async () => {
    const localTfsa = account({
      id: "local-tfsa",
      name: "My TFSA",
      currency: "CAD",
      trackingMode: "TRANSACTIONS",
    });

    renderList({
      pendingRelinks: [relink()],
      localAccounts: [localTfsa],
      canManageConnections: true,
    });

    expect(screen.getByLabelText("Choose account for Questrade TFSA")).toHaveValue("local-tfsa");
    expect(screen.getByText(/Same brokerage account/)).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Save 1 account" }));

    await waitFor(() =>
      expect(mocks.resolveBrokerRelink).toHaveBeenCalledWith({
        providerAccountId: "prov-1",
        action: "link_existing",
        targetAccountId: "local-tfsa",
        reactivateIfArchived: false,
        replaceExistingBinding: false,
        startDate: undefined,
        syncAfterResolve: true,
      }),
    );
    expect(mocks.syncBrokerData).not.toHaveBeenCalled();
    expect(onDone).toHaveBeenCalledOnce();
    expect(dismissToast).toHaveBeenCalledWith("pending-relinks");
  });

  it("leaves unclear rows undecided without blocking saving ready rows, and stays on the page", async () => {
    const localTfsa = account({ id: "local-tfsa", name: "My TFSA", currency: "CAD" });
    const localRrsp = account({ id: "local-rrsp", name: "My RRSP", currency: "CAD" });

    renderList({
      pendingRelinks: [
        relink({
          providerAccountId: "prov-rrsp",
          name: "Questrade RRSP",
          recommendedAccountId: null,
          candidates: [
            {
              localAccountId: "local-rrsp",
              localAccountName: "My RRSP",
              accountType: "SECURITIES",
              currency: "CAD",
              trackingMode: "TRANSACTIONS",
              platformId: null,
              accountNumber: null,
              isArchived: false,
              isCurrentlyConnected: false,
              previousProviderAccountId: null,
              confidence: "low",
              reason: "disconnected_institution_and_type",
            },
          ],
        }),
        relink({ providerAccountId: "prov-tfsa", name: "Questrade TFSA" }),
      ],
      localAccounts: [localTfsa, localRrsp],
    });

    expect(screen.getByLabelText("Choose account for Questrade RRSP")).toHaveValue("");
    expect(screen.getByText(/May match an account you already have/)).toBeInTheDocument();
    // Only 1 of 2 is ready.
    expect(screen.getByRole("button", { name: "Save 1 account" })).toBeEnabled();

    fireEvent.click(screen.getByRole("button", { name: "Save 1 account" }));

    await waitFor(() => expect(mocks.resolveBrokerRelink).toHaveBeenCalledTimes(1));
    expect(mocks.resolveBrokerRelink).toHaveBeenCalledWith(
      expect.objectContaining({ providerAccountId: "prov-tfsa", targetAccountId: "local-tfsa" }),
    );
    // Undecided RRSP stays on the page; resolved TFSA disappears.
    expect(onDone).not.toHaveBeenCalled();
    await waitFor(() => expect(screen.queryByText("Questrade TFSA")).not.toBeInTheDocument());
    expect(screen.getByText("Questrade RRSP")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();
  });

  it("prevents two rows from picking the same local account", () => {
    const localTfsa = account({ id: "local-tfsa", name: "My TFSA", currency: "CAD" });
    const localRrsp = account({ id: "local-rrsp", name: "My RRSP", currency: "CAD" });

    renderList({
      pendingRelinks: [
        relink({
          providerAccountId: "prov-1",
          name: "Account 1",
          recommendedAccountId: "local-tfsa",
        }),
        relink({
          providerAccountId: "prov-2",
          name: "Account 2",
          recommendedAccountId: null,
        }),
      ],
      localAccounts: [localTfsa, localRrsp],
    });

    const secondSelect = screen.getByLabelText("Choose account for Account 2");
    const tfsaOption = within(secondSelect).getByRole("option", { name: "My TFSA" });
    const rrspOption = within(secondSelect).getByRole("option", { name: "My RRSP" });
    expect(tfsaOption).toBeDisabled();
    expect(rrspOption).not.toBeDisabled();
  });

  it("unarchives archived targets automatically and shows the archived hint", async () => {
    const archivedAcc = account({
      id: "local-arch",
      name: "Old RRSP",
      currency: "CAD",
      isArchived: true,
      trackingMode: "HOLDINGS",
    });

    renderList({
      pendingRelinks: [
        relink({
          providerAccountId: "prov-arch",
          name: "Questrade RRSP",
          recommendedAccountId: "local-arch",
          candidates: [
            {
              localAccountId: "local-arch",
              localAccountName: "Old RRSP",
              accountType: "SECURITIES",
              currency: "CAD",
              trackingMode: "HOLDINGS",
              platformId: null,
              accountNumber: null,
              isArchived: true,
              isCurrentlyConnected: false,
              previousProviderAccountId: "old-prov",
              confidence: "high",
              reason: "institution_account_id",
            },
          ],
        }),
      ],
      localAccounts: [archivedAcc],
    });

    expect(
      screen.getByText("This archived account will be unarchived when connected."),
    ).toBeInTheDocument();

    // Expand linked Holdings row: preview is available, start date is hidden for Holdings.
    fireEvent.click(screen.getByRole("button", { name: "More options for Questrade RRSP" }));
    expect(screen.getByRole("button", { name: "Preview changes" })).toBeInTheDocument();
    expect(screen.queryByLabelText("Import starting from")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Save 1 account" }));
    await waitFor(() =>
      expect(mocks.resolveBrokerRelink).toHaveBeenCalledWith(
        expect.objectContaining({
          providerAccountId: "prov-arch",
          targetAccountId: "local-arch",
          reactivateIfArchived: true,
        }),
      ),
    );
  });

  it("shows already-syncing confirmation under the row without opening it and waits until ticked", async () => {
    const activeLocal = account({
      id: "local-active",
      name: "Joint account",
      currency: "CAD",
      providerAccountId: "prov-other-live",
    });

    renderList({
      pendingRelinks: [
        relink({
          providerAccountId: "prov-new",
          name: "Questrade Joint",
          recommendedAccountId: null,
          candidates: [
            {
              localAccountId: "local-active",
              localAccountName: "Joint account",
              accountType: "SECURITIES",
              currency: "CAD",
              trackingMode: "TRANSACTIONS",
              platformId: null,
              accountNumber: null,
              isArchived: false,
              isCurrentlyConnected: true,
              previousProviderAccountId: "prov-other-live",
              confidence: "high",
              reason: "institution_account_id",
            },
          ],
        }),
      ],
      localAccounts: [activeLocal],
      brokerAccounts: [
        {
          id: "prov-other-live",
          is_paper: false,
          sync_enabled: true,
          shared_with_household: false,
        } as BrokerAccount,
      ],
    });

    fireEvent.change(screen.getByLabelText("Choose account for Questrade Joint"), {
      target: { value: "local-active" },
    });

    // Confirmation alert is visible without expanding the row, and Save stays disabled until ticked.
    expect(screen.getByText("Already connected")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();

    fireEvent.click(
      screen.getByRole("checkbox", { name: /Switch this account to the new connection/ }),
    );
    expect(screen.getByRole("button", { name: "Save 1 account" })).toBeEnabled();

    fireEvent.click(screen.getByRole("button", { name: "Save 1 account" }));
    await waitFor(() =>
      expect(mocks.resolveBrokerRelink).toHaveBeenCalledWith(
        expect.objectContaining({
          providerAccountId: "prov-new",
          targetAccountId: "local-active",
          replaceExistingBinding: true,
        }),
      ),
    );
  });

  it("handles New account on Holdings (starts one sync at end) and Transactions (mode change starts sync)", async () => {
    const localTfsa = account({ id: "local-tfsa", name: "My TFSA", currency: "CAD" });

    // Case 1: New account kept on Holdings -> triggers syncBrokerData once at end.
    const { unmount } = renderList({
      pendingRelinks: [
        relink({
          providerAccountId: "prov-holdings",
          name: "USD Margin",
          recommendedAccountId: null,
          candidates: [],
        }),
      ],
      localAccounts: [localTfsa],
    });

    fireEvent.change(screen.getByLabelText("Choose account for USD Margin"), {
      target: { value: "__new_account__" },
    });
    expect(screen.getByRole("radio", { name: "Holdings" })).toBeChecked();
    fireEvent.click(screen.getByRole("button", { name: "Save 1 account" }));

    await waitFor(() => expect(mocks.resolveBrokerRelink).toHaveBeenCalledOnce());
    expect(mocks.resolveBrokerRelink).toHaveBeenCalledWith({
      providerAccountId: "prov-holdings",
      action: "create_new",
      syncAfterResolve: false,
    });
    await waitFor(() =>
      expect(mocks.updateAccount).toHaveBeenCalledWith(
        expect.objectContaining({
          id: "local-for-prov-holdings",
          trackingMode: "HOLDINGS",
          clearPendingReview: true,
        }),
      ),
    );
    await waitFor(() => expect(mocks.syncBrokerData).toHaveBeenCalledOnce());
    expect(onDone).toHaveBeenCalledOnce();
    unmount();

    // Case 2: New account switched to Transactions -> updateAccount starts sync, so no extra syncBrokerData call.
    vi.clearAllMocks();
    mocks.updateAccount.mockResolvedValue(undefined);
    mocks.syncBrokerData.mockResolvedValue(undefined);
    mocks.resolveBrokerRelink.mockResolvedValue({
      action: "create_new",
      providerAccountId: "prov-tx",
      localAccountId: "local-for-prov-tx",
      reconciliation: null,
    });

    renderList({
      pendingRelinks: [
        relink({
          providerAccountId: "prov-tx",
          name: "Active Margin",
          recommendedAccountId: null,
          candidates: [],
        }),
      ],
      localAccounts: [localTfsa],
    });

    fireEvent.change(screen.getByLabelText("Choose account for Active Margin"), {
      target: { value: "__new_account__" },
    });
    fireEvent.click(screen.getByRole("radio", { name: "Transactions" }));
    expect(screen.getByRole("note")).toHaveTextContent(
      "Transactions mode needs an accurate ledger",
    );
    fireEvent.click(screen.getByRole("button", { name: "Save 1 account" }));

    await waitFor(() =>
      expect(mocks.updateAccount).toHaveBeenCalledWith(
        expect.objectContaining({
          id: "local-for-prov-tx",
          trackingMode: "TRANSACTIONS",
          clearPendingReview: true,
        }),
      ),
    );
    expect(mocks.syncBrokerData).not.toHaveBeenCalled();
    expect(onDone).toHaveBeenCalledOnce();
  });

  it("uses Transactions with no mode choice for a New account credit card and supports Spending", async () => {
    mocks.spending = { isEnabled: true, accountIds: ["other"] };
    renderList({
      pendingRelinks: [
        relink({
          providerAccountId: "prov-cc",
          name: "Chase Sapphire",
          accountType: "CREDIT_CARD",
          recommendedAccountId: null,
          candidates: [],
        }),
      ],
      localAccounts: [],
    });

    fireEvent.change(screen.getByLabelText("Choose account for Chase Sapphire"), {
      target: { value: "__new_account__" },
    });
    expect(screen.queryByRole("radio", { name: "Holdings" })).toBeNull();
    const spendingSwitch = screen.getByRole("switch", { name: "Include in Spending" });
    expect(spendingSwitch).toBeChecked();
    // Turn off Spending for the new credit card
    fireEvent.click(spendingSwitch);
    fireEvent.click(screen.getByRole("button", { name: "Save 1 account" }));

    await waitFor(() =>
      expect(mocks.updateSpending).toHaveBeenCalledWith({ accountIds: ["other"] }),
    );
    await waitFor(() =>
      expect(mocks.updateAccount).toHaveBeenCalledWith(
        expect.objectContaining({
          id: "local-for-prov-cc",
          trackingMode: "TRANSACTIONS",
          clearPendingReview: true,
        }),
      ),
    );
    expect(mocks.syncBrokerData).toHaveBeenCalledOnce();
  });

  it("offers Don't sync only when canManageConnections is true and resolves as skip", async () => {
    const { rerender } = renderList({
      pendingRelinks: [relink({ recommendedAccountId: null })],
      localAccounts: [],
      canManageConnections: false,
    });
    expect(screen.queryByRole("option", { name: "Don't sync" })).toBeNull();

    rerender(
      <QueryClientProvider client={new QueryClient()}>
        <AccountReviewList
          accounts={[]}
          pendingRelinks={[relink({ recommendedAccountId: null })]}
          localAccounts={[]}
          canManageConnections={true}
          onDone={onDone}
        />
      </QueryClientProvider>,
    );
    fireEvent.change(screen.getByLabelText("Choose account for Questrade TFSA"), {
      target: { value: "__skip_account__" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Save 1 account" }));

    await waitFor(() =>
      expect(mocks.resolveBrokerRelink).toHaveBeenCalledWith({
        providerAccountId: "prov-1",
        action: "skip",
      }),
    );
    expect(onDone).toHaveBeenCalledOnce();
  });

  it("resolves all relinks before updating account settings, continues on failure, and retries without creating twice", async () => {
    const callOrder: string[] = [];
    mocks.resolveBrokerRelink.mockImplementation(
      async (req: { providerAccountId: string; action: string }) => {
        callOrder.push(`resolve:${req.providerAccountId}:${req.action}`);
        if (req.providerAccountId === "prov-fail") {
          throw new Error("temporary link error");
        }
        return {
          action: req.action,
          providerAccountId: req.providerAccountId,
          localAccountId: `local-${req.providerAccountId}`,
          reconciliation: null,
        };
      },
    );
    // Fail updateAccount once for the newly created account to verify retry does not re-create it.
    let failCreateSettings = true;
    mocks.updateAccount.mockImplementation(async (payload: { id: string }) => {
      callOrder.push(`update:${payload.id}`);
      if (payload.id === "local-prov-new" && failCreateSettings) {
        failCreateSettings = false;
        throw new Error("temporary write error");
      }
    });

    const local1 = account({ id: "local-1", name: "My TFSA", currency: "CAD" });
    const local2 = account({ id: "local-2", name: "My RRSP", currency: "CAD" });
    const existingReviewAcc = account({
      id: "acc-existing",
      name: "Already Created",
      trackingMode: "HOLDINGS",
      meta: pendingMeta,
    });

    renderList({
      accounts: [existingReviewAcc],
      pendingRelinks: [
        relink({
          providerAccountId: "prov-fail",
          name: "Failing Link",
          recommendedAccountId: "local-1",
        }),
        relink({
          providerAccountId: "prov-new",
          name: "New One",
          recommendedAccountId: null,
          candidates: [],
        }),
      ],
      localAccounts: [local1, local2],
    });

    fireEvent.change(screen.getByLabelText("Choose account for New One"), {
      target: { value: "__new_account__" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Save 3 accounts" }));

    await waitFor(() => expect(callOrder.length).toBe(4));
    // All resolves run BEFORE any updateAccount calls.
    expect(callOrder).toEqual([
      "resolve:prov-fail:link_existing",
      "resolve:prov-new:create_new",
      "update:local-prov-new",
      "update:acc-existing",
    ]);

    // Existing account succeeded and disappeared; the two failed rows remain with inline errors.
    expect(onDone).not.toHaveBeenCalled();
    expect(screen.queryByText("Already Created")).not.toBeInTheDocument();
    expect(screen.getByText("Failing Link")).toBeInTheDocument();
    expect(screen.getByText("New One")).toBeInTheDocument();
    expect(screen.getByText("temporary link error")).toBeInTheDocument();
    // A link can be saved before its import fails, and the refetch then drops its row.
    expect(errorToast).toHaveBeenCalledWith("Couldn't update account", {
      description: "Failing Link: temporary link error",
    });
    expect(screen.getByText("temporary write error")).toBeInTheDocument();

    // Retry: prov-fail now succeeds, and prov-new retries ONLY updateAccount without calling resolve again!
    mocks.resolveBrokerRelink.mockImplementation(
      async (req: { providerAccountId: string; action: string }) => {
        callOrder.push(`retry-resolve:${req.providerAccountId}:${req.action}`);
        return {
          action: req.action,
          providerAccountId: req.providerAccountId,
          localAccountId: "local-1",
          reconciliation: null,
        };
      },
    );

    fireEvent.click(screen.getByRole("button", { name: "Save 2 accounts" }));

    await waitFor(() => expect(onDone).toHaveBeenCalledOnce());
    expect(callOrder.slice(4)).toEqual([
      "retry-resolve:prov-fail:link_existing",
      "update:local-prov-new",
    ]);
  });

  it("waits for a running broker sync instead of failing the row", async () => {
    mocks.resolveBrokerRelink.mockRejectedValueOnce(
      new Error("PROFILE_BUSY: Broker sync is running."),
    );
    renderList({
      pendingRelinks: [relink({ recommendedAccountId: "local-1" })],
      localAccounts: [account({ id: "local-1", name: "My TFSA", currency: "CAD" })],
    });
    fireEvent.click(screen.getByRole("button", { name: "Save 1 account" }));

    await waitFor(() => expect(onDone).toHaveBeenCalledOnce(), { timeout: 4_000 });
    expect(mocks.resolveBrokerRelink).toHaveBeenCalledTimes(2);
    expect(errorToast).not.toHaveBeenCalled();
  });

  it("starts the sync when a retry saves an account created by an earlier attempt", async () => {
    mocks.updateAccount.mockRejectedValueOnce(new Error("temporary write error"));
    const pending = relink({
      providerAccountId: "prov-new",
      name: "New One",
      recommendedAccountId: null,
      candidates: [],
    });
    const list = (props: Partial<React.ComponentProps<typeof AccountReviewList>>) => (
      <QueryClientProvider client={client}>
        <AccountReviewList accounts={[]} onDone={onDone} onDismiss={onDismiss} {...props} />
      </QueryClientProvider>
    );
    const client = new QueryClient();
    const { rerender } = render(list({ pendingRelinks: [pending] }));

    fireEvent.change(screen.getByLabelText("Choose account for New One"), {
      target: { value: "__new_account__" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Save 1 account" }));
    expect(await screen.findByText("temporary write error")).toBeInTheDocument();
    expect(mocks.syncBrokerData).not.toHaveBeenCalled();

    // The refetch turns the pending match into an already-created account.
    rerender(
      list({
        pendingRelinks: [],
        accounts: [
          account({
            id: "local-for-prov-new",
            name: "New One",
            trackingMode: "HOLDINGS",
            meta: pendingMeta,
          }),
        ],
      }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Save 1 account" }));

    await waitFor(() => expect(onDone).toHaveBeenCalledOnce());
    expect(mocks.resolveBrokerRelink).toHaveBeenCalledOnce();
    expect(mocks.syncBrokerData).toHaveBeenCalledOnce();
  });

  it("shows preview and start date behind the expand arrow when broker data is not ready", async () => {
    const preview: BrokerRelinkPreview = {
      providerAccountId: "prov-1",
      targetAccountId: "local-tfsa",
      targetAccountName: "My TFSA",
      trackingMode: "TRANSACTIONS",
      providerReady: false,
      readinessMessage: null,
      isArchivedTarget: false,
      replacesActiveConnection: false,
      fetchedActivitiesCount: 0,
      matchedExistingCount: 0,
      newActivitiesCount: 0,
      ambiguousDuplicatesCount: 0,
      preservedUserEditsCount: 0,
      retainedOlderHistoryCount: 0,
      coverageGapWarning: null,
      ambiguousSamples: [],
    };
    mocks.previewBrokerRelink.mockResolvedValue(preview);

    renderList({
      pendingRelinks: [relink()],
      localAccounts: [
        account({
          id: "local-tfsa",
          name: "My TFSA",
          currency: "CAD",
          trackingMode: "TRANSACTIONS",
        }),
      ],
    });

    // Hidden before expanding
    expect(screen.queryByRole("button", { name: "Preview changes" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "More options for Questrade TFSA" }));

    expect(screen.getByLabelText("Import starting from")).toBeInTheDocument();
    fireEvent.change(screen.getByLabelText("Import starting from"), {
      target: { value: "2026-01-01" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Preview changes" }));

    expect(
      await screen.findByText(/Your brokerage is still preparing this account's data/),
    ).toBeInTheDocument();
    expect(mocks.previewBrokerRelink).toHaveBeenCalledWith({
      providerAccountId: "prov-1",
      targetAccountId: "local-tfsa",
      startDate: "2026-01-01",
    });
  });
});
