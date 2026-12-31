import { brokerUi } from "@/features/wealthfolio-connect/lib/broker-ui-state.fixture";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import type { ReactElement } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { RestoreOperation } from "../hooks/use-restore-operation";
import { QueryKeys } from "@/lib/query-keys";
import { findTooltip } from "@/test/tooltip";
import { DeviceSyncSection } from "./device-sync-section";

const hookMocks = vi.hoisted(() => ({
  useSyncStatus: vi.fn(),
  useDevices: vi.fn(),
  useSyncActions: vi.fn(),
  useRenameDevice: vi.fn(),
  useRevokeDevice: vi.fn(),
  getPairingSourceStatus: vi.fn(),
}));

type RestoreHandler = (event: { payload: RestoreOperation }) => void;

const adapterMocks = vi.hoisted(() => ({
  openUrlInBrowser: vi.fn().mockResolvedValue(undefined),
  openFileSaveDialog: vi.fn().mockResolvedValue(true),
  logger: { info: vi.fn(), error: vi.fn(), warn: vi.fn(), debug: vi.fn(), trace: vi.fn() },
  getDeviceSyncRestore: vi.fn(),
  startDeviceSyncRestore: vi.fn(),
  approveDeviceSyncRestore: vi.fn(),
  retryDeviceSyncRestore: vi.fn(),
  cancelDeviceSyncRestore: vi.fn(),
  listenDeviceSyncRestore: vi.fn(),
  getBrokerReadiness: vi.fn().mockResolvedValue(null),
  handlers: [] as RestoreHandler[],
}));

interface MutationMock {
  mutateAsync: ReturnType<typeof vi.fn>;
  isPending: boolean;
  error?: unknown;
}

interface SyncActionsMock {
  stopBgSync: MutationMock;
  startBgSync: MutationMock;
  setPaused: MutationMock;
  retryUnresolved: MutationMock;
  dismissUnresolved: MutationMock;
  generateSnapshot: MutationMock;
  triggerSyncCycle: MutationMock;
  reinitializeSync: MutationMock;
  resetSync: MutationMock;
  resetPortfolioSync: MutationMock;
  handleRecovery: MutationMock;
  resetTrustRecoverable?: MutationMock;
  resetTrustDestructive?: MutationMock;
  clearSyncData?: MutationMock;
  enableSync?: MutationMock;
  setPortfolioSyncEnabled?: MutationMock;
}

// The section uses the real restore controller; only transport is mocked.
vi.mock("../hooks", async () => {
  const restore = await vi.importActual<typeof import("../hooks/use-restore-operation")>(
    "../hooks/use-restore-operation",
  );
  const statusDerivation = await vi.importActual<typeof import("../utils/device-sync-status")>(
    "../utils/device-sync-status",
  );
  return {
    useSyncStatus: hookMocks.useSyncStatus,
    useDevices: hookMocks.useDevices,
    useSyncActions: hookMocks.useSyncActions,
    useRenameDevice: hookMocks.useRenameDevice,
    useRevokeDevice: hookMocks.useRevokeDevice,
    useRestoreOperation: restore.useRestoreOperation,
    deriveDeviceSyncStatus: statusDerivation.deriveDeviceSyncStatus,
  };
});

vi.mock("../services/sync-service", () => ({
  syncService: {
    getPairingSourceStatus: hookMocks.getPairingSourceStatus,
    getDiagnosticReport: vi.fn().mockResolvedValue({
      generatedAt: "2026-12-09T12:00:00Z",
      appVersion: "3.13.1",
      os: "macos",
      syncSchemaVersion: 7,
      deviceIdPrefix: "dev-1234",
      paused: false,
      busy: false,
      backgroundRunning: true,
      bootstrapRequired: false,
      cursor: 10,
      waitingToSend: 0,
      unresolvedOutgoing: 0,
      updateNeeded: false,
      consecutiveFailures: 0,
      lastCycleStatus: "ok",
      lastSuccessfulCheckAt: null,
      lastPushAt: null,
      lastPullAt: null,
      nextRetryAt: null,
      recentCycles: [],
    }),
  },
}));

vi.mock("@/adapters", () => adapterMocks);

const pairingMounts = vi.hoisted(() => ({ count: 0 }));

vi.mock("./pairing-flow", async () => {
  const { useEffect } = await vi.importActual<typeof import("react")>("react");
  function WizardStub({ title, onComplete }: { title?: string; onComplete?: () => void }) {
    useEffect(() => {
      pairingMounts.count += 1;
    }, []);
    return (
      <div>
        <span>{title ?? "Setup wizard"}</span>
        {onComplete && (
          <button type="button" onClick={onComplete}>
            Complete pairing stub
          </button>
        )}
      </div>
    );
  }
  return {
    AddDeviceWizard: WizardStub,
    JoinDeviceWizard: WizardStub,
    WaitingState: ({ title }: { title: string }) => <div>{title}</div>,
    PairingResult: ({ title }: { title?: string }) => <div>{title}</div>,
  };
});

vi.mock("./recovery-dialog", () => ({
  RecoveryDialog: () => null,
}));

let revision = 0;

function restoreOp(overrides: Partial<RestoreOperation> = {}): RestoreOperation {
  revision += 1;
  return {
    operationId: "op-1",
    revision,
    phase: "awaiting_consent",
    snapshot: { snapshotId: "snap-1", oplogSeq: 42, createdAt: "2026-09-21T10:00:00Z" },
    error: null,
    replaced: false,
    ...overrides,
  };
}

/** Delivers a runtime event, as another tab, window or the pairing flow would. */
async function emit(operation: RestoreOperation) {
  await act(async () => {
    adapterMocks.handlers.forEach((handler) => handler({ payload: operation }));
    await Promise.resolve();
  });
}

function readyStatus(overrides: Record<string, unknown> = {}) {
  return {
    isLoading: false,
    error: null,
    syncState: "READY",
    trustedDevices: [{ id: "trusted-1", name: "Laptop", platform: "mac", lastSeenAt: null }],
    device: { trustState: "trusted" },
    engineStatus: {
      lastCycleStatus: "stale_cursor",
      bootstrapRequired: true,
      backgroundRunning: false,
    },
    engineIsFetching: false,
    refetch: vi.fn(),
    ...overrides,
  };
}

