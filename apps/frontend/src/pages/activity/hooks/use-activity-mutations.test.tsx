import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, renderHook } from "@testing-library/react";
import type { ReactNode } from "react";
import { toast } from "sonner";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ActivityType } from "@/lib/constants";
import type { ActivityDetails } from "@/lib/types";
import { useActivityMutations } from "./use-activity-mutations";

const adapterMocks = vi.hoisted(() => ({
  createActivity: vi.fn(),
  updateActivity: vi.fn(),
  deleteActivity: vi.fn(),
  linkTransferActivities: vi.fn(),
  saveActivities: vi.fn(),
  unlinkTransferActivities: vi.fn(),
  getTransferPairForActivity: vi.fn(),
  logger: { error: vi.fn() },
}));

vi.mock("@/adapters", () => adapterMocks);
vi.mock("sonner", () => ({
  toast: {
    error: vi.fn(),
    success: vi.fn(),
  },
}));

function createWrapper() {
  const queryClient = new QueryClient({
    defaultOptions: {
      queries: { retry: false },
      mutations: { retry: false },
    },
  });

  return function Wrapper({ children }: { children: ReactNode }) {
    return <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>;
  };
}

describe("useActivityMutations", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    adapterMocks.createActivity.mockResolvedValue({ id: "activity-created" });
    adapterMocks.updateActivity.mockResolvedValue({ id: "activity-updated" });
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it.each([ActivityType.TRANSFER_OUT, ActivityType.TRANSFER_IN])(
    "duplicates a whole same-account FX pair from %s",
    async (activityType) => {
      const transferOut = {
        id: "out",
        accountId: "a",
        activityType: ActivityType.TRANSFER_OUT,
        amount: "100",
        currency: "USD",
        notes: "Sent",
      };
      const transferIn = {
        id: "in",
        accountId: "a",
        activityType: ActivityType.TRANSFER_IN,
        amount: "92.12345678",
        currency: "EUR",
        notes: "Received",
      };
      adapterMocks.getTransferPairForActivity.mockResolvedValue({ transferOut, transferIn });
      adapterMocks.saveActivities.mockResolvedValue({
        created: [transferOut, transferIn],
        errors: [],
      });
      const { result } = renderHook(() => useActivityMutations(), { wrapper: createWrapper() });
      await act(async () => {
        await result.current.duplicateActivityMutation.mutateAsync({
          id: activityType === ActivityType.TRANSFER_OUT ? "out" : "in",
          activityType,
          accountId: "a",
          sourceGroupId: "old-group",
          metadata: { flow: { is_external: false } },
          date: new Date().toISOString(),
          amount: "100",
          currency: "USD",
          quantity: null,
          unitPrice: null,
          fee: null,
          createdAt: new Date().toISOString(),
          updatedAt: new Date().toISOString(),
          assetId: "",
          assetSymbol: "CASH",
          accountName: "Account",
          accountCurrency: "USD",
          needsReview: false,
        } as ActivityDetails);
      });
      const creates = adapterMocks.saveActivities.mock.calls[0][0].creates;
      expect(creates).toHaveLength(2);
      expect(creates[0]).toMatchObject({ amount: "100", currency: "USD", comment: "Sent" });
      expect(creates[1]).toMatchObject({
        amount: "92.12345678",
        currency: "EUR",
        comment: "Received",
      });
      expect(creates[0].sourceGroupId).toBe(creates[1].sourceGroupId);
      expect(creates[0].sourceGroupId).not.toBe("old-group");
      expect(creates[0].idempotencyKey).not.toBe(creates[1].idempotencyKey);
      expect(creates[0].activityDate).toEqual(creates[1].activityDate);
      expect(adapterMocks.createActivity).not.toHaveBeenCalled();
    },
  );

  it("keeps the fee and tax lines of a duplicated same-account FX pair (#2747)", async () => {
    const charges = [
      { category: "fee", label: "FX fee", amount: "2" },
      { category: "tax", label: "Levy", amount: "0.5" },
    ];
    const transferOut = {
      id: "out",
      accountId: "a",
      activityType: ActivityType.TRANSFER_OUT,
      amount: "100",
      fee: "2",
      tax: "0.5",
      currency: "USD",
      metadata: { flow: { is_external: false }, charges, mapping_reasons: ["x"] },
    };
    const transferIn = {
      id: "in",
      accountId: "a",
      activityType: ActivityType.TRANSFER_IN,
      amount: "92",
      currency: "EUR",
      metadata: { flow: { is_external: false } },
    };
    adapterMocks.getTransferPairForActivity.mockResolvedValue({ transferOut, transferIn });
    adapterMocks.saveActivities.mockResolvedValue({
      created: [transferOut, transferIn],
      errors: [],
    });
    const { result } = renderHook(() => useActivityMutations(), { wrapper: createWrapper() });
    await act(async () => {
      await result.current.duplicateActivityMutation.mutateAsync({
        ...transferOut,
        sourceGroupId: "old-group",
        assetId: "",
        assetSymbol: "CASH",
      } as unknown as ActivityDetails);
    });
    const creates = adapterMocks.saveActivities.mock.calls[0][0].creates;
    expect(creates[0]).toMatchObject({
      fee: "2",
      tax: "0.5",
      metadata: { flow: { is_external: false }, charges },
    });
    expect(creates[0].metadata).not.toHaveProperty("mapping_reasons");
    expect(creates[1].metadata).toEqual({ flow: { is_external: false } });
  });

  it("keeps the fee and tax lines of a duplicated trade (#2747)", async () => {
    const charges = [
      { category: "fee", label: "Brokerage", amount: "5" },
      { category: "tax", label: "Stamp duty", amount: "1.25" },
    ];
    const { result } = renderHook(() => useActivityMutations(), { wrapper: createWrapper() });
    await act(async () => {
      await result.current.duplicateActivityMutation.mutateAsync({
        id: "buy-1",
        accountId: "acc-1",
        activityType: ActivityType.BUY,
        assetId: "AAPL",
        assetSymbol: "AAPL",
        quantity: "10",
        unitPrice: "100",
        amount: "1000",
        fee: "5",
        tax: "1.25",
        currency: "USD",
        metadata: { charges, mapping_reasons: ["x"] },
      } as unknown as ActivityDetails);
    });
    expect(adapterMocks.createActivity).toHaveBeenCalledExactlyOnceWith(
      expect.objectContaining({ fee: "5", tax: "1.25", metadata: { charges } }),
    );
  });

  it("duplicates a single leg, without its group, when the group resolves to no pair", async () => {
    adapterMocks.getTransferPairForActivity.mockResolvedValue(null);
    const { result } = renderHook(() => useActivityMutations(), { wrapper: createWrapper() });
    await act(async () => {
      await result.current.duplicateActivityMutation.mutateAsync({
        id: "out",
        accountId: "acc-1",
        activityType: ActivityType.TRANSFER_OUT,
        sourceGroupId: "missing",
        amount: "100",
        currency: "USD",
      } as ActivityDetails);
    });
    expect(adapterMocks.saveActivities).not.toHaveBeenCalled();
    expect(adapterMocks.createActivity).toHaveBeenCalledTimes(1);
    expect(adapterMocks.createActivity.mock.calls[0][0]).not.toHaveProperty("sourceGroupId");
  });

  it("never duplicates just one leg when the lookup returns another pair", async () => {
    adapterMocks.getTransferPairForActivity.mockResolvedValue({
      transferOut: { id: "other-out" },
      transferIn: { id: "other-in" },
    });
    const { result } = renderHook(() => useActivityMutations(), { wrapper: createWrapper() });
    await act(async () => {
      await expect(
        result.current.duplicateActivityMutation.mutateAsync({
          id: "out",
          activityType: ActivityType.TRANSFER_OUT,
          sourceGroupId: "missing",
        } as ActivityDetails),
      ).rejects.toThrow("unresolved");
    });
    expect(adapterMocks.createActivity).not.toHaveBeenCalled();
    expect(adapterMocks.saveActivities).not.toHaveBeenCalled();
  });

  it.each(["Original notes\nSecond line", "", undefined])(
    "duplicates with today's date and preserves notes %j",
    async (comment) => {
      vi.useFakeTimers({ toFake: ["Date"] });
      const now = new Date(2026, 9, 8, 23, 30);
      vi.setSystemTime(now);
      const source = {
        id: "activity-original",
        accountId: "acc-1",
        activityType: ActivityType.DEPOSIT,
        date: "2024-01-15T10:00:00Z",
        amount: "100",
        currency: "USD",
        comment,
      } as ActivityDetails;
      const { result } = renderHook(() => useActivityMutations(), { wrapper: createWrapper() });

      await act(async () => {
        await result.current.duplicateActivityMutation.mutateAsync(source);
      });

      expect(adapterMocks.createActivity).toHaveBeenCalledExactlyOnceWith(
        expect.objectContaining({
          activityDate: now,
          comment,
          accountId: source.accountId,
          amount: source.amount,
        }),
      );
      expect(source.date).toBe("2024-01-15T10:00:00Z");
      expect(source.comment).toBe(comment);
      expect(adapterMocks.updateActivity).not.toHaveBeenCalled();
    },
  );

  it("does not send a stale selected asset id after the symbol is cleared", async () => {
    const { result } = renderHook(() => useActivityMutations(), { wrapper: createWrapper() });

    await act(async () => {
      await result.current.addActivityMutation.mutateAsync({
        accountId: "acc-1",
        activityType: "TRANSFER_IN",
        activityDate: new Date("2026-04-30T16:00:00Z"),
        amount: 1000,
        currency: "USD",
        assetId: "",
        existingAssetId: "asset-stale",
        exchangeMic: "XNAS",
        symbolQuoteCcy: "USD",
        symbolInstrumentType: "EQUITY",
      } as any);
    });

    expect(adapterMocks.createActivity).toHaveBeenCalledWith(
      expect.objectContaining({
        asset: undefined,
      }),
    );
  });

  it("falls back to the current asset id when mobile edit has no selected search id", async () => {
    const { result } = renderHook(() => useActivityMutations(), { wrapper: createWrapper() });

    await act(async () => {
      await result.current.updateActivityMutation.mutateAsync({
        id: "activity-1",
        accountId: "acc-1",
        activityType: "BUY",
        activityDate: new Date("2026-04-30T16:00:00Z"),
        quantity: 1,
        unitPrice: 250,
        currency: "USD",
        assetId: "TSLA",
        currentAssetId: "asset-tsla",
      } as any);
    });

    const payload = adapterMocks.updateActivity.mock.calls[0][0];
    expect(payload).not.toHaveProperty("needsReview");
    expect(payload).not.toHaveProperty("status");
    expect(payload).toEqual(
      expect.objectContaining({
        asset: expect.objectContaining({
          id: "asset-tsla",
          symbol: "TSLA",
        }),
      }),
    );
  });

  it("sends an explicit empty asset patch when an edit clears the asset", async () => {
    const { result } = renderHook(() => useActivityMutations(), { wrapper: createWrapper() });

    await act(async () => {
      await result.current.updateActivityMutation.mutateAsync({
        id: "adjustment-1",
        accountId: "acc-1",
        activityType: ActivityType.ADJUSTMENT,
        activityDate: new Date("2026-04-30T16:00:00Z"),
        amount: 25,
        currency: "USD",
        currentAssetId: "asset-aapl",
        clearAsset: true,
      } as any);
    });

    expect(adapterMocks.updateActivity).toHaveBeenCalledWith(
      expect.objectContaining({ asset: {} }),
    );
  });

  it("ignores stale selected asset id for option identities", async () => {
    const { result } = renderHook(() => useActivityMutations(), { wrapper: createWrapper() });

    await act(async () => {
      await result.current.addActivityMutation.mutateAsync({
        accountId: "acc-1",
        activityType: "BUY",
        activityDate: new Date("2026-04-30T16:00:00Z"),
        quantity: 1,
        unitPrice: 10,
        currency: "USD",
        assetId: "AAPL260116C00250000",
        existingAssetId: "asset-aapl-stock",
        symbolInstrumentType: "OPTION",
      } as any);
    });

    expect(adapterMocks.createActivity).toHaveBeenCalledWith(
      expect.objectContaining({
        asset: expect.objectContaining({
          id: undefined,
          symbol: "AAPL260116C00250000",
          instrumentType: "OPTION",
        }),
      }),
    );
  });

  it("does not copy derived amounts when duplicating price-bearing activities", async () => {
    const { result } = renderHook(() => useActivityMutations(), { wrapper: createWrapper() });

    await act(async () => {
      await result.current.duplicateActivityMutation.mutateAsync({
        id: "activity-1",
        accountId: "acc-1",
        activityType: "BUY",
        date: "2026-04-30T16:00:00Z",
        assetId: "asset-aapl",
        assetSymbol: "AAPL",
        exchangeMic: "XNAS",
        quantity: 2,
        unitPrice: 100,
        amount: 200,
        fee: 0,
        currency: "USD",
      } as any);
    });

    expect(adapterMocks.createActivity).toHaveBeenCalledWith(
      expect.objectContaining({
        amount: undefined,
        quantity: 2,
        unitPrice: 100,
      }),
    );
  });

  it.each([true, false])(
    "preserves only an explicit %s performance boundary when duplicating",
    async (isExternal) => {
      const { result } = renderHook(() => useActivityMutations(), { wrapper: createWrapper() });

      await act(async () => {
        await result.current.duplicateActivityMutation.mutateAsync({
          id: "activity-1",
          accountId: "acc-1",
          activityType: ActivityType.CREDIT,
          subtype: "REIMBURSEMENT",
          date: "2026-04-30T16:00:00Z",
          amount: "100",
          currency: "USD",
          metadata: {
            raw_type: "merchant_refund",
            flow: { confidence: 0.9, is_external: isExternal },
          },
        } as any);
      });

      expect(adapterMocks.createActivity).toHaveBeenCalledWith(
        expect.objectContaining({
          subtype: "REIMBURSEMENT",
          metadata: { flow: { is_external: isExternal } },
        }),
      );
    },
  );

  it("copies bond trade amounts when duplicating buy and sell activities", async () => {
    const { result } = renderHook(() => useActivityMutations(), { wrapper: createWrapper() });
    const bondActivity = (
      activityType: typeof ActivityType.BUY | typeof ActivityType.SELL,
    ): ActivityDetails => ({
      id: "activity-1",
      accountId: "acc-1",
      accountName: "Taxable",
      accountCurrency: "CAD",
      activityType,
      date: "2026-04-30T16:00:00Z",
      assetId: "asset-bond",
      assetSymbol: "CA135087Q988",
      assetName: "Canada Bond",
      exchangeMic: "XTSE",
      instrumentType: "BOND",
      quantity: "1000",
      unitPrice: "99",
      amount: "990",
      fee: "0",
      currency: "CAD",
      needsReview: false,
      createdAt: "2026-04-30T16:00:00Z",
      updatedAt: "2026-04-30T16:00:00Z",
    });

    await act(async () => {
      await result.current.duplicateActivityMutation.mutateAsync(bondActivity(ActivityType.BUY));
      await result.current.duplicateActivityMutation.mutateAsync(bondActivity(ActivityType.SELL));
    });

    expect(adapterMocks.createActivity).toHaveBeenNthCalledWith(
      1,
      expect.objectContaining({
        activityType: ActivityType.BUY,
        amount: "990",
        quantity: "1000",
        unitPrice: "99",
      }),
    );
    expect(adapterMocks.createActivity).toHaveBeenNthCalledWith(
      2,
      expect.objectContaining({
        activityType: ActivityType.SELL,
        amount: "990",
        quantity: "1000",
        unitPrice: "99",
      }),
    );
  });

  const fundedBuy = {
    accountId: "acc-1",
    activityType: ActivityType.BUY,
    activityDate: "2026-03-19T00:00:00.000Z",
    assetId: "AAPL260417C00150000",
    quantity: 2,
    unitPrice: 3,
    fee: 1,
    tax: 2,
    currency: "USD",
    symbolInstrumentType: "OPTION",
    includeCashDeposit: true,
  };

  const savedBuy = { id: "buy-1", accountId: "acc-1", amount: "63", currency: "USD" };

  it("deposits the amount the backend stored for a funded buy", async () => {
    adapterMocks.createActivity.mockResolvedValueOnce(savedBuy);
    const { result } = renderHook(() => useActivityMutations(), { wrapper: createWrapper() });

    await act(async () => {
      await result.current.addActivityMutation.mutateAsync(fundedBuy as never);
    });

    expect(adapterMocks.createActivity).toHaveBeenNthCalledWith(
      2,
      expect.objectContaining({
        activityType: ActivityType.DEPOSIT,
        activityDate: fundedBuy.activityDate,
        amount: "63",
        currency: "USD",
        idempotencyKey: "funded-buy-deposit:buy-1",
      }),
    );
  });

  it.each([
    ["100.01", "1.35", "135.0135"],
    ["1.00000001", "1.35", "1.3500000135"],
    ["999999999.99999999", "1.37", "1369999999.9999999863"],
  ])(
    "deposits %s at rate %s unrounded in the account currency",
    async (amount, fxRate, deposited) => {
      adapterMocks.createActivity.mockResolvedValueOnce({ ...savedBuy, amount, fxRate });
      const { result } = renderHook(() => useActivityMutations(), { wrapper: createWrapper() });

      await act(async () => {
        await result.current.addActivityMutation.mutateAsync({
          ...fundedBuy,
          accountCurrency: "CAD",
        } as never);
      });

      expect(adapterMocks.createActivity).toHaveBeenNthCalledWith(
        2,
        expect.objectContaining({ amount: deposited, currency: "CAD", fxRate: undefined }),
      );
    },
  );

  it("keeps the saved buy when its deposit fails", async () => {
    adapterMocks.createActivity
      .mockResolvedValueOnce(savedBuy)
      .mockRejectedValueOnce(new Error("Rejected"));
    const { result } = renderHook(() => useActivityMutations(), { wrapper: createWrapper() });

    await act(async () => {
      await expect(
        result.current.addActivityMutation.mutateAsync(fundedBuy as never),
      ).resolves.toEqual(savedBuy);
    });
    expect(toast.error).toHaveBeenCalled();
  });
});

vi.mock("@/features/spending/components/activity-split-review-provider", () => ({
  useActivitySplitReview: () => async (updates: unknown[]) => updates,
  useInternalTransferPairSplitReview: () => async (request: unknown) => request,
  isActivityEditCancelled: () => false,
}));
