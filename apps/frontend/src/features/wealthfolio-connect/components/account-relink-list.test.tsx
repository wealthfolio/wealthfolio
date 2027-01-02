import { AccountType } from "@/lib/constants";
import type { Account } from "@/lib/types";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { DirectionProvider } from "@wealthfolio/ui";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type {
  BrokerRelinkPreview,
  PendingBrokerRelink,
  ResolveBrokerRelinkResponse,
} from "../types";
import { AccountRelinkList, type ResolvedRelinkEntry } from "./account-relink-list";

const mocks = vi.hoisted(() => ({
  previewBrokerRelink: vi.fn(),
  resolveBrokerRelink: vi.fn(),
}));

vi.mock("../services/broker-service", () => ({
  previewBrokerRelink: mocks.previewBrokerRelink,
  resolveBrokerRelink: mocks.resolveBrokerRelink,
}));

const localAccounts: Account[] = [
  {
    id: "acc-archived",
    name: "Old TFSA",
    accountType: AccountType.SECURITIES,
    currency: "CAD",
    isDefault: false,
    isActive: true,
    isArchived: true,
    trackingMode: "TRANSACTIONS",
    accountNumber: "12345678",
    createdAt: new Date("2024-01-01T00:00:00Z"),
    updatedAt: new Date("2024-01-01T00:00:00Z"),
  },
  {
    id: "acc-connected",
    name: "Live TFSA",
    accountType: AccountType.SECURITIES,
    currency: "CAD",
    isDefault: false,
    isActive: true,
    isArchived: false,
    trackingMode: "TRANSACTIONS",
    providerAccountId: "prov-other-live",
    createdAt: new Date("2024-01-01T00:00:00Z"),
    updatedAt: new Date("2024-01-01T00:00:00Z"),
  },
];

const pendingRelink: PendingBrokerRelink = {
  providerAccountId: "prov-relink-1",
  institutionAccountId: "inst-tfsa-1",
  brokerageAuthorization: "auth-1",
  name: "Questrade TFSA",
  accountType: AccountType.SECURITIES,
  rawType: "TFSA",
  currency: "CAD",
  institutionName: "Questrade",
  platformId: "plat-1",
  accountNumber: "12345678",
  isPaper: false,
  recommendedAccountId: "acc-archived",
  candidates: [
    {
      localAccountId: "acc-archived",
      localAccountName: "Old TFSA",
      accountType: AccountType.SECURITIES,
      currency: "CAD",
      trackingMode: "TRANSACTIONS",
      platformId: "plat-1",
      accountNumber: "12345678",
      isArchived: true,
      isCurrentlyConnected: false,
      previousProviderAccountId: "prov-old",
      confidence: "high",
      reason: "institution_account_id",
    },
    {
      localAccountId: "acc-connected",
      localAccountName: "Live TFSA",
      accountType: AccountType.SECURITIES,
      currency: "CAD",
      trackingMode: "TRANSACTIONS",
      platformId: "plat-1",
      accountNumber: null,
      isArchived: false,
      isCurrentlyConnected: true,
      previousProviderAccountId: "prov-other-live",
      confidence: "low",
      reason: "disconnected_institution_and_type",
    },
  ],
};

function renderList(
  props: Partial<React.ComponentProps<typeof AccountRelinkList>> = {},
  direction: "ltr" | "rtl" = "ltr",
) {
  const onResolved = props.onResolved ?? vi.fn();
  return {
    onResolved,
    ...render(
      <DirectionProvider direction={direction}>
        <QueryClientProvider
          client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
        >
          <MemoryRouter>
            <AccountRelinkList
              pendingRelinks={[pendingRelink]}
              localAccounts={localAccounts}
              canManageConnections={true}
              resolvedEntries={[]}
              onResolved={onResolved}
              {...props}
            />
          </MemoryRouter>
        </QueryClientProvider>
      </DirectionProvider>,
    ),
  };
}

beforeEach(() => {
  mocks.previewBrokerRelink.mockReset();
  mocks.resolveBrokerRelink.mockReset();
});

afterEach(() => {
  cleanup();
});

