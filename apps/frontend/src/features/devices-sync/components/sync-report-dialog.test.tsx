import type { BackendSyncDiagnosticReport } from "@/adapters/types";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { SyncReportDialog, sanitizeDiagnosticReport } from "./sync-report-dialog";

const adapterMocks = vi.hoisted(() => ({
  openFileSaveDialog: vi.fn().mockResolvedValue(true),
}));

vi.mock("@/adapters", () => adapterMocks);

const serviceMocks = vi.hoisted(() => ({
  getDiagnosticReport: vi.fn(),
}));

vi.mock("../services/sync-service", () => ({
  syncService: {
    getDiagnosticReport: serviceMocks.getDiagnosticReport,
  },
}));

vi.mock("../utils/error-messages", () => ({
  logSyncError: vi.fn(),
  userFacingSyncErrorMessage: (err: unknown) => String(err),
}));

const sampleReport: BackendSyncDiagnosticReport = {
  generatedAt: "2026-12-09T12:00:00Z",
  appVersion: "3.13.1",
  os: "macos",
  syncSchemaVersion: 7,
  deviceIdPrefix: "dev-1234",
  paused: false,
  busy: false,
  backgroundRunning: true,
  bootstrapRequired: false,
  cursor: 42,
  waitingToSend: 0,
  unresolvedOutgoing: 0,
  updateNeeded: false,
  consecutiveFailures: 0,
  lastCycleStatus: "ok",
  lastSuccessfulCheckAt: "2026-12-09T11:59:00Z",
  lastPushAt: "2026-12-09T11:55:00Z",
  lastPullAt: "2026-12-09T11:59:00Z",
  nextRetryAt: null,
  recentCycles: [
    {
      finishedAt: "2026-12-09T11:59:00Z",
      status: "ok",
      pushedCount: 1,
      pulledCount: 2,
      cursor: 42,
      durationMs: 118,
    },
  ],
};

describe("SyncReportDialog and privacy allowlist", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    serviceMocks.getDiagnosticReport.mockResolvedValue(sampleReport);
  });

  it("strips any unexpected sensitive fields from diagnostic reports", () => {
    const poisoned = {
      ...sampleReport,
      accessToken: "secret-bearer-token",
      rootKey: "base64-root-key",
      signedUrl: "https://r2.example.com/signed?X-Amz-Signature=deadbeef",
      accountName: "TD Checking 1234",
      symbol: "AAPL",
      amount: 99999.99,
      recentCycles: [
        {
          ...sampleReport.recentCycles[0],
          payload: "should-not-appear",
          errorDetail: "https://r2.example.com/secret",
        },
      ],
    } as unknown as BackendSyncDiagnosticReport;

    const sanitized = sanitizeDiagnosticReport(poisoned);
    const serialized = JSON.stringify(sanitized);

    expect(serialized).not.toContain("secret-bearer-token");
    expect(serialized).not.toContain("base64-root-key");
    expect(serialized).not.toContain("X-Amz-Signature");
    expect(serialized).not.toContain("TD Checking");
    expect(serialized).not.toContain("AAPL");
    expect(serialized).not.toContain("99999");
    expect(serialized).not.toContain("should-not-appear");
    expect(serialized).not.toContain("https://");
    expect(sanitized.deviceIdPrefix).toBe("dev-1234");
    expect(sanitized.cursor).toBe(42);
    expect(sanitized.recentCycles).toHaveLength(1);
  });

  it("loads, previews, and copies the sanitized report JSON", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.assign(navigator, { clipboard: { writeText } });

    render(<SyncReportDialog open={true} onOpenChange={vi.fn()} />);

    const preview = await screen.findByTestId("sync-report-preview");
    expect(preview.textContent).toContain('"syncSchemaVersion": 7');
    expect(preview.textContent).toContain('"deviceIdPrefix": "dev-1234"');

    fireEvent.click(screen.getByRole("button", { name: "Copy report" }));

    await waitFor(() => {
      expect(writeText).toHaveBeenCalledTimes(1);
    });
    expect(writeText.mock.calls[0][0]).toContain('"appVersion": "3.13.1"');
  });
});
