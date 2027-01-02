import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { HouseholdSharedNetWorthView } from "@/adapters";
import HouseholdSharingPage from "./household-sharing-page";
import { HouseholdSharingSummaryCard } from "../components/household-sharing-summary-card";

const mockAdapters = vi.hoisted(() => ({
  getHouseholdSharedNetWorth: vi.fn(),
  startHouseholdPartnerPairing: vi.fn(),
  claimHouseholdPartnerPairing: vi.fn(),
  pollHouseholdPartnerPairing: vi.fn(),
  updateHouseholdSharedAccounts: vi.fn(),
  publishHouseholdSharedBalances: vi.fn(),
  revokeHouseholdShareGrant: vi.fn(),
}));

vi.mock("@/adapters", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/adapters")>();
  return {
    ...actual,
    ...mockAdapters,
  };
});

vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, params?: Record<string, unknown>) =>
      params ? `${key}:${JSON.stringify(params)}` : key,
  }),
  Trans: ({ i18nKey }: { i18nKey: string }) => i18nKey,
}));

vi.mock("@wealthfolio/ui", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@wealthfolio/ui")>();
  return {
    ...actual,
    useAmountFormatting: () => ({
      formatAmount: (val: number, currency: string) => `${currency} ${val.toFixed(2)}`,
    }),
    useLocalizationSettings: () => ({
      locale: "en-US",
      uiLocale: "en",
    }),
  };
});

function createQueryClient() {
  return new QueryClient({
    defaultOptions: {
      queries: { retry: false },
      mutations: { retry: false },
    },
  });
}

function sampleView(
  overrides: Partial<HouseholdSharedNetWorthView> = {},
): HouseholdSharedNetWorthView {
  return {
    enabled: true,
    eligiblePlan: true,
    householdId: "11111111-1111-4111-8111-111111111111",
    currentUserId: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
    currentDeviceId: "dddddddd-dddd-4ddd-8ddd-dddddddddddd",
    isDeviceTrusted: true,
    displayCurrency: "USD",
    totalSharedNetWorth: "2250",
    ownSharedSubtotal: "1000",
    partnerSharedSubtotal: "-250",
    jointSharedSubtotal: "1500",
    hasPartialValues: true,
    hasMissingFx: true,
    members: [
      {
        id: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
        fullName: "Alice",
        email: "alice@example.com",
        avatarUrl: null,
        teamRole: "owner",
        isCurrentUser: true,
        hasTrustedDevice: true,
      },
      {
        id: "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
        fullName: "Bob",
        email: "bob@example.com",
        avatarUrl: null,
        teamRole: "member",
        isCurrentUser: false,
        hasTrustedDevice: true,
      },
    ],
    outgoingGrants: [
      {
        grantId: "g-out",
        direction: "outgoing",
        state: "active",
        peerUserId: "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
        peerName: "Bob",
        peerEmail: "bob@example.com",
        isCurrentDeviceBound: true,
        currentRevision: 2,
        hasSnapshot: true,
        lastPublishedAt: "2027-01-02T04:00:00Z",
        isStale: false,
        awaitingFirstPublish: false,
        missingKey: false,
        decryptionError: null,
        configuredAccounts: [
          {
            localAccountId: "acc-1",
            sharedAccountId: "s-1",
            label: "Alice Checking",
            ownership: "owner",
          },
        ],
        accounts: [
          {
            grantId: "g-out",
            direction: "outgoing",
            ownerUserId: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
            ownerName: "Alice",
            sharedAccountId: "s-1",
            label: "Alice Checking",
            accountType: "CASH",
            ownership: "owner",
            currency: "USD",
            nativeNetValue: "1000",
            convertedNetValue: "1000",
            displayCurrency: "USD",
            fxUnavailable: false,
            valuationStatus: "complete",
            valuedAt: "2027-01-02T04:00:00Z",
            sourceAsOf: "2027-01-02T03:00:00Z",
            isStale: false,
          },
        ],
        pairingSessionId: null,
        pairingStatus: null,
        pairingExpiresAt: null,
      },
    ],
    incomingGrants: [
      {
        grantId: "g-in",
        direction: "incoming",
        state: "active",
        peerUserId: "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
        peerName: "Bob",
        peerEmail: "bob@example.com",
        isCurrentDeviceBound: true,
        currentRevision: 1,
        hasSnapshot: true,
        lastPublishedAt: "2027-01-02T04:00:00Z",
        isStale: false,
        awaitingFirstPublish: false,
        missingKey: false,
        decryptionError: null,
        configuredAccounts: [],
        accounts: [
          {
            grantId: "g-in",
            direction: "incoming",
            ownerUserId: "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
            ownerName: "Bob",
            sharedAccountId: "s-2",
            label: "Bob Card",
            accountType: "CREDIT_CARD",
            ownership: "owner",
            currency: "USD",
            nativeNetValue: "-250",
            convertedNetValue: "-250",
            displayCurrency: "USD",
            fxUnavailable: false,
            valuationStatus: "complete",
            valuedAt: "2027-01-02T04:00:00Z",
            sourceAsOf: null,
            isStale: false,
          },
          {
            grantId: "g-in",
            direction: "incoming",
            ownerUserId: "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
            ownerName: "Bob",
            sharedAccountId: "s-3",
            label: "Bob EUR Cash",
            accountType: "CASH",
            ownership: "owner",
            currency: "EUR",
            nativeNetValue: "500",
            convertedNetValue: null,
            displayCurrency: "USD",
            fxUnavailable: true,
            valuationStatus: "complete",
            valuedAt: "2027-01-02T04:00:00Z",
            sourceAsOf: null,
            isStale: false,
          },
        ],
        pairingSessionId: null,
        pairingStatus: null,
        pairingExpiresAt: null,
      },
    ],
    eligibleAccounts: [
      {
        id: "acc-1",
        name: "Checking",
        accountType: "CASH",
        currency: "USD",
        group: "Cash",
        isBrokerConnected: false,
        suggestedFromLegacy: false,
        currentNetValue: "1000",
        valuationStatus: "complete",
        valuedAt: "2027-01-02T04:00:00Z",
        sourceAsOf: null,
      },
      {
        id: "acc-2",
        name: "Legacy Broker",
        accountType: "SECURITIES",
        currency: "USD",
        group: "Investments",
        isBrokerConnected: true,
        suggestedFromLegacy: true,
        currentNetValue: "5000",
        valuationStatus: "complete",
        valuedAt: "2027-01-02T04:00:00Z",
        sourceAsOf: null,
      },
    ],
    ...overrides,
  };
}

