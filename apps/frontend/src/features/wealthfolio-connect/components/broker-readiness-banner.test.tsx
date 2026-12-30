import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { BrokerReadinessResponse } from "../types";
import { BrokerReadinessBanner } from "./broker-readiness-banner";

const brokerServiceMocks = vi.hoisted(() => ({
  upgradeBrokerVault: vi.fn(),
  toastSuccess: vi.fn(),
  toastError: vi.fn(),
}));

vi.mock("../services/broker-service", () => ({
  upgradeBrokerVault: brokerServiceMocks.upgradeBrokerVault,
}));

vi.mock("@wealthfolio/ui/components/ui/use-toast", () => ({
  toast: {
    success: brokerServiceMocks.toastSuccess,
    error: brokerServiceMocks.toastError,
  },
}));

vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

function renderBanner(
  readinessResponse: BrokerReadinessResponse | null,
  options?: {
    direction?: "ltr" | "rtl";
    isReadinessError?: boolean;
    onRetryReadiness?: () => void;
    onSetUpDeviceTrust?: () => void;
    onRequestReauth?: () => void;
    onOpenSettings?: () => void;
  },
) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <div dir={options?.direction ?? "ltr"}>
        <BrokerReadinessBanner
          readinessResponse={readinessResponse}
          isReadinessError={options?.isReadinessError}
          onRetryReadiness={options?.onRetryReadiness}
          onSetUpDeviceTrust={options?.onSetUpDeviceTrust}
          onRequestReauth={options?.onRequestReauth}
          onOpenSettings={options?.onOpenSettings}
        />
      </div>
    </QueryClientProvider>,
  );
}

const baseResponse: BrokerReadinessResponse = {
  readiness: {
    state: "ready",
    vault_schema_version: 2,
    current_root_epoch: 1,
    active_connection_count: 1,
  },
  status: null,
  hasLocalDeviceTrust: true,
  hasStagedTrustReset: false,
  silentUpgradeCompleted: false,
};