describe("DeviceSyncSection", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    revision = 0;
    adapterMocks.handlers = [];
    adapterMocks.listenDeviceSyncRestore.mockImplementation((handler: RestoreHandler) => {
      adapterMocks.handlers.push(handler);
      return Promise.resolve(() => {
        adapterMocks.handlers = adapterMocks.handlers.filter((h) => h !== handler);
        return Promise.resolve();
      });
    });
    adapterMocks.getDeviceSyncRestore.mockResolvedValue(null);
    adapterMocks.getBrokerReadiness.mockResolvedValue(null);

    hookMocks.useRenameDevice.mockReturnValue({
      mutateAsync: vi.fn(),
      isPending: false,
    });
    hookMocks.useRevokeDevice.mockReturnValue({
      mutateAsync: vi.fn(),
      isPending: false,
    });
    hookMocks.useDevices.mockReturnValue({ data: [], isLoading: false, error: null });
    hookMocks.useSyncActions.mockReturnValue(createActions());
    hookMocks.getPairingSourceStatus.mockResolvedValue({
      status: "ready",
      message: "Ready",
      localCursor: 1,
      serverCursor: 1,
    });
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("opens the claimer flow directly for an untrusted READY device", async () => {
    hookMocks.useSyncStatus.mockReturnValue({
      isLoading: false,
      error: null,
      syncState: "READY",
      trustedDevices: [{ id: "trusted-1", name: "Laptop", platform: "mac", lastSeenAt: null }],
      device: { trustState: "untrusted" },
      engineStatus: null,
      refetch: vi.fn(),
    });
    hookMocks.useDevices.mockReturnValue({
      data: [],
      isLoading: false,
      error: null,
    });
    hookMocks.useSyncActions.mockReturnValue(createActions());

    renderWithQueryClient(<DeviceSyncSection />);

    fireEvent.click(screen.getByRole("button", { name: "Connect this device" }));

    expect(hookMocks.getPairingSourceStatus).not.toHaveBeenCalled();
    await waitFor(() => {
      expect(screen.getAllByText("Connect this device").length).toBeGreaterThan(1);
    });
  });

  it("opens trust-only pairing directly without checking portfolio cursor or prompting reinit", async () => {
    const reinitializeSync = {
      mutateAsync: vi.fn().mockResolvedValue(undefined),
      isPending: false,
      error: null,
    };

    hookMocks.useSyncStatus.mockReturnValue({
      isLoading: false,
      error: null,
      syncState: "READY",
      trustedDevices: [{ id: "trusted-1", name: "Laptop", platform: "mac", lastSeenAt: null }],
      device: { trustState: "trusted" },
      engineStatus: {
        lastCycleStatus: "stale_cursor",
        bootstrapRequired: false,
        backgroundRunning: true,
        paused: false,
        portfolioSyncEnabled: true,
      },
      refetch: vi.fn(),
    });
    hookMocks.useDevices.mockReturnValue({
      data: [
        { id: "current", displayName: "This device", trustState: "trusted", isCurrent: true },
        { id: "other", displayName: "Other device", trustState: "untrusted", isCurrent: false },
      ],
      isLoading: false,
      error: null,
    });
    hookMocks.useSyncActions.mockReturnValue(createActions({ reinitializeSync }));

    renderWithQueryClient(<DeviceSyncSection />);

    fireEvent.click(screen.getByRole("button", { name: "Connect another device" }));

    expect(hookMocks.getPairingSourceStatus).not.toHaveBeenCalled();
    expect(reinitializeSync.mutateAsync).not.toHaveBeenCalled();
    expect(screen.queryByText("Set up sync again from this device?")).not.toBeInTheDocument();
    expect(
      await screen.findByRole("button", { name: "Complete pairing stub" }),
    ).toBeInTheDocument();
  });
  it("routes the recurring check through the runtime and approves its consent once", async () => {
    vi.useFakeTimers();
    // Like the runtime, reads return whatever the last command produced.
    let current: RestoreOperation | null = null;
    adapterMocks.getDeviceSyncRestore.mockImplementation(() => Promise.resolve(current));
    adapterMocks.startDeviceSyncRestore.mockImplementation(() => {
      current ??= restoreOp();
      return Promise.resolve(current);
    });
    adapterMocks.approveDeviceSyncRestore.mockImplementation(() => {
      current = restoreOp({ phase: "replacing" });
      return Promise.resolve(current);
    });
    hookMocks.useSyncStatus.mockReturnValue(readyStatus());

    renderWithQueryClient(<DeviceSyncSection />);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2000);
    });
    await flushAsyncWork();

    expect(adapterMocks.startDeviceSyncRestore).toHaveBeenCalledTimes(1);
    expect(adapterMocks.startDeviceSyncRestore).toHaveBeenCalledWith(false);
    await flushAsyncWork();
    expect(screen.getByText("Replace the data in this profile?")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("checkbox", { name: /Back up this profile first/ }));
    fireEvent.click(screen.getByRole("button", { name: "Replace data" }));
    await flushAsyncWork();
    expect(adapterMocks.approveDeviceSyncRestore).toHaveBeenCalledTimes(1);
    expect(adapterMocks.approveDeviceSyncRestore).toHaveBeenCalledWith(
      "op-1",
      { kind: "replace_local", backup: false },
      1,
    );
    await flushAsyncWork();
    expect(screen.getByText("Replacing data on this device")).toBeInTheDocument();

    // The recurring check does not start or prompt again while the runtime owns it.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10_000);
    });
    expect(adapterMocks.startDeviceSyncRestore).toHaveBeenCalledTimes(1);
  });

  // The engine records the 409 as an error too; the dot says what to do about it.
  it("says an update is needed rather than a sync error", async () => {
    hookMocks.useSyncStatus.mockReturnValue(
      readyStatus({
        engineStatus: {
          lastCycleStatus: "update_required",
          lastError: "Update this app to receive changes from your other devices",
          consecutiveFailures: 3,
          bootstrapRequired: false,
          backgroundRunning: true,
        },
      }),
    );

    renderWithQueryClient(<DeviceSyncSection />);
    const heading = await screen.findByRole("heading", { name: "Trusted Devices" });
    await userEvent.setup().hover(heading.nextElementSibling as HTMLElement);

    expect(await findTooltip()).toHaveTextContent("Update Wealthfolio to continue syncing");
  });

  it("delegates the backup to the runtime", async () => {
    adapterMocks.getDeviceSyncRestore.mockResolvedValue(restoreOp());
    adapterMocks.approveDeviceSyncRestore.mockResolvedValue(restoreOp({ phase: "backing_up" }));
    hookMocks.useSyncStatus.mockReturnValue(readyStatus());

    renderWithQueryClient(<DeviceSyncSection />);
    fireEvent.click(await screen.findByRole("button", { name: "Back up and replace" }));

    await waitFor(() =>
      expect(adapterMocks.approveDeviceSyncRestore).toHaveBeenCalledWith(
        "op-1",
        { kind: "replace_local", backup: true },
        1,
      ),
    );
    expect(await screen.findByText("Backing up this profile")).toBeInTheDocument();
  });

  // Regression: pairing and the recurring check used to own restoration
  // separately, so each could show its own replacement prompt.
  // Regression: each sync state rendered its own pairing dialog, so when keys
  // arrived (REGISTERED -> READY) the window closed and reopened mid-pairing.
  it("keeps the pairing window open while the sync state changes", async () => {
    pairingMounts.count = 0;
    const registered = {
      ...readyStatus(),
      syncState: "REGISTERED",
      device: { trustState: "untrusted" },
    };
    hookMocks.useSyncStatus.mockReturnValue(registered);
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const view = render(
      <QueryClientProvider client={queryClient}>
        <DeviceSyncSection />
      </QueryClientProvider>,
    );

    fireEvent.click(screen.getByRole("button", { name: "Connect this device" }));
    await flushAsyncWork();
    const dialog = screen.getByRole("dialog");
    expect(pairingMounts.count).toBe(1);

    hookMocks.useSyncStatus.mockReturnValue(readyStatus({ device: { trustState: "trusted" } }));
    view.rerender(
      <QueryClientProvider client={queryClient}>
        <DeviceSyncSection />
      </QueryClientProvider>,
    );
    await flushAsyncWork();

    expect(screen.getByRole("dialog")).toBe(dialog);
    expect(pairingMounts.count).toBe(1);
  });

  // An automatic restore that needs approval opens the one setup dialog, on the
  // recovery steps only: nothing was paired, so there is no Connect step.
  it("asks for approval in the setup wizard's recovery steps", async () => {
    adapterMocks.getDeviceSyncRestore.mockResolvedValue(
      restoreOp({ operationId: "op-recover-steps" }),
    );
    hookMocks.useSyncStatus.mockReturnValue(readyStatus());
    renderWithQueryClient(<DeviceSyncSection />);

    expect(await screen.findByRole("button", { name: "Back up and replace" })).toBeInTheDocument();
    expect(screen.getAllByRole("dialog")).toHaveLength(1);
    expect(screen.queryByTestId("wizard-step-connect")).not.toBeInTheDocument();
    expect(screen.getByTestId("wizard-step-download")).toHaveAttribute("data-state", "done");
    expect(screen.getByTestId("wizard-step-apply")).toHaveAttribute("aria-current", "step");
  });

  // The pairing window stays mounted and shows its own restore, so the section
  // must neither prompt a second time nor start a recurring check alongside it.
  it("leaves a pairing restore to the pairing window", async () => {
    vi.useFakeTimers();
    hookMocks.useSyncStatus.mockReturnValue(readyStatus());
    renderWithQueryClient(<DeviceSyncSection />);

    fireEvent.click(screen.getByRole("button", { name: "Connect another device" }));
    await flushAsyncWork();
    expect(screen.getAllByText("Connect another device").length).toBeGreaterThan(1);

    // Pairing hands off to the runtime while the engine still reports stale_cursor.
    await emit(restoreOp());
    await act(async () => {
      await vi.advanceTimersByTimeAsync(5_000);
    });
    await flushAsyncWork();

    expect(adapterMocks.startDeviceSyncRestore).not.toHaveBeenCalled();
    expect(screen.queryByRole("button", { name: "Back up and replace" })).not.toBeInTheDocument();
    expect(screen.getAllByText("Connect another device").length).toBeGreaterThan(1);
  });

  it("follows approval from another tab instead of prompting again", async () => {
    adapterMocks.getDeviceSyncRestore.mockResolvedValue(restoreOp());
    hookMocks.useSyncStatus.mockReturnValue(readyStatus());
    renderWithQueryClient(<DeviceSyncSection />);
    expect(await screen.findByRole("button", { name: "Back up and replace" })).toBeInTheDocument();
    await waitFor(() => expect(adapterMocks.handlers.length).toBeGreaterThan(0));

    await emit(restoreOp({ phase: "replacing" }));

    expect(await screen.findByText("Replacing data on this device")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Back up and replace" })).not.toBeInTheDocument();
    expect(adapterMocks.approveDeviceSyncRestore).not.toHaveBeenCalled();
  });

  it("offers Finish setup after cancellation instead of reopening the prompt", async () => {
    vi.useFakeTimers();
    adapterMocks.getDeviceSyncRestore.mockResolvedValue(restoreOp({ phase: "cancelled" }));
    adapterMocks.startDeviceSyncRestore.mockResolvedValue(restoreOp({ operationId: "op-2" }));
    hookMocks.useSyncStatus.mockReturnValue(readyStatus());

    renderWithQueryClient(<DeviceSyncSection />);
    await flushAsyncWork();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10_000);
    });
    await flushAsyncWork();

    expect(adapterMocks.startDeviceSyncRestore).not.toHaveBeenCalled();
    expect(screen.queryByRole("button", { name: "Back up and replace" })).not.toBeInTheDocument();
    const finish = screen.getByRole("button", { name: "Finish setup" });

    fireEvent.click(finish);
    await flushAsyncWork();
    expect(adapterMocks.startDeviceSyncRestore).toHaveBeenCalledWith(true);
    await flushAsyncWork();
    expect(screen.getByRole("button", { name: "Back up and replace" })).toBeInTheDocument();
  });

  it("keeps an automatic check in the background until it needs the user", async () => {
    adapterMocks.getDeviceSyncRestore.mockResolvedValue(
      restoreOp({ operationId: "op-background-transfer", phase: "transferring" }),
    );
    hookMocks.useSyncStatus.mockReturnValue(readyStatus());

    renderWithQueryClient(<DeviceSyncSection />);
    fireEvent.click(await screen.findByRole("button", { name: "Show progress" }));
    expect(await screen.findByText("Transferring your data")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Hide" }));
    await waitFor(() =>
      expect(screen.queryByText("Transferring your data")).not.toBeInTheDocument(),
    );
    expect(adapterMocks.cancelDeviceSyncRestore).not.toHaveBeenCalled();
    expect(screen.getByRole("button", { name: "Show progress" })).toBeInTheDocument();
  });

  // Review finding: a transient failure of an automatic check opened a modal
  // the user never asked for.
  it("keeps a failed automatic check in the banner", async () => {
    adapterMocks.getDeviceSyncRestore.mockResolvedValue(
      restoreOp({
        operationId: "op-background-failed",
        phase: "failed",
        error: { code: "TRANSFER_FAILED", message: "connection reset", retry: "transfer" },
      }),
    );
    hookMocks.useSyncStatus.mockReturnValue(readyStatus());

    renderWithQueryClient(<DeviceSyncSection />);
    expect(await screen.findByText("Setup stopped before it finished.")).toBeInTheDocument();
    expect(screen.queryByText("The transfer didn't finish")).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Show progress" }));
    expect(await screen.findByText("The transfer didn't finish")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Try again" })).toBeInTheDocument();
  });

  // Review finding: "Start again" in the recovery dialog started an attempt the
  // dialog then hid as an automatic check.
  it("keeps showing an attempt started again from the dialog", async () => {
    adapterMocks.getDeviceSyncRestore.mockResolvedValue(
      restoreOp({
        operationId: "op-unavailable",
        phase: "failed",
        error: { code: "SNAPSHOT_UNAVAILABLE", message: "gone", retry: "new_attempt" },
      }),
    );
    adapterMocks.startDeviceSyncRestore.mockResolvedValue(
      restoreOp({ operationId: "op-started-again", phase: "transferring" }),
    );
    hookMocks.useSyncStatus.mockReturnValue(readyStatus());

    renderWithQueryClient(<DeviceSyncSection />);
    fireEvent.click(await screen.findByRole("button", { name: "Show progress" }));
    fireEvent.click(await screen.findByRole("button", { name: "Start again" }));
    await flushAsyncWork();

    expect(adapterMocks.startDeviceSyncRestore).toHaveBeenCalledWith(true);
    expect(await screen.findByText("Transferring your data")).toBeInTheDocument();
    expect(screen.queryByTestId("restore-banner")).not.toBeInTheDocument();
  });

  // Review finding: with a Ready restore and a lingering "waiting for snapshot"
  // engine status, the background check asked again every couple of seconds.
  it("does not keep asking once a restore is Ready and nothing requires another", async () => {
    vi.useFakeTimers();
    adapterMocks.getDeviceSyncRestore.mockResolvedValue(
      restoreOp({ operationId: "op-settled", phase: "ready", replaced: true }),
    );
    hookMocks.useSyncStatus.mockReturnValue(
      readyStatus({
        engineStatus: {
          lastCycleStatus: "wait_snapshot",
          bootstrapRequired: false,
          backgroundRunning: true,
        },
      }),
    );

    renderWithQueryClient(<DeviceSyncSection />);
    await flushAsyncWork();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10_000);
    });

    expect(adapterMocks.startDeviceSyncRestore).not.toHaveBeenCalled();
  });

  // Regression: a check that finished without restoring anything popped up
  // "Ready" again right after the user closed the real restore.
  it("never pops up a check that found nothing to restore", async () => {
    adapterMocks.getDeviceSyncRestore.mockResolvedValue(
      restoreOp({ operationId: "op-noop", phase: "ready", replaced: false }),
    );
    hookMocks.useSyncStatus.mockReturnValue(readyStatus());

    renderWithQueryClient(<DeviceSyncSection />);
    await waitFor(() => expect(adapterMocks.getDeviceSyncRestore).toHaveBeenCalled());
    await flushAsyncWork();

    expect(screen.queryByText("Ready")).not.toBeInTheDocument();
    expect(screen.queryByTestId("restore-banner")).not.toBeInTheDocument();
  });

  it("pauses and resumes sync through setPaused and displays honest peer catch-up progress", async () => {
    const setPaused = { mutateAsync: vi.fn().mockResolvedValue(undefined), isPending: false };
    hookMocks.useSyncActions.mockReturnValue(createActions({ setPaused }));
    hookMocks.useSyncStatus.mockReturnValue(
      readyStatus({
        engineStatus: {
          cursor: 25,
          lastCycleStatus: "ok",
          bootstrapRequired: false,
          backgroundRunning: true,
          paused: false,
        },
      }),
    );
    hookMocks.useDevices.mockReturnValue({
      data: [
        {
          id: "current",
          displayName: "MacBook Pro",
          platform: "macos",
          trustState: "trusted",
          isCurrent: true,
          appVersion: "3.13.1",
          lastSeenAt: "2026-12-09T12:00:00Z",
        },
        {
          id: "peer-caught-up",
          displayName: "iPhone",
          platform: "ios",
          trustState: "trusted",
          isCurrent: false,
          position: 25,
          appVersion: "3.13.1",
          lastSeenAt: "2026-12-09T11:50:00Z",
        },
        {
          id: "peer-behind",
          displayName: "iPad",
          platform: "ios",
          trustState: "trusted",
          isCurrent: false,
          position: 10,
          appVersion: "3.13.0",
          lastSeenAt: "2026-12-08T11:50:00Z",
        },
      ],
      isLoading: false,
      error: null,
    });

    renderWithQueryClient(<DeviceSyncSection />);

    expect(screen.getByText("Has received all your changes")).toBeInTheDocument();
    expect(screen.getByText("Open Wealthfolio on this device to catch up")).toBeInTheDocument();

    fireEvent.click(screen.getAllByRole("button", { name: "Pause Sync" })[0]);
    await waitFor(() => {
      expect(setPaused.mutateAsync).toHaveBeenCalledWith(true);
    });
  });

  it("shows unresolved changes banner with Try again and Dismiss actions", async () => {
    const retryUnresolved = {
      mutateAsync: vi.fn().mockResolvedValue({
        outgoingRetried: 1,
      }),
      isPending: false,
    };
    const dismissUnresolved = {
      mutateAsync: vi.fn().mockResolvedValue(2),
      isPending: false,
    };
    hookMocks.useSyncActions.mockReturnValue(createActions({ retryUnresolved, dismissUnresolved }));
    hookMocks.useSyncStatus.mockReturnValue(
      readyStatus({
        engineStatus: {
          cursor: 10,
          lastCycleStatus: "ok",
          bootstrapRequired: false,
          backgroundRunning: true,
          paused: false,
          unresolvedOutgoing: 2,
        },
      }),
    );

    renderWithQueryClient(<DeviceSyncSection />);

    expect(screen.getByTestId("sync-unresolved-banner")).toBeInTheDocument();
    expect(screen.getByText("Some changes couldn't sync")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    await waitFor(() => {
      expect(retryUnresolved.mutateAsync).toHaveBeenCalledTimes(1);
    });

    fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    await waitFor(() => {
      expect(dismissUnresolved.mutateAsync).toHaveBeenCalledTimes(1);
    });
  });

  it("omits destructive account reset from the healthy troubleshooting panel", () => {
    hookMocks.useSyncStatus.mockReturnValue(
      readyStatus({
        engineStatus: {
          lastCycleStatus: "ok",
          bootstrapRequired: false,
          backgroundRunning: true,
          paused: false,
        },
      }),
    );

    renderWithQueryClient(<DeviceSyncSection />);

    fireEvent.click(screen.getByRole("button", { name: "If sync can't be fixed" }));

    expect(screen.getByRole("button", { name: "Copy sync report" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Upload fresh copy" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Reset sync stream" })).toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: /Reset sync for account/i }),
    ).not.toBeInTheDocument();
  });

  it("refreshes the devices list when issuer pairing completes", async () => {
    vi.useFakeTimers();
    try {
      hookMocks.useSyncStatus.mockReturnValue(
        readyStatus({
          engineStatus: {
            lastCycleStatus: "ok",
            bootstrapRequired: false,
            backgroundRunning: true,
            paused: false,
          },
        }),
      );
      hookMocks.getPairingSourceStatus.mockResolvedValue({ status: "ready" });

      const queryClient = new QueryClient({
        defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
      });
      const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

      render(
        <QueryClientProvider client={queryClient}>
          <DeviceSyncSection />
        </QueryClientProvider>,
      );

      await act(async () => {
        fireEvent.click(screen.getByRole("button", { name: "Connect another device" }));
        await Promise.resolve();
      });

      const completeBtn = screen.getByRole("button", { name: "Complete pairing stub" });
      fireEvent.click(completeBtn);

      expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: ["sync", "devices"] });

      // Follow-up invalidation catches a claimer whose /confirm landed right after Done.
      const callsBefore = invalidateSpy.mock.calls.filter(
        ([arg]) => JSON.stringify(arg) === JSON.stringify({ queryKey: ["sync", "devices"] }),
      ).length;
      act(() => {
        vi.advanceTimersByTime(4000);
      });
      const callsAfter = invalidateSpy.mock.calls.filter(
        ([arg]) => JSON.stringify(arg) === JSON.stringify({ queryKey: ["sync", "devices"] }),
      ).length;
      expect(callsAfter).toBe(callsBefore + 1);
    } finally {
      vi.useRealTimers();
    }
  });

  it("renders the clock-skew banner and triggers a manual sync cycle on Check again", async () => {
    const user = userEvent.setup();
    const triggerSyncCycle = {
      mutateAsync: vi.fn().mockResolvedValue({ status: "ok" }),
      isPending: false,
    };
    hookMocks.useSyncStatus.mockReturnValue(
      readyStatus({
        engineStatus: {
          lastCycleStatus: "clock_skew",
          bootstrapRequired: false,
          backgroundRunning: true,
          consecutiveFailures: 1,
        },
      }),
    );
    hookMocks.useSyncActions.mockReturnValue(createActions({ triggerSyncCycle }));

    renderWithQueryClient(<DeviceSyncSection />);

    const banner = screen.getByTestId("sync-clock-skew-banner");
    expect(banner).toBeInTheDocument();
    expect(screen.getByText("Device clock is out of sync")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Check again" }));
    expect(triggerSyncCycle.mutateAsync).toHaveBeenCalledTimes(1);
  });

  it("resets portfolio sync stream from Troubleshooting and uploads a fresh snapshot", async () => {
    const user = userEvent.setup();
    const resetPortfolioSync = {
      mutateAsync: vi.fn().mockResolvedValue({
        portfolioGeneration: 2,
        deletedEvents: 10,
        deletedSnapshots: 1,
      }),
      isPending: false,
    };
    const generateSnapshot = {
      mutateAsync: vi.fn().mockResolvedValue({
        status: "uploaded",
        snapshotId: "snap-gen-2",
        oplogSeq: 0,
        message: "ok",
      }),
      isPending: false,
    };
    hookMocks.useSyncStatus.mockReturnValue(
      readyStatus({
        engineStatus: {
          lastCycleStatus: "ok",
          bootstrapRequired: false,
          backgroundRunning: true,
        },
      }),
    );
    hookMocks.useSyncActions.mockReturnValue(
      createActions({ resetPortfolioSync, generateSnapshot }),
    );

    renderWithQueryClient(<DeviceSyncSection />);

    await user.click(screen.getByRole("button", { name: "If sync can't be fixed" }));
    await user.click(screen.getByRole("button", { name: "Reset sync stream" }));

    expect(screen.getByText("Reset synced portfolio?")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Reset & upload copy" }));

    await waitFor(() => {
      expect(resetPortfolioSync.mutateAsync).toHaveBeenCalledTimes(1);
      expect(generateSnapshot.mutateAsync).toHaveBeenCalledTimes(1);
    });
    expect(resetPortfolioSync.mutateAsync.mock.invocationCallOrder[0]).toBeLessThan(
      generateSnapshot.mutateAsync.mock.invocationCallOrder[0],
    );
  });

  it("keeps Troubleshooting accessible when post-reset snapshot upload fails", async () => {
    const user = userEvent.setup();
    const resetPortfolioSync = {
      mutateAsync: vi.fn().mockResolvedValue({
        portfolioGeneration: 2,
        deletedEvents: 4,
        deletedSnapshots: 1,
      }),
      isPending: false,
    };
    const generateSnapshot = {
      mutateAsync: vi.fn().mockRejectedValue(new Error("Network error")),
      isPending: false,
    };
    hookMocks.useSyncStatus.mockReturnValue(
      readyStatus({
        engineStatus: {
          lastCycleStatus: "ok",
          bootstrapRequired: false,
          backgroundRunning: true,
        },
      }),
    );
    hookMocks.useSyncActions.mockReturnValue(
      createActions({ resetPortfolioSync, generateSnapshot }),
    );

    renderWithQueryClient(<DeviceSyncSection />);

    await user.click(screen.getByRole("button", { name: "If sync can't be fixed" }));
    await user.click(screen.getByRole("button", { name: "Reset sync stream" }));
    await user.click(screen.getByRole("button", { name: "Reset & upload copy" }));

    await waitFor(() => {
      expect(generateSnapshot.mutateAsync).toHaveBeenCalledTimes(1);
    });
    // Troubleshooting stays expanded so "Upload fresh copy" is immediately clickable.
    expect(screen.getByRole("button", { name: "Upload fresh copy" })).toBeInTheDocument();
  });

  it("hides Reset sync stream while the device still needs bootstrap or has an unfinished restore", async () => {
    const user = userEvent.setup();
    hookMocks.useSyncStatus.mockReturnValue(
      readyStatus({
        engineStatus: {
          lastCycleStatus: "wait_snapshot",
          bootstrapRequired: true,
          backgroundRunning: true,
        },
      }),
    );

    renderWithQueryClient(<DeviceSyncSection />);

    await user.click(screen.getByRole("button", { name: "If sync can't be fixed" }));

    expect(screen.getByRole("button", { name: "Copy sync report" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Reset sync stream" })).not.toBeInTheDocument();
  });
});

function createActions(overrides?: Partial<SyncActionsMock>): SyncActionsMock {
  return {
    stopBgSync: {
      mutateAsync: vi.fn(),
      isPending: false,
    },
    startBgSync: {
      mutateAsync: vi.fn(),
      isPending: false,
    },
    setPaused: {
      mutateAsync: vi.fn(),
      isPending: false,
    },
    retryUnresolved: {
      mutateAsync: vi.fn(),
      isPending: false,
    },
    dismissUnresolved: {
      mutateAsync: vi.fn(),
      isPending: false,
    },
    generateSnapshot: {
      mutateAsync: vi.fn(),
      isPending: false,
    },
    triggerSyncCycle: {
      mutateAsync: vi.fn().mockResolvedValue({ status: "ok" }),
      isPending: false,
    },
    reinitializeSync: {
      mutateAsync: vi.fn().mockResolvedValue(undefined),
      isPending: false,
      error: null,
    },
    resetSync: {
      mutateAsync: vi.fn().mockResolvedValue(undefined),
      isPending: false,
    },
    resetPortfolioSync: {
      mutateAsync: vi.fn().mockResolvedValue({
        portfolioGeneration: 2,
        deletedEvents: 0,
        deletedSnapshots: 0,
      }),
      isPending: false,
    },
    handleRecovery: {
      mutateAsync: vi.fn().mockResolvedValue(undefined),
      isPending: false,
    },
    resetTrustRecoverable: {
      mutateAsync: vi.fn().mockResolvedValue({ success: true, keyVersion: 2 }),
      isPending: false,
    },
    resetTrustDestructive: {
      mutateAsync: vi.fn().mockResolvedValue({
        success: true,
        keyVersion: 2,
        brokerDeletionStatus: "requested",
      }),
      isPending: false,
    },
    ...overrides,
  };
}

describe("DeviceSyncSection broker v2 trust reset flows", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    adapterMocks.handlers = [];
    adapterMocks.listenDeviceSyncRestore.mockResolvedValue(() => Promise.resolve());
    adapterMocks.getDeviceSyncRestore.mockResolvedValue(null);
    hookMocks.useRenameDevice.mockReturnValue({ mutateAsync: vi.fn(), isPending: false });
    hookMocks.useRevokeDevice.mockReturnValue({ mutateAsync: vi.fn(), isPending: false });
    hookMocks.useDevices.mockReturnValue({
      data: [{ id: "dev-1", displayName: "MacBook", trustState: "trusted", isCurrent: true }],
      isLoading: false,
      error: null,
    });
  });

  it("exposes recoverable trust reset under troubleshooting for Vault v2 users", async () => {
    const resetTrustRecoverable = {
      mutateAsync: vi.fn().mockResolvedValue({ success: true, keyVersion: 2 }),
      isPending: false,
    };
    adapterMocks.getBrokerReadiness.mockResolvedValue({
      uiState: brokerUi(),
      status: {
        connect_in: "app",
        vault_schema_version: 2,
        vault_v2_enabled: true,
        vault_v2_required: false,
        upgrade_eligible: false,
        current_root_epoch: 1,
        e2ee_enabled: true,
        trusted_device_count: 1,
        broker_plan_active: true,
        active_connection_count: 1,
        deletion_status: "none",
        recent_auth_valid: true,
        device: null,
        destructive_reset_confirmation: null,
      },
      hasLocalDeviceTrust: true,
      hasStagedTrustReset: false,
      silentUpgradeCompleted: false,
    });
    hookMocks.useSyncStatus.mockReturnValue(
      readyStatus({
        engineStatus: {
          lastCycleStatus: "ok",
          bootstrapRequired: false,
          backgroundRunning: true,
          paused: false,
          portfolioSyncEnabled: false,
        },
      }),
    );
    hookMocks.useSyncActions.mockReturnValue(createActions({ resetTrustRecoverable }));

    renderWithQueryClient(<DeviceSyncSection />);

    fireEvent.click(screen.getByRole("button", { name: "If sync can't be fixed" }));
    const resetBtn = await screen.findByRole("button", {
      name: "Reset trust & keep brokerages",
    });
    fireEvent.click(resetBtn);

    const confirmBtn = await screen.findByRole("button", { name: "Reset trust" });
    fireEvent.click(confirmBtn);

    await waitFor(() =>
      expect(resetTrustRecoverable.mutateAsync).toHaveBeenCalledWith("user_request"),
    );
  });

  it("uses destructive trust reset confirmation in ORPHANED state when Vault v2 exists", async () => {
    const resetTrustDestructive = {
      mutateAsync: vi.fn().mockResolvedValue({
        success: true,
        keyVersion: 2,
        brokerDeletionStatus: "requested",
      }),
      isPending: false,
    };
    adapterMocks.getBrokerReadiness.mockResolvedValue({
      uiState: brokerUi({
        connectAction: "set_up_trust",
        message: "set_up_trust",
        messageRequired: true,
      }),
      status: {
        connect_in: "app",
        vault_schema_version: 2,
        vault_v2_enabled: true,
        vault_v2_required: true,
        upgrade_eligible: false,
        current_root_epoch: 1,
        e2ee_enabled: true,
        trusted_device_count: 0,
        broker_plan_active: true,
        active_connection_count: 1,
        deletion_status: "none",
        recent_auth_valid: true,
        device: null,
        destructive_reset_confirmation: {
          expected_vault_id: "vault-abc",
          expected_root_epoch: 1,
          expected_vault_revision: 3,
        },
      },
      hasLocalDeviceTrust: false,
      hasStagedTrustReset: false,
      silentUpgradeCompleted: false,
    });
    hookMocks.useSyncStatus.mockReturnValue({
      isLoading: false,
      error: null,
      syncState: "ORPHANED",
      trustedDevices: [],
      device: null,
      engineStatus: null,
      refetch: vi.fn(),
    });
    hookMocks.useSyncActions.mockReturnValue(createActions({ resetTrustDestructive }));

    renderWithQueryClient(<DeviceSyncSection />);

    const openBtn = await screen.findByRole("button", {
      name: "Reset trust & disconnect brokerages",
    });
    fireEvent.click(openBtn);

    const dialogButtons = await screen.findAllByRole("button", {
      name: "Reset trust & disconnect brokerages",
    });
    fireEvent.click(dialogButtons[dialogButtons.length - 1]);

    await waitFor(() =>
      expect(resetTrustDestructive.mutateAsync).toHaveBeenCalledWith({
        expectedVaultId: "vault-abc",
        expectedRootEpoch: 1,
        expectedVaultRevision: 3,
        reason: "all_devices_lost",
      }),
    );
  });

  describe("when this device lost its signing key", () => {
    const status = {
      connect_in: "app",
      vault_schema_version: 2,
      trusted_device_count: 2,
      destructive_reset_confirmation: {
        expected_vault_id: "vault-abc",
        expected_root_epoch: 1,
        expected_vault_revision: 3,
      },
    };

    beforeEach(() => {
      hookMocks.useSyncStatus.mockReturnValue({
        isLoading: false,
        error: null,
        syncState: "READY",
        trustedDevices: [],
        device: { id: "device-1", trustState: "trusted" },
        engineStatus: null,
        refetch: vi.fn(),
      });
    });

    function renderPairAgain(revoke: () => Promise<unknown>) {
      const calls: string[] = [];
      const step = (name: string, result?: unknown) =>
        vi.fn().mockImplementation(() => {
          calls.push(name);
          return Promise.resolve(result);
        });
      adapterMocks.getBrokerReadiness.mockResolvedValue({
        uiState: brokerUi({ connectAction: "pair_again", message: "signing_key_missing" }),
        status,
      });
      const revokeDevice = vi.fn().mockImplementation(() => {
        calls.push("revoke");
        return revoke();
      });
      const enableSync = step("enable", { needsPairing: true });
      hookMocks.useRevokeDevice.mockReturnValue({ mutateAsync: revokeDevice, isPending: false });
      hookMocks.useSyncActions.mockReturnValue(
        createActions({
          clearSyncData: { mutateAsync: step("clear"), isPending: false },
          enableSync: { mutateAsync: enableSync, isPending: false },
        }),
      );
      renderWithQueryClient(<DeviceSyncSection />);
      return { calls, revokeDevice, enableSync };
    }

    it("unpairs, enrolls again with sync off and opens pairing in one step", async () => {
      const { calls, revokeDevice, enableSync } = renderPairAgain(() => Promise.resolve());
      fireEvent.click(await screen.findByRole("button", { name: "Connect this device again" }));

      expect(await screen.findByRole("dialog")).toBeInTheDocument();
      expect(calls).toEqual(["revoke", "clear", "enable"]);
      expect(revokeDevice).toHaveBeenCalledWith("device-1");
      expect(enableSync).toHaveBeenCalledWith({ portfolioSyncEnabled: false });
    });

    it("keeps the device as it is when unpairing fails", async () => {
      const { calls } = renderPairAgain(() => Promise.reject(new Error("offline")));
      const button = await screen.findByRole("button", { name: "Connect this device again" });
      fireEvent.click(button);

      await waitFor(() => expect(calls).toEqual(["revoke"]));
      await waitFor(() => expect(button).not.toBeDisabled());
      expect(screen.queryByRole("dialog")).toBeNull();
    });

    it("goes to the confirmed full reset when it was the only trusted device", async () => {
      adapterMocks.getBrokerReadiness.mockResolvedValue({
        uiState: brokerUi({ connectAction: "reset", message: "signing_key_missing" }),
        status: { ...status, trusted_device_count: 1 },
      });
      hookMocks.useSyncActions.mockReturnValue(
        createActions({ resetTrustDestructive: { mutateAsync: vi.fn(), isPending: false } }),
      );

      renderWithQueryClient(<DeviceSyncSection />);

      expect(
        await screen.findByRole("button", { name: "Reset trust & disconnect brokerages" }),
      ).toBeEnabled();
      expect(screen.queryByTestId("pair-again-prompt")).toBeNull();
    });
  });

  it("invalidates broker readiness and inventory after trust-only pairing completes", async () => {
    hookMocks.useSyncStatus.mockReturnValue({
      isLoading: false,
      error: null,
      syncState: "READY",
      trustedDevices: [{ id: "trusted-1", name: "Laptop", platform: "mac", lastSeenAt: null }],
      device: { trustState: "untrusted" },
      engineStatus: null,
      refetch: vi.fn(),
    });
    hookMocks.useDevices.mockReturnValue({ data: [], isLoading: false, error: null });
    hookMocks.useSyncActions.mockReturnValue(createActions());

    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    queryClient.setQueryData([QueryKeys.BROKER_READINESS, false], {
      uiState: brokerUi({
        connectAction: "set_up_trust",
        message: "set_up_trust",
        messageRequired: true,
      }),
    });
    queryClient.setQueryData([QueryKeys.BROKER_CONNECTIONS], []);
    queryClient.setQueryData([QueryKeys.BROKER_ACCOUNTS], []);

    render(
      <QueryClientProvider client={queryClient}>
        <DeviceSyncSection />
      </QueryClientProvider>,
    );

    fireEvent.click(screen.getByRole("button", { name: "Connect this device" }));
    fireEvent.click(await screen.findByRole("button", { name: "Complete pairing stub" }));

    await waitFor(() => {
      expect(queryClient.getQueryState([QueryKeys.BROKER_READINESS, false])?.isInvalidated).toBe(
        true,
      );
      expect(queryClient.getQueryState([QueryKeys.BROKER_CONNECTIONS])?.isInvalidated).toBe(true);
      expect(queryClient.getQueryState([QueryKeys.BROKER_ACCOUNTS])?.isInvalidated).toBe(true);
    });
  });

  it("offers confirmed destructive trust reset from REGISTERED state when the user lost their only trusted physical device", async () => {
    const actions = createActions();
    hookMocks.useSyncStatus.mockReturnValue({
      isLoading: false,
      error: null,
      syncState: "REGISTERED",
      trustedDevices: [
        { id: "lost-laptop", name: "Lost MacBook", platform: "mac", lastSeenAt: null },
      ],
      device: { id: "new-laptop", trustState: "untrusted" },
      engineStatus: null,
      refetch: vi.fn(),
    });
    hookMocks.useDevices.mockReturnValue({ data: [], isLoading: false, error: null });
    hookMocks.useSyncActions.mockReturnValue(actions);
    adapterMocks.getBrokerReadiness.mockResolvedValue({
      readiness: {
        state: "trust_required",
        mandatory: true,
        vault_schema_version: 2,
        active_connection_count: 1,
      },
      uiState: brokerUi({
        connectAction: "set_up_trust",
        message: "set_up_trust",
        messageRequired: true,
      }),
      status: {
        connect_in: "app",
        vault_schema_version: 2,
        vault_v2_enabled: true,
        vault_v2_required: false,
        upgrade_eligible: false,
        current_root_epoch: 1,
        e2ee_enabled: true,
        trusted_device_count: 1,
        broker_plan_active: true,
        active_connection_count: 1,
        deletion_status: "none",
        recent_auth_valid: true,
        device: {
          trusted: false,
          signing_key_bound: false,
          signing_key_id: null,
          trusted_key_version: null,
        },
        destructive_reset_confirmation: {
          expected_vault_id: "11111111-1111-4111-8111-111111111111",
          expected_root_epoch: 1,
          expected_vault_revision: 3,
        },
      },
      hasLocalDeviceTrust: false,
      hasStagedTrustReset: false,
      silentUpgradeCompleted: false,
    });

    renderWithQueryClient(<DeviceSyncSection />);

    const resetSection = await screen.findByTestId("registered-destructive-reset");
    // Collapsed by default when other trusted devices are listed.
    expect(
      within(resetSection).queryByRole("button", {
        name: /Reset trust & disconnect brokerages/i,
      }),
    ).toBeNull();
    fireEvent.click(
      within(resetSection).getByRole("button", {
        name: /Can't access any of your trusted devices/i,
      }),
    );

    const triggerButton = within(resetSection).getByRole("button", {
      name: /Reset trust & disconnect brokerages/i,
    });
    fireEvent.click(triggerButton);

    const dialog = await screen.findByTestId("destructive-trust-reset-dialog");
    const confirmButton = within(dialog).getByRole("button", {
      name: /Reset trust & disconnect brokerages/i,
    });
    fireEvent.click(confirmButton);

    await waitFor(() => {
      expect(actions.resetTrustDestructive?.mutateAsync).toHaveBeenCalledWith({
        expectedVaultId: "11111111-1111-4111-8111-111111111111",
        expectedRootEpoch: 1,
        expectedVaultRevision: 3,
        reason: "all_devices_lost",
      });
    });
  });

  it("renders a dedicated recovery card instead of a stuck skeleton when in RECOVERY state with no device", async () => {
    const actions = createActions();
    hookMocks.useSyncActions.mockReturnValue(actions);
    hookMocks.useSyncStatus.mockReturnValue({
      ...readyStatus(),
      syncState: "RECOVERY",
      device: null,
    });

    renderWithQueryClient(<DeviceSyncSection />);

    const card = await screen.findByTestId("device-sync-recovery-card");
    const setupAgainButton = within(card).getByRole("button", {
      name: /Set up this device again/i,
    });
    fireEvent.click(setupAgainButton);

    await waitFor(() => {
      expect(actions.handleRecovery.mutateAsync).toHaveBeenCalledTimes(1);
    });
  });

  it("uses conditional reset wording in REGISTERED state when other trusted devices exist", async () => {
    const actions = createActions();
    hookMocks.useSyncActions.mockReturnValue(actions);
    hookMocks.useSyncStatus.mockReturnValue({
      ...readyStatus(),
      syncState: "REGISTERED",
      device: { id: "dev-new", displayName: "New Laptop", trustState: "untrusted" },
      trustedDevices: [{ id: "dev-peer", displayName: "Existing Mac" }],
    });
    adapterMocks.getBrokerReadiness.mockResolvedValue({
      uiState: brokerUi({ connectAction: "set_up_trust", canManageConnections: false }),
      status: {
        connect_in: "app",
        vault_schema_version: 2,
        vault_v2_enabled: true,
        vault_v2_required: false,
        upgrade_eligible: false,
        current_root_epoch: 1,
        e2ee_enabled: true,
        trusted_device_count: 1,
        broker_plan_active: true,
        active_connection_count: 1,
        deletion_status: "none",
        recent_auth_valid: true,
        device: {
          trusted: false,
          signing_key_bound: false,
          signing_key_id: null,
          trusted_key_version: null,
        },
        destructive_reset_confirmation: {
          expected_vault_id: "11111111-1111-4111-8111-111111111111",
          expected_root_epoch: 1,
          expected_vault_revision: 3,
        },
      },
      hasLocalDeviceTrust: false,
      hasStagedTrustReset: false,
      silentUpgradeCompleted: false,
    });

    renderWithQueryClient(<DeviceSyncSection />);

    const resetSection = await screen.findByTestId("registered-destructive-reset");
    const disclosureButton = within(resetSection).getByRole("button", {
      name: /Can't access any of your trusted devices/i,
    });
    expect(disclosureButton).toHaveAttribute("aria-expanded", "false");
    fireEvent.click(disclosureButton);
    expect(disclosureButton).toHaveAttribute("aria-expanded", "true");
    expect(
      within(resetSection).getByText(/Resetting trust disconnects your brokerage connections/i),
    ).toBeInTheDocument();
    expect(within(resetSection).queryByText(/No trusted device is available/i)).toBeNull();
  });

  it("shows Connect this device in FRESH state when broker readiness reports existing trusted peers", async () => {
    const enableSync = {
      mutateAsync: vi.fn().mockResolvedValue({ needsPairing: true }),
      isPending: false,
      error: null,
    };
    hookMocks.useSyncActions.mockReturnValue(createActions({ enableSync }));
    hookMocks.useSyncStatus.mockReturnValue({
      isLoading: false,
      error: null,
      syncState: "FRESH",
      trustedDevices: [],
      device: null,
      engineStatus: null,
      refetch: vi.fn(),
    });
    adapterMocks.getBrokerReadiness.mockResolvedValue({
      uiState: brokerUi({
        connectAction: "set_up_trust",
        canManageConnections: false,
        message: "set_up_trust",
        messageRequired: true,
        launchPrompt: "none",
      }),
      status: {
        connect_in: "app",
        vault_schema_version: 2,
        vault_v2_enabled: true,
        vault_v2_required: true,
        upgrade_eligible: false,
        current_root_epoch: 1,
        e2ee_enabled: true,
        trusted_device_count: 1,
        broker_plan_active: true,
        active_connection_count: 1,
        deletion_status: "none",
        recent_auth_valid: true,
        device: {
          trusted: false,
          signing_key_bound: false,
          signing_key_id: null,
          trusted_key_version: null,
        },
        destructive_reset_confirmation: null,
      },
      hasLocalDeviceTrust: false,
      hasStagedTrustReset: false,
      silentUpgradeCompleted: false,
    });

    renderWithQueryClient(<DeviceSyncSection />);

    const connectButton = await screen.findByRole("button", { name: /Connect this device/i });
    expect(screen.queryByRole("button", { name: /Trust this device/i })).toBeNull();
    fireEvent.click(connectButton);
    await waitFor(() =>
      expect(enableSync.mutateAsync).toHaveBeenCalledWith({ portfolioSyncEnabled: false }),
    );
  });

  it("turns portfolio sync back off when cancelling a first-setup restore", async () => {
    const setPortfolioSyncEnabled = {
      mutateAsync: vi.fn().mockResolvedValue(undefined),
      isPending: false,
      error: null,
    };
    hookMocks.useSyncActions.mockReturnValue(createActions({ setPortfolioSyncEnabled }));
    const op = restoreOp({
      operationId: "op-cancel-first-setup",
      phase: "awaiting_consent",
      reason: "first_setup",
    });
    adapterMocks.getDeviceSyncRestore.mockResolvedValue(op);
    adapterMocks.cancelDeviceSyncRestore.mockResolvedValue({ ...op, phase: "cancelled" });
    hookMocks.useSyncStatus.mockReturnValue(readyStatus());

    renderWithQueryClient(<DeviceSyncSection />);
    fireEvent.click(await screen.findByRole("button", { name: "Cancel setup" }));

    await waitFor(() => expect(setPortfolioSyncEnabled.mutateAsync).toHaveBeenCalledWith(false));
  });

  it("preserves portfolio sync when cancelling a stale-cursor recovery restore", async () => {
    const setPortfolioSyncEnabled = {
      mutateAsync: vi.fn().mockResolvedValue(undefined),
      isPending: false,
      error: null,
    };
    hookMocks.useSyncActions.mockReturnValue(createActions({ setPortfolioSyncEnabled }));
    const op = restoreOp({
      operationId: "op-cancel-recovery",
      phase: "awaiting_consent",
      reason: "recovery",
    });
    adapterMocks.getDeviceSyncRestore.mockResolvedValue(op);
    adapterMocks.cancelDeviceSyncRestore.mockResolvedValue({ ...op, phase: "cancelled" });
    hookMocks.useSyncStatus.mockReturnValue(readyStatus());

    renderWithQueryClient(<DeviceSyncSection />);
    fireEvent.click(await screen.findByRole("button", { name: "Cancel setup" }));

    await waitFor(() =>
      expect(adapterMocks.cancelDeviceSyncRestore).toHaveBeenCalledWith("op-cancel-recovery"),
    );
    expect(setPortfolioSyncEnabled.mutateAsync).not.toHaveBeenCalled();
  });

  it("preserves portfolio sync when cancelling a restore with unknown reason", async () => {
    const setPortfolioSyncEnabled = {
      mutateAsync: vi.fn().mockResolvedValue(undefined),
      isPending: false,
      error: null,
    };
    hookMocks.useSyncActions.mockReturnValue(createActions({ setPortfolioSyncEnabled }));
    const op = restoreOp({
      operationId: "op-cancel-unknown",
      phase: "awaiting_consent",
      reason: undefined,
    });
    adapterMocks.getDeviceSyncRestore.mockResolvedValue(op);
    adapterMocks.cancelDeviceSyncRestore.mockResolvedValue({ ...op, phase: "cancelled" });
    hookMocks.useSyncStatus.mockReturnValue(
      readyStatus({
        engineStatus: null,
      }),
    );

    renderWithQueryClient(<DeviceSyncSection />);
    fireEvent.click(await screen.findByRole("button", { name: "Cancel setup" }));

    await waitFor(() =>
      expect(adapterMocks.cancelDeviceSyncRestore).toHaveBeenCalledWith("op-cancel-unknown"),
    );
    expect(setPortfolioSyncEnabled.mutateAsync).not.toHaveBeenCalled();
  });

  it("shows source-choice banner copy, reports restore_needed, and hides Pause/Resume Sync while setup awaits source confirmation", async () => {
    hookMocks.useSyncActions.mockReturnValue(createActions());
    const op = restoreOp({
      operationId: "op-source-hidden",
      phase: "awaiting_source_confirmation",
      localIsEmpty: true,
    });
    adapterMocks.getDeviceSyncRestore.mockResolvedValue(op);
    hookMocks.useSyncStatus.mockReturnValue(
      readyStatus({
        engineStatus: {
          ...readyStatus().engineStatus!,
          backgroundRunning: true,
          paused: false,
          lastCycleStatus: "wait_snapshot",
        },
      }),
    );

    renderWithQueryClient(<DeviceSyncSection />);

    // Hide the modal so the inline RestoreBanner is shown.
    fireEvent.click(await screen.findByRole("button", { name: "Hide" }));

    const banner = await screen.findByTestId("restore-banner");
    expect(
      within(banner).getByText(/Choose which device should start Device Sync/i),
    ).toBeInTheDocument();
    expect(within(banner).queryByText(/replace this profile's data/i)).toBeNull();
    expect(screen.queryByRole("button", { name: /Pause Sync/i })).toBeNull();
    expect(screen.queryByRole("button", { name: /Resume Sync/i })).toBeNull();
    expect(screen.getByLabelText("Sync needs to finish setting up")).toBeInTheDocument();
  });
});

function renderWithQueryClient(ui: ReactElement) {
  const queryClient = new QueryClient({
    defaultOptions: {
      queries: {
        retry: false,
      },
    },
  });

  return render(<QueryClientProvider client={queryClient}>{ui}</QueryClientProvider>);
}

async function flushAsyncWork() {
  await act(async () => {
    for (let i = 0; i < 5; i += 1) {
      await Promise.resolve();
    }
    if (vi.isFakeTimers()) {
      await vi.advanceTimersByTimeAsync(50);
    } else {
      await new Promise((resolve) => setTimeout(resolve, 20));
    }
  });
}