describe("HouseholdSharingPage and summary card", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("renders Shared Net Worth totals, subtotals, credit card sign, and missing FX badge", async () => {
    mockAdapters.getHouseholdSharedNetWorth.mockResolvedValue(sampleView());

    render(
      <QueryClientProvider client={createQueryClient()}>
        <MemoryRouter>
          <HouseholdSharingPage />
        </MemoryRouter>
      </QueryClientProvider>,
    );

    expect(await screen.findByText("USD 2250.00")).toBeInTheDocument();
    expect(screen.getAllByText("USD 1000.00").length).toBeGreaterThan(0);
    expect(screen.getAllByText("USD -250.00").length).toBeGreaterThan(0);
    expect(screen.getByText("USD 1500.00")).toBeInTheDocument();
    expect(screen.getByText("Alice Checking")).toBeInTheDocument();
    expect(screen.getByText("Bob Card")).toBeInTheDocument();
    expect(screen.getByText("Bob EUR Cash")).toBeInTheDocument();
    expect(screen.getByText("EUR 500.00")).toBeInTheDocument();
    expect(screen.getAllByText("connect:householdSharing.status.missingFx").length).toBeGreaterThan(
      0,
    );
  });

  it("opens edit dialog with legacy suggestion badge and submits narrowed selection", async () => {
    const user = userEvent.setup();
    mockAdapters.getHouseholdSharedNetWorth.mockResolvedValue(sampleView());
    mockAdapters.updateHouseholdSharedAccounts.mockResolvedValue({
      grantId: "g-out",
      revision: 3,
      publishedAt: "2027-01-02T05:00:00Z",
      accountCount: 1,
    });

    render(
      <QueryClientProvider client={createQueryClient()}>
        <MemoryRouter>
          <HouseholdSharingPage />
        </MemoryRouter>
      </QueryClientProvider>,
    );

    const editBtn = await screen.findByRole("button", {
      name: "connect:householdSharing.actions.editAccounts",
    });
    await user.click(editBtn);

    expect(
      await screen.findByText("connect:householdSharing.manageDialog.previouslyShared"),
    ).toBeInTheDocument();

    const saveBtn = screen.getByRole("button", {
      name: "connect:householdSharing.manageDialog.saveButton",
    });
    await user.click(saveBtn);

    await waitFor(() => {
      expect(mockAdapters.updateHouseholdSharedAccounts).toHaveBeenCalledWith("g-out", [
        {
          localAccountId: "acc-1",
          label: "Alice Checking",
          ownership: "owner",
        },
      ]);
    });
  });

  it("hides summary card when feature is disabled or plan is ineligible without grants", async () => {
    mockAdapters.getHouseholdSharedNetWorth.mockResolvedValue(
      sampleView({
        enabled: false,
        eligiblePlan: false,
        outgoingGrants: [],
        incomingGrants: [],
      }),
    );

    const { container } = render(
      <QueryClientProvider client={createQueryClient()}>
        <MemoryRouter>
          <HouseholdSharingSummaryCard />
        </MemoryRouter>
      </QueryClientProvider>,
    );

    await waitFor(() => {
      expect(mockAdapters.getHouseholdSharedNetWorth).toHaveBeenCalled();
    });
    expect(container.querySelector('[data-testid="household-sharing-summary-card"]')).toBeNull();
  });

  it("shows summary card with Shared Net Worth link when enabled on eligible plan", async () => {
    mockAdapters.getHouseholdSharedNetWorth.mockResolvedValue(sampleView());

    render(
      <QueryClientProvider client={createQueryClient()}>
        <MemoryRouter>
          <HouseholdSharingSummaryCard />
        </MemoryRouter>
      </QueryClientProvider>,
    );

    expect(await screen.findByTestId("household-sharing-summary-card")).toBeInTheDocument();
    expect(
      screen.getByRole("link", { name: /connect:householdSharing\.summaryCard\.openButton/ }),
    ).toHaveAttribute("href", "/connect/household");
  });

  it("allows revoking an existing grant even when the household plan has lapsed", async () => {
    const user = userEvent.setup();
    mockAdapters.getHouseholdSharedNetWorth.mockResolvedValue(
      sampleView({
        eligiblePlan: false,
        incomingGrants: [],
      }),
    );
    mockAdapters.revokeHouseholdShareGrant.mockResolvedValue(undefined);

    render(
      <QueryClientProvider client={createQueryClient()}>
        <MemoryRouter>
          <HouseholdSharingPage />
        </MemoryRouter>
      </QueryClientProvider>,
    );

    expect(
      await screen.findByText("connect:householdSharing.planRequiredTitle"),
    ).toBeInTheDocument();
    const stopBtn = screen.getByRole("button", {
      name: "connect:householdSharing.actions.stopSharing",
    });
    await user.click(stopBtn);

    const confirmBtn = await screen.findByRole("button", {
      name: "connect:householdSharing.revoke.confirmButton",
    });
    await user.click(confirmBtn);

    await waitFor(() => {
      expect(mockAdapters.revokeHouseholdShareGrant).toHaveBeenCalledWith("g-out", "user_revoked");
    });
  });

  it("opens claim invite dialog and submits a partner invite token", async () => {
    const user = userEvent.setup();
    mockAdapters.getHouseholdSharedNetWorth.mockResolvedValue(sampleView({ incomingGrants: [] }));
    mockAdapters.claimHouseholdPartnerPairing.mockResolvedValue({
      grantId: "g-new",
      sessionId: "sess-1",
      ownerUserId: "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
      ownerName: "Bob",
      ownerEmail: "bob@example.com",
      status: "claimed",
      expiresAt: "2027-01-02T05:10:00Z",
    });
    mockAdapters.pollHouseholdPartnerPairing.mockResolvedValue({
      grantId: "g-new",
      sessionId: "sess-1",
      status: "completed",
      grantState: "active",
      activated: true,
      peerName: "Bob",
      peerEmail: "bob@example.com",
      peerDeviceName: "Bob Mac",
      peerDevicePlatform: "mac",
      expiresAt: "2027-01-02T05:10:00Z",
    });

    render(
      <QueryClientProvider client={createQueryClient()}>
        <MemoryRouter>
          <HouseholdSharingPage />
        </MemoryRouter>
      </QueryClientProvider>,
    );

    const buttons = await screen.findAllByRole("button", {
      name: "connect:householdSharing.actions.enterInviteCode",
    });
    await user.click(buttons[0]);

    const input = await screen.findByLabelText("connect:householdSharing.claimDialog.codeLabel");
    await user.type(input, "wf-share-v1:11111111-1111-4111-8111-111111111111:AAAA");

    const submitBtn = screen.getByRole("button", {
      name: "connect:householdSharing.claimDialog.submitButton",
    });
    await user.click(submitBtn);

    await waitFor(() => {
      expect(mockAdapters.claimHouseholdPartnerPairing).toHaveBeenCalledWith(
        "wf-share-v1:11111111-1111-4111-8111-111111111111:AAAA",
      );
    });
  });
});