describe("AccountRelinkList", () => {
  it("does not auto-fetch preview on mount, runs preview on demand, and links archived target with reactivation", async () => {
    const preview: BrokerRelinkPreview = {
      providerAccountId: "prov-relink-1",
      targetAccountId: "acc-archived",
      targetAccountName: "Old TFSA",
      trackingMode: "TRANSACTIONS",
      providerReady: true,
      readinessMessage: null,
      isArchivedTarget: true,
      replacesActiveConnection: false,
      fetchedActivitiesCount: 15,
      matchedExistingCount: 10,
      newActivitiesCount: 3,
      ambiguousDuplicatesCount: 2,
      preservedUserEditsCount: 4,
      retainedOlderHistoryCount: 20,
      coverageGapWarning: "Broker history starts after your latest local transaction.",
      ambiguousSamples: [],
    };
    mocks.previewBrokerRelink.mockResolvedValue(preview);

    const resolveResponse: ResolveBrokerRelinkResponse = {
      action: "link_existing",
      providerAccountId: "prov-relink-1",
      localAccountId: "acc-archived",
      reconciliation: {
        providerReady: true,
        fetched: 15,
        matchedExisting: 10,
        newInserted: 3,
        ambiguousStaged: 2,
        preservedUserEdits: 4,
        holdingsUpdated: false,
        warning: null,
      },
    };
    mocks.resolveBrokerRelink.mockResolvedValue(resolveResponse);

    const { onResolved } = renderList();

    // Preview is strictly on-demand, never auto-fetched on mount.
    expect(mocks.previewBrokerRelink).not.toHaveBeenCalled();

    // Archived target always unarchives on link and explains this clearly without a checkbox.
    expect(
      screen.getByText("This archived account will be unarchived when connected."),
    ).toBeInTheDocument();
    expect(screen.queryByRole("checkbox")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Preview changes" }));
    await waitFor(() =>
      expect(mocks.previewBrokerRelink).toHaveBeenCalledWith({
        providerAccountId: "prov-relink-1",
        targetAccountId: "acc-archived",
        startDate: undefined,
      }),
    );

    expect(await screen.findByText("10 transactions already recorded")).toBeInTheDocument();
    expect(screen.getByText("3 new transactions to add")).toBeInTheDocument();
    expect(screen.getByText("4 personal edits kept")).toBeInTheDocument();
    expect(screen.getByText("20 older transactions kept")).toBeInTheDocument();
    expect(screen.getByText("2 possible duplicates to review")).toBeInTheDocument();
    expect(
      screen.getByText("Broker history starts after your latest local transaction."),
    ).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Connect account" }));
    await waitFor(() =>
      expect(mocks.resolveBrokerRelink).toHaveBeenCalledWith({
        providerAccountId: "prov-relink-1",
        action: "link_existing",
        targetAccountId: "acc-archived",
        reactivateIfArchived: true,
        replaceExistingBinding: false,
        startDate: undefined,
        syncAfterResolve: true,
      }),
    );
    expect(onResolved).toHaveBeenCalledWith(
      expect.objectContaining({
        pending: pendingRelink,
        response: resolveResponse,
        targetAccountName: "Old TFSA",
      }),
    );
  });

  it("leaves the picker empty and disables Connect when there is no recommended match", () => {
    const ambiguousPending: PendingBrokerRelink = {
      ...pendingRelink,
      recommendedAccountId: null,
    };

    renderList({ pendingRelinks: [ambiguousPending] });

    expect(screen.getByRole("button", { name: "Connect account" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Preview changes" })).toBeDisabled();
    expect(screen.queryByText("Already connected")).toBeNull();
  });

  it("requires explicit confirmation before replacing an active broker connection", async () => {
    const activeOnlyPending: PendingBrokerRelink = {
      ...pendingRelink,
      recommendedAccountId: "acc-connected",
      candidates: [pendingRelink.candidates[1]],
    };
    mocks.resolveBrokerRelink.mockResolvedValue({
      action: "link_existing",
      providerAccountId: "prov-relink-1",
      localAccountId: "acc-connected",
      reconciliation: null,
    });

    renderList({
      pendingRelinks: [activeOnlyPending],
      localAccounts: [localAccounts[1]],
    });

    expect(screen.getByText("Already connected")).toBeInTheDocument();
    const linkButton = screen.getByRole("button", { name: "Connect account" });
    expect(linkButton).toBeDisabled();

    fireEvent.click(
      screen.getByRole("checkbox", {
        name: "Switch this account to the new connection",
      }),
    );
    expect(linkButton).toBeEnabled();

    fireEvent.click(linkButton);
    await waitFor(() =>
      expect(mocks.resolveBrokerRelink).toHaveBeenCalledWith(
        expect.objectContaining({
          targetAccountId: "acc-connected",
          replaceExistingBinding: true,
        }),
      ),
    );
  });

  it("shows broker-not-ready copy accurately in preview vs post-connect summary and failure cards", async () => {
    mocks.previewBrokerRelink.mockResolvedValue({
      providerAccountId: "prov-relink-1",
      targetAccountId: "acc-archived",
      targetAccountName: "Old TFSA",
      trackingMode: "TRANSACTIONS",
      providerReady: false,
      readinessMessage: "Broker still preparing",
      isArchivedTarget: true,
      replacesActiveConnection: false,
      fetchedActivitiesCount: 0,
      matchedExistingCount: 0,
      newActivitiesCount: 0,
      ambiguousDuplicatesCount: 0,
      preservedUserEditsCount: 0,
      retainedOlderHistoryCount: 0,
      coverageGapWarning: null,
      ambiguousSamples: [],
    });

    const deferredEntry: ResolvedRelinkEntry = {
      pending: { ...pendingRelink, providerAccountId: "prov-deferred", name: "Deferred TFSA" },
      targetAccountName: "My TFSA",
      response: {
        action: "link_existing",
        providerAccountId: "prov-deferred",
        localAccountId: "acc-1",
        reconciliation: {
          providerReady: false,
          fetched: 0,
          matchedExisting: 0,
          newInserted: 0,
          ambiguousStaged: 0,
          preservedUserEdits: 0,
          holdingsUpdated: false,
          warning: null,
        },
      },
    };
    const failedHoldingsEntry: ResolvedRelinkEntry = {
      pending: { ...pendingRelink, providerAccountId: "prov-failed", name: "Failed RRSP" },
      targetAccountName: "My RRSP",
      response: {
        action: "link_existing",
        providerAccountId: "prov-failed",
        localAccountId: "acc-2",
        reconciliation: {
          providerReady: false,
          fetched: 0,
          matchedExisting: 0,
          newInserted: 0,
          ambiguousStaged: 0,
          preservedUserEdits: 0,
          holdingsUpdated: false,
          warning: "Holdings refresh failed after relinking. Retry sync to refresh positions.",
        },
      },
    };

    renderList({
      pendingRelinks: [pendingRelink],
      resolvedEntries: [deferredEntry, failedHoldingsEntry],
    });

    // Deferred post-connect summary uses post-connect copy, not "You can connect it now".
    expect(
      screen.getByText("Connected. Your history will update on the next sync."),
    ).toBeInTheDocument();
    // Holdings failure shows only its warning (not contradictory pending copy).
    expect(
      screen.getByText("Holdings refresh failed after relinking. Retry sync to refresh positions."),
    ).toBeInTheDocument();
    expect(
      screen.getAllByText("Connected. Your history will update on the next sync."),
    ).toHaveLength(1);

    // Preview still uses pre-connect copy when broker is not ready.
    fireEvent.click(screen.getByRole("button", { name: "Preview changes" }));
    expect(
      await screen.findByText(
        "Your brokerage is still preparing this account's data. You can connect it now and your history will update on the next sync.",
      ),
    ).toBeInTheDocument();
  });

  it("hides the skip option when in-app connection management is unavailable (legacy v1)", () => {
    renderList({ canManageConnections: false });

    expect(screen.queryByText("Don't import this account")).not.toBeInTheDocument();
    expect(screen.getByText("Add as a separate account")).toBeInTheDocument();
  });

  it("renders post-resolution summary with duplicate review link and RTL-safe layout", () => {
    const resolvedEntry: ResolvedRelinkEntry = {
      pending: pendingRelink,
      targetAccountName: "Old TFSA",
      response: {
        action: "link_existing",
        providerAccountId: "prov-relink-1",
        localAccountId: "acc-archived",
        reconciliation: {
          providerReady: true,
          fetched: 12,
          matchedExisting: 9,
          newInserted: 1,
          ambiguousStaged: 2,
          preservedUserEdits: 3,
          holdingsUpdated: false,
          warning: null,
        },
      },
    };

    renderList({ pendingRelinks: [], resolvedEntries: [resolvedEntry] }, "rtl");

    expect(screen.getByText("Questrade TFSA connected to Old TFSA")).toBeInTheDocument();
    expect(screen.getByText("9 transactions already recorded")).toBeInTheDocument();
    expect(screen.getByText("1 new transaction added")).toBeInTheDocument();
    const reviewLink = screen.getByRole("link", { name: "Review 2 possible duplicates" });
    expect(reviewLink).toHaveAttribute("href", "/activities?account=acc-archived&needsReview=true");
  });

  it("discards stale in-flight preview responses when startDate changes and forwards startDate on confirm", async () => {
    let resolveSlowPreview!: (value: BrokerRelinkPreview) => void;
    mocks.previewBrokerRelink.mockImplementationOnce(
      () =>
        new Promise<BrokerRelinkPreview>((resolve) => {
          resolveSlowPreview = resolve;
        }),
    );
    mocks.resolveBrokerRelink.mockResolvedValue({
      action: "link_existing",
      providerAccountId: "prov-relink-1",
      localAccountId: "acc-archived",
      reconciliation: null,
    });

    renderList();

    // Start preview without a startDate
    fireEvent.click(screen.getByRole("button", { name: "Preview changes" }));
    await waitFor(() => expect(mocks.previewBrokerRelink).toHaveBeenCalledTimes(1));

    // User opens startDate and enters a date before the first preview resolves
    fireEvent.click(
      screen.getByRole("button", {
        name: "Only import transactions after a specific date",
      }),
    );
    fireEvent.change(screen.getByLabelText("Import starting from"), {
      target: { value: "2026-01-15" },
    });

    // Late response from the outdated preview must be ignored
    resolveSlowPreview({
      providerAccountId: "prov-relink-1",
      targetAccountId: "acc-archived",
      targetAccountName: "Old TFSA",
      trackingMode: "TRANSACTIONS",
      providerReady: true,
      readinessMessage: null,
      isArchivedTarget: true,
      replacesActiveConnection: true,
      fetchedActivitiesCount: 99,
      matchedExistingCount: 99,
      newActivitiesCount: 0,
      ambiguousDuplicatesCount: 0,
      preservedUserEditsCount: 0,
      retainedOlderHistoryCount: 0,
      coverageGapWarning: null,
      ambiguousSamples: [],
    });

    await waitFor(() => expect(screen.queryByText("99 transactions already recorded")).toBeNull());
    // Stale preview's replacesActiveConnection=true must not bleed onto the form
    expect(screen.queryByText("Already connected")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Connect account" }));
    await waitFor(() =>
      expect(mocks.resolveBrokerRelink).toHaveBeenCalledWith(
        expect.objectContaining({
          targetAccountId: "acc-archived",
          startDate: "2026-01-15",
        }),
      ),
    );
  });

  it("clears a chosen start date when collapsing the date section and shows holdings copy for unchanged holdings accounts", async () => {
    mocks.resolveBrokerRelink.mockResolvedValue({
      action: "link_existing",
      providerAccountId: "prov-relink-1",
      localAccountId: "acc-archived",
      reconciliation: null,
    });

    const unchangedHoldingsEntry: ResolvedRelinkEntry = {
      pending: { ...pendingRelink, providerAccountId: "prov-hold", name: "Holdings RRSP" },
      targetAccountName: "My Holdings RRSP",
      targetTrackingMode: "HOLDINGS",
      response: {
        action: "link_existing",
        providerAccountId: "prov-hold",
        localAccountId: "acc-hold",
        reconciliation: {
          providerReady: true,
          fetched: 0,
          matchedExisting: 0,
          newInserted: 0,
          ambiguousStaged: 0,
          preservedUserEdits: 0,
          holdingsUpdated: false,
          warning: null,
        },
      },
    };

    renderList({
      pendingRelinks: [pendingRelink],
      resolvedEntries: [unchangedHoldingsEntry],
    });

    expect(
      screen.getByText("Current holdings updated while keeping your past balance history."),
    ).toBeInTheDocument();
    expect(screen.queryByText("0 transactions already recorded")).toBeNull();

    const toggleButton = screen.getByRole("button", {
      name: "Only import transactions after a specific date",
    });
    fireEvent.click(toggleButton);
    fireEvent.change(screen.getByLabelText("Import starting from"), {
      target: { value: "2026-02-01" },
    });
    // Collapsing the section clears the date so a hidden date is never submitted.
    fireEvent.click(toggleButton);

    fireEvent.click(screen.getByRole("button", { name: "Connect account" }));
    await waitFor(() =>
      expect(mocks.resolveBrokerRelink).toHaveBeenCalledWith(
        expect.objectContaining({
          targetAccountId: "acc-archived",
          startDate: undefined,
        }),
      ),
    );
  });
});
