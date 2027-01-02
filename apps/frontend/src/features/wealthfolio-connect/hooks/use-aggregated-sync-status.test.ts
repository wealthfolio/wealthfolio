// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, renderHook } from "@testing-library/react";
import { createElement, type ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { QueryKeys } from "@/lib/query-keys";
import type { Account } from "@/lib/types";
import type { BrokerAccount, BrokerReadinessResponse, BrokerSyncState } from "../types";
import { brokerUi } from "../lib/broker-ui-state.fixture";
import { useAggregatedSyncStatus } from "./use-aggregated-sync-status";

const context = vi.hoisted(() => ({
  isConnected: true,
  isEnabled: true,
  isInitializing: false,
  isLoadingUserInfo: false,
  isSessionUnavailable: false,
  error: null as string | null,
  userInfo: null as unknown,
  brokerReadiness: undefined as BrokerReadinessResponse | undefined,
  syncStates: [] as BrokerSyncState[],
}));
vi.mock("../providers/wealthfolio-connect-provider", () => ({
  useWealthfolioConnect: () => context,
}));
vi.mock("./use-sync-states", () => ({
  useSyncStates: () => ({ data: context.syncStates, isLoading: false }),
}));
vi.mock("./use-broker-readiness", async () => {
  const actual =
    await vi.importActual<typeof import("./use-broker-readiness")>("./use-broker-readiness");
  return {
    ...actual,
    useBrokerReadiness: () => ({ data: context.brokerReadiness, isLoading: false }),
  };
});
afterEach(() => {
  cleanup();
  context.isConnected = true;
  context.isEnabled = true;
  context.userInfo = null;
  context.isInitializing = false;
  context.isLoadingUserInfo = false;
  context.isSessionUnavailable = false;
  context.error = null;
  context.brokerReadiness = undefined;
  context.syncStates = [];
});

describe("subscription navigation status", () => {
  it.each([null, "canceled", "unpaid", "paused", "unknown"])(
    "distinguishes signed-in status %s from signed out",
    (status) => {
      context.userInfo = { team: { subscription_status: status } };
      const { result } = renderHook(useAggregatedSyncStatus);
      expect(result.current.status).toBe("subscription_required");
    },
  );

  it("shows subscription required when the account has no team", () => {
    context.userInfo = { team: null };
    const { result } = renderHook(useAggregatedSyncStatus);
    expect(result.current.status).toBe("subscription_required");
  });

  it.each(["active", "trialing", "past_due"])("preserves active status %s", (status) => {
    context.userInfo = { team: { subscription_status: status, plan: "basic" } };
    const { result } = renderHook(useAggregatedSyncStatus);
    expect(result.current.status).toBe("idle");
  });

  it("does not infer an inactive subscription before user info is available", () => {
    const { result } = renderHook(useAggregatedSyncStatus);
    expect(result.current.status).toBe("restoring");
  });

  it("shows restoring while session restoration is pending", () => {
    context.isConnected = false;
    context.isInitializing = true;
    const { result } = renderHook(useAggregatedSyncStatus);
    expect(result.current.status).toBe("restoring");
  });

  it("shows unavailable for retained credentials after a transient restore failure", () => {
    context.isConnected = false;
    context.isSessionUnavailable = true;
    const { result } = renderHook(useAggregatedSyncStatus);
    expect(result.current.status).toBe("unavailable");
  });

  it("keeps user-info failure distinct from sign-out or subscription purchase", () => {
    context.error = "Account details unavailable";
    const { result } = renderHook(useAggregatedSyncStatus);
    expect(result.current.status).toBe("unavailable");
  });

  it.each(["isConnected", "isEnabled"] as const)(
    "keeps disconnected status when %s is false",
    (key) => {
      context[key] = false;
      context.userInfo = { team: { subscription_status: null } };
      const { result } = renderHook(useAggregatedSyncStatus);
      expect(result.current.status).toBe("not_connected");
    },
  );

  it("elevates idle broker sync to needs_review when broker readiness needs attention", () => {
    context.userInfo = { team: { subscription_status: "active", plan: "essentials" } };
    context.brokerReadiness = {
      uiState: brokerUi({ connectAction: "blocked", message: "upgrade", launchPrompt: "optional" }),
      status: null,
      hasLocalDeviceTrust: true,
      hasStagedTrustReset: false,
      silentUpgradeCompleted: false,
    };
    const { result } = renderHook(useAggregatedSyncStatus);
    expect(result.current.status).toBe("needs_review");
    expect(result.current.hasIssues).toBe(true);
    expect(result.current.issueCount).toBe(0);
  });

  it("keeps status neutral (idle) when the only NEEDS_REVIEW state is waiting for broker initial sync", () => {
    context.userInfo = { team: { subscription_status: "active", plan: "essentials" } };
    context.syncStates = [
      {
        accountId: "acc-1",
        provider: "SNAPTRADE",
        syncStatus: "NEEDS_REVIEW",
        lastError: "Holdings synced, but activity sync needs attention.",
      } as BrokerSyncState,
    ];

    const client = new QueryClient();
    client.setQueryData<Account[]>(
      [QueryKeys.ACCOUNTS, false],
      [{ id: "acc-1", name: "My TFSA", providerAccountId: "prov-1" } as Account],
    );
    client.setQueryData<BrokerAccount[]>(
      [QueryKeys.BROKER_ACCOUNTS],
      [
        {
          id: "prov-1",
          sync_enabled: true,
          is_paper: false,
          shared_with_household: false,
          sync_status: { transactions: { initial_sync_completed: false } },
        } as BrokerAccount,
      ],
    );

    const wrapper = ({ children }: { children: ReactNode }) =>
      createElement(QueryClientProvider, { client }, children);

    const { result } = renderHook(useAggregatedSyncStatus, { wrapper });
    expect(result.current.status).toBe("idle");
    expect(result.current.hasIssues).toBe(false);
    expect(result.current.issueCount).toBe(0);
  });

  it("falls back to preparing error text when broker accounts are not cached yet", () => {
    context.userInfo = { team: { subscription_status: "active", plan: "essentials" } };
    context.syncStates = [
      {
        accountId: "acc-1",
        provider: "SNAPTRADE",
        syncStatus: "NEEDS_REVIEW",
        lastError: "Activity sync deferred: Provider transaction sync is still preparing",
      } as BrokerSyncState,
    ];

    const { result } = renderHook(useAggregatedSyncStatus);
    expect(result.current.status).toBe("idle");
    expect(result.current.hasIssues).toBe(false);
    expect(result.current.issueCount).toBe(0);
  });
});