describe("BrokerReadinessBanner", () => {
  it.each(["ltr", "rtl"] as const)(
    "distinguishes pending disconnection from failed disconnection (%s)",
    (direction) => {
      renderBanner(
        {
          ...baseResponse,
          readiness: { state: "pending_deletion", status: "requested" },
        },
        { direction },
      );
      expect(screen.getByTestId("broker-deletion-pending-banner")).toBeInTheDocument();
      expect(screen.getByText("connect:deletion.pendingTitle")).toBeInTheDocument();

      cleanup();

      renderBanner(
        {
          ...baseResponse,
          readiness: { state: "pending_deletion", status: "failed" },
        },
        { direction },
      );
      expect(screen.getByTestId("broker-deletion-failed-banner")).toBeInTheDocument();
      expect(screen.getByText("connect:deletion.failedTitle")).toBeInTheDocument();
    },
  );

  it.each(["ltr", "rtl"] as const)(
    "renders soft and mandatory upgrade banners and triggers vault upgrade (%s)",
    async (direction) => {
      brokerServiceMocks.upgradeBrokerVault.mockResolvedValueOnce({
        status: "upgraded",
        root_epoch: 1,
        revision: 2,
      });

      renderBanner(
        {
          ...baseResponse,
          readiness: {
            state: "upgrade_available",
            mandatory: false,
            active_connection_count: 2,
          },
        },
        { direction },
      );
      expect(screen.getByTestId("broker-upgrade-soft-banner")).toBeInTheDocument();
      fireEvent.click(screen.getByRole("button", { name: "connect:security.continue" }));
      await waitFor(() => expect(brokerServiceMocks.upgradeBrokerVault).toHaveBeenCalledTimes(1));

      cleanup();

      renderBanner(
        {
          ...baseResponse,
          readiness: {
            state: "upgrade_available",
            mandatory: true,
            active_connection_count: 2,
          },
        },
        { direction },
      );
      expect(screen.getByTestId("broker-upgrade-mandatory-banner")).toBeInTheDocument();
      expect(screen.getByText("connect:security.mandatoryTitle")).toBeInTheDocument();
      expect(
        screen.getByRole("button", { name: "connect:security.upgradeSecurity" }),
      ).toBeInTheDocument();
    },
  );

  it("renders device trust prompt when mandatory or connections exist", () => {
    const onSetUpDeviceTrust = vi.fn();
    renderBanner(
      {
        ...baseResponse,
        readiness: {
          state: "trust_required",
          mandatory: true,
          vault_schema_version: 1,
          active_connection_count: 1,
        },
      },
      { onSetUpDeviceTrust },
    );

    expect(screen.getByTestId("broker-trust-mandatory-banner")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "connect:security.setUpTrust" }));
    expect(onSetUpDeviceTrust).toHaveBeenCalledTimes(1);
  });

  it("suppresses migration warning banner for brand-new subscribers with schema 0 and zero connections", () => {
    renderBanner({
      ...baseResponse,
      readiness: {
        state: "trust_required",
        mandatory: true,
        vault_schema_version: 0,
        active_connection_count: 0,
      },
    });

    expect(screen.queryByTestId("broker-trust-mandatory-banner")).not.toBeInTheDocument();
    expect(screen.queryByTestId("broker-trust-soft-banner")).not.toBeInTheDocument();
  });

  it("renders revoked and root epoch mismatch banners with settings shortcut", () => {
    const onOpenSettings = vi.fn();
    renderBanner(
      {
        ...baseResponse,
        readiness: { state: "device_revoked" },
      },
      { onOpenSettings },
    );
    expect(screen.getByTestId("broker-device-revoked-banner")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "connect:security.openDeviceSettings" }));
    expect(onOpenSettings).toHaveBeenCalledTimes(1);

    cleanup();

    renderBanner(
      {
        ...baseResponse,
        readiness: { state: "root_epoch_mismatch", local_epoch: 1, server_epoch: 2 },
      },
      { onOpenSettings },
    );
    expect(screen.getByTestId("broker-epoch-mismatch-banner")).toBeInTheDocument();
  });

  it("wires Open settings button on failed disconnection banner when provided", () => {
    const onOpenSettings = vi.fn();
    renderBanner(
      {
        ...baseResponse,
        readiness: { state: "pending_deletion", status: "failed" },
      },
      { onOpenSettings },
    );
    fireEvent.click(screen.getByRole("button", { name: "connect:security.openDeviceSettings" }));
    expect(onOpenSettings).toHaveBeenCalledTimes(1);
  });

  it("suppresses recent_auth_required migration banner for schema-0 users without a brokerage vault", () => {
    renderBanner({
      ...baseResponse,
      readiness: {
        state: "recent_auth_required",
        reason: "vault_upgrade",
        mandatory: true,
      },
      status: {
        vault_schema_version: 0,
        vault_v2_enabled: true,
        vault_v2_required: false,
        upgrade_eligible: false,
        current_root_epoch: 1,
        e2ee_enabled: true,
        trusted_device_count: 1,
        broker_plan_active: true,
        active_connection_count: 0,
        deletion_status: "none",
        recent_auth_valid: false,
        device: {
          trusted: true,
          signing_key_bound: false,
          signing_key_id: null,
          trusted_key_version: 1,
        },
        destructive_reset_confirmation: null,
      },
    });
    expect(screen.queryByTestId("broker-reauth-mandatory-banner")).not.toBeInTheDocument();
    expect(screen.queryByTestId("broker-reauth-soft-banner")).not.toBeInTheDocument();
  });

  it("shows status unavailable notice with Retry button when readiness is offline or errored", () => {
    const onRetryReadiness = vi.fn();
    renderBanner(
      {
        ...baseResponse,
        readiness: { state: "offline" },
        status: null,
      },
      { onRetryReadiness },
    );
    expect(screen.getByTestId("broker-status-unavailable-banner")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "common:retry" }));
    expect(onRetryReadiness).toHaveBeenCalledTimes(1);
  });
});
