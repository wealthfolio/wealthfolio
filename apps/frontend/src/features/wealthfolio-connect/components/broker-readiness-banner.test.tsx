import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { BrokerUiState } from "../types";
import { brokerUi } from "../lib/broker-ui-state.fixture";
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
  uiState: BrokerUiState,
  options?: {
    direction?: "ltr" | "rtl";
    onRetryReadiness?: () => void;
    onSetUpDeviceTrust?: () => void;
    onRequestReauth?: () => void;
    onOpenSettings?: () => void;
    onRepairDevice?: () => void;
  },
) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <div dir={options?.direction ?? "ltr"}>
        <BrokerReadinessBanner
          uiState={uiState}
          onRetryReadiness={options?.onRetryReadiness}
          onSetUpDeviceTrust={options?.onSetUpDeviceTrust}
          onRequestReauth={options?.onRequestReauth}
          onOpenSettings={options?.onOpenSettings}
          onRepairDevice={options?.onRepairDevice}
        />
      </div>
    </QueryClientProvider>,
  );
}

describe("BrokerReadinessBanner", () => {
  it.each(["ltr", "rtl"] as const)(
    "distinguishes pending disconnection from failed disconnection (%s)",
    (direction) => {
      renderBanner(brokerUi({ connectAction: "blocked", message: "disconnecting" }), { direction });
      expect(screen.getByTestId("broker-deletion-pending-banner")).toBeInTheDocument();
      expect(screen.getByText("connect:deletion.pendingTitle")).toBeInTheDocument();

      cleanup();

      renderBanner(brokerUi({ connectAction: "blocked", message: "disconnect_failed" }), {
        direction,
      });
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
        brokerUi({ connectAction: "blocked", message: "upgrade", launchPrompt: "optional" }),
        { direction },
      );
      expect(screen.getByTestId("broker-upgrade-soft-banner")).toBeInTheDocument();
      fireEvent.click(screen.getByRole("button", { name: "connect:security.continue" }));
      await waitFor(() => expect(brokerServiceMocks.upgradeBrokerVault).toHaveBeenCalledTimes(1));

      cleanup();

      renderBanner(
        brokerUi({
          connectAction: "blocked",
          message: "upgrade",
          messageRequired: true,
          launchPrompt: "required",
        }),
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
      brokerUi({
        connectAction: "set_up_trust",
        message: "set_up_trust",
        messageRequired: true,
        launchPrompt: "required",
      }),
      { onSetUpDeviceTrust },
    );

    expect(screen.getByTestId("broker-trust-mandatory-banner")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "connect:security.setUpTrust" }));
    expect(onSetUpDeviceTrust).toHaveBeenCalledTimes(1);
  });

  it("suppresses migration warning banner for brand-new subscribers with schema 0 and zero connections", () => {
    renderBanner(brokerUi({ connectAction: "set_up_trust" }));

    expect(screen.queryByTestId("broker-trust-mandatory-banner")).not.toBeInTheDocument();
    expect(screen.queryByTestId("broker-trust-soft-banner")).not.toBeInTheDocument();
  });

  it("renders revoked and root epoch mismatch banners with settings shortcut", () => {
    const onOpenSettings = vi.fn();
    renderBanner(
      brokerUi({ connectAction: "blocked", message: "device_revoked", messageRequired: true }),
      { onOpenSettings },
    );
    expect(screen.getByTestId("broker-device-revoked-banner")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "connect:security.openDeviceSettings" }));
    expect(onOpenSettings).toHaveBeenCalledTimes(1);

    cleanup();

    renderBanner(
      brokerUi({ connectAction: "blocked", message: "key_outdated", messageRequired: true }),
      { onOpenSettings },
    );
    expect(screen.getByTestId("broker-epoch-mismatch-banner")).toBeInTheDocument();
  });

  it("wires Open settings button on failed disconnection banner when provided", () => {
    const onOpenSettings = vi.fn();
    renderBanner(brokerUi({ connectAction: "blocked", message: "disconnect_failed" }), {
      onOpenSettings,
    });
    fireEvent.click(screen.getByRole("button", { name: "connect:security.openDeviceSettings" }));
    expect(onOpenSettings).toHaveBeenCalledTimes(1);
  });

  it("suppresses recent_auth_required migration banner for schema-0 users without a brokerage vault", () => {
    renderBanner(brokerUi({ connectAction: "sign_in_again" }));
    expect(screen.queryByTestId("broker-reauth-mandatory-banner")).not.toBeInTheDocument();
    expect(screen.queryByTestId("broker-reauth-soft-banner")).not.toBeInTheDocument();
  });

  it("shows status unavailable notice with Retry button when readiness is offline or errored", () => {
    const onRetryReadiness = vi.fn();
    renderBanner(
      brokerUi({
        managedIn: "unknown",
        connectAction: "blocked",
        message: "status_unavailable",
        needsAttention: false,
      }),
      { onRetryReadiness },
    );
    expect(screen.getByTestId("broker-status-unavailable-banner")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "common:retry" }));
    expect(onRetryReadiness).toHaveBeenCalledTimes(1);
  });

  it("offers the device repair when the signing key is lost", () => {
    const onRepairDevice = vi.fn();
    renderBanner(brokerUi({ connectAction: "pair_again", message: "signing_key_missing" }), {
      onRepairDevice,
    });
    expect(screen.getByTestId("broker-signing-key-missing-banner")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "connect:security.repairDevice" }));
    expect(onRepairDevice).toHaveBeenCalledTimes(1);
  });

  it("wires onRepairDevice for device_revoked and key_outdated on the Settings page", () => {
    const onRepairDevice = vi.fn();
    renderBanner(
      brokerUi({ connectAction: "blocked", message: "device_revoked", messageRequired: true }),
      { onRepairDevice },
    );
    fireEvent.click(screen.getByRole("button", { name: "connect:security.openDeviceSettings" }));
    expect(onRepairDevice).toHaveBeenCalledTimes(1);

    cleanup();

    renderBanner(
      brokerUi({ connectAction: "blocked", message: "key_outdated", messageRequired: true }),
      { onRepairDevice },
    );
    fireEvent.click(screen.getByRole("button", { name: "connect:security.openDeviceSettings" }));
    expect(onRepairDevice).toHaveBeenCalledTimes(2);
  });

  it("uses evergreen device-trust copy instead of upgrade copy for v2 users on an untrusted device", () => {
    renderBanner(
      brokerUi({
        connectAction: "set_up_trust",
        message: "set_up_trust",
        messageRequired: true,
        launchPrompt: "none",
      }),
    );

    expect(screen.getByTestId("broker-trust-soft-banner")).toBeInTheDocument();
    expect(screen.getByText("connect:security.trustNeededTitle")).toBeInTheDocument();
    expect(screen.getByText("connect:security.trustNeededDescription")).toBeInTheDocument();
    expect(screen.queryByText("connect:security.mandatoryTitle")).not.toBeInTheDocument();
    expect(screen.queryByText("connect:security.mandatoryDescription")).not.toBeInTheDocument();
  });
});
