import { act, fireEvent, render, screen, waitFor } from "@/test/render";
import { QueryClient, QueryClientProvider, useMutation } from "@tanstack/react-query";
import { Activity } from "react";
import { beforeEach, expect, it, vi } from "vitest";
import { createInstance } from "i18next";
import { I18nextProvider } from "react-i18next";
import { SUPPORTED_LOCALE_CODES } from "@/i18n/locales";
import copy from "@/i18n/locales/en/settings.json";
import { BackupRestoreForm } from "./backup-restore-form";
const mocks = vi.hoisted(() => ({
  create: vi.fn(),
  remove: vi.fn(),
  retry: vi.fn(),
  loading: false,
  error: false,
  removing: false,
  useRemove: (() => undefined) as () => unknown,
  web: true,
  download: vi.fn(),
  data: [
    {
      filename: "old.db",
      sizeBytes: 4096,
      modifiedAt: "2026-09-01T12:00:00Z",
      protection: "encrypted",
      reason: "manual",
    },
  ],
}));
vi.mock("@/adapters", () => ({
  get isWeb() {
    return mocks.web;
  },
  openDatabaseBackupFolder: vi.fn(),
  downloadDatabaseBackup: mocks.download,
}));
vi.mock("@/hooks/use-platform", () => ({
  usePlatform: () => ({ platform: { is_desktop: false } }),
  useIsMobileViewport: () => false,
}));
vi.mock("./use-backup-restore", () => ({
  useBackupRestore: () => ({
    backups: {
      data: mocks.data,
      isPending: mocks.loading,
      isError: mocks.error,
      refetch: mocks.retry,
    },
    create: { mutate: mocks.create, isPending: false },
    remove: mocks.useRemove(),
  }),
}));
vi.mock("./backup-export-dialog", () => ({
  BackupExportDialog: ({ filename }: { filename: string }) => <p>Exporting {filename}</p>,
}));
vi.mock("./backup-import-dialog", () => ({
  BackupImportDialog: ({ filename }: { filename?: string }) => (
    <p>Inspecting {filename || "picked file"}</p>
  ),
}));
beforeEach(() => {
  vi.clearAllMocks();
  mocks.removing = false;
  mocks.useRemove = () => ({ mutateAsync: mocks.remove, isPending: mocks.removing });
  mocks.loading = false;
  mocks.error = false;
  mocks.web = true;
  mocks.data = [
    {
      filename: "old.db",
      sizeBytes: 4096,
      modifiedAt: "2026-09-01T12:00:00Z",
      protection: "encrypted",
      reason: "manual",
    },
  ];
});
function openRowMenu(name: RegExp | string) {
  fireEvent.click(screen.getByRole("button", { name }));
}
it("shows actual snapshot protection and exports the selected snapshot", () => {
  render(<BackupRestoreForm />);
  expect(screen.getByText(new RegExp(copy.backup_protection_encrypted))).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: /^Export Backup from Sep 1, 2026/ }));
  expect(screen.getByText("Exporting old.db")).toBeVisible();
});
it("native opens review for saved snapshots and disables unavailable snapshots", () => {
  mocks.web = false;
  mocks.data.push({
    ...mocks.data[0],
    filename: "unknown.db",
    modifiedAt: "2026-09-02T12:00:00Z",
    protection: "unavailable",
  });
  render(<BackupRestoreForm />);
  expect(screen.getByRole("button", { name: /^Restore Backup from Sep 2, 2026/ })).toBeDisabled();
  openRowMenu(/^Options for backup from Sep 2, 2026/);
  expect(screen.getByRole("menuitem", { name: "Export" })).toHaveAttribute("aria-disabled", "true");
  expect(screen.getByRole("menuitem", { name: "Delete" })).not.toHaveAttribute("aria-disabled");
  fireEvent.keyDown(screen.getByRole("menu"), { key: "Escape" });
  fireEvent.click(screen.getByRole("button", { name: /^Restore Backup from Sep 1, 2026/ }));
  expect(screen.getByText("Inspecting old.db")).toBeVisible();
});
it("native offers file restore alongside managed creation", () => {
  mocks.web = false;
  render(<BackupRestoreForm />);
  fireEvent.click(screen.getByRole("button", { name: copy.backup_now }));
  expect(mocks.create).toHaveBeenCalled();
  openRowMenu("More options");
  fireEvent.click(screen.getByRole("menuitem", { name: copy.backup_restore_from_file }));
  expect(screen.getByText("Inspecting picked file")).toBeVisible();
});
it("shows list failure and retry instead of an empty success state", () => {
  mocks.error = true;
  render(<BackupRestoreForm />);
  expect(screen.getByRole("alert")).toHaveTextContent(copy.backup_action_failed);
  fireEvent.click(screen.getByRole("button", { name: "Retry" }));
  expect(mocks.retry).toHaveBeenCalled();
});

it("keeps original server snapshots behind an explicit key warning, including unavailable keys", async () => {
  mocks.data[0].protection = "unavailable";
  render(<BackupRestoreForm />);
  expect(screen.queryByText(copy.backup_original_warning)).not.toBeInTheDocument();
  openRowMenu(/^Options for backup from Sep 1, 2026/);
  fireEvent.click(screen.getByRole("menuitem", { name: copy.backup_original_advanced }));
  expect(screen.getByText(copy.backup_original_warning)).toBeVisible();
  // No plain link: the download goes through the authenticated adapter call.
  expect(screen.queryByRole("link", { name: copy.backup_original_save })).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: copy.backup_original_save }));
  await waitFor(() => expect(mocks.download).toHaveBeenCalledWith("old.db"));
  expect(screen.queryByText(copy.backup_original_warning)).not.toBeInTheDocument();
});

it("shows a download error when the same backup's dialog is still open", async () => {
  mocks.download.mockRejectedValueOnce(new Error("boom"));
  render(<BackupRestoreForm />);
  openRowMenu(/^Options for backup from Sep 1, 2026/);
  fireEvent.click(screen.getByRole("menuitem", { name: copy.backup_original_advanced }));
  fireEvent.click(screen.getByRole("button", { name: copy.backup_original_save }));
  await waitFor(() =>
    expect(screen.getByRole("alert")).toHaveTextContent(/Could not download that backup/),
  );
});

it("does not show a late download error in a different backup's dialog", async () => {
  mocks.data.push({
    ...mocks.data[0],
    filename: "new.db",
    modifiedAt: "2026-09-02T12:00:00Z",
  });
  let failDownload!: (reason: unknown) => void;
  mocks.download.mockImplementationOnce(
    () =>
      new Promise((_resolve, reject) => {
        failDownload = reject;
      }),
  );
  render(<BackupRestoreForm />);
  // Open A's original-file dialog and start its download.
  openRowMenu(/^Options for backup from Sep 1, 2026/);
  fireEvent.click(screen.getByRole("menuitem", { name: copy.backup_original_advanced }));
  fireEvent.click(screen.getByRole("button", { name: copy.backup_original_save }));
  await waitFor(() => expect(mocks.download).toHaveBeenCalledWith("old.db"));
  // Close A's dialog and open B's while A's download is still pending.
  fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
  openRowMenu(/^Options for backup from Sep 2, 2026/);
  fireEvent.click(screen.getByRole("menuitem", { name: copy.backup_original_advanced }));
  expect(screen.getByText(copy.backup_original_warning)).toBeVisible();
  // A's download now fails: B's dialog must not show A's error.
  await act(async () => {
    failDownload(new Error("boom"));
  });
  await waitFor(() => expect(screen.queryByRole("alert")).not.toBeInTheDocument());
});

it("does not offer a server snapshot URL on native", () => {
  mocks.web = false;
  render(<BackupRestoreForm />);
  openRowMenu(/^Options for backup from Sep 1, 2026/);
  expect(screen.getByRole("menuitem", { name: "Export" })).toBeInTheDocument();
  expect(screen.queryByText(copy.backup_original_advanced)).not.toBeInTheDocument();
});

it("web offers backup management without any restore controls", () => {
  render(<BackupRestoreForm />);
  expect(
    screen.queryByRole("button", { name: copy.backup_restore_from_file }),
  ).not.toBeInTheDocument();
  expect(
    screen.queryByRole("button", { name: /^Restore Backup from Sep 1, 2026/ }),
  ).not.toBeInTheDocument();
  expect(screen.getByRole("button", { name: /^Export Backup from Sep 1, 2026/ })).toBeEnabled();
  openRowMenu(/^Options for backup from Sep 1, 2026/);
  expect(screen.getByRole("menuitem", { name: "Delete" })).not.toHaveAttribute("aria-disabled");
  fireEvent.keyDown(screen.getByRole("menu"), { key: "Escape" });
  fireEvent.click(screen.getByRole("button", { name: copy.backup_now }));
  expect(mocks.create).toHaveBeenCalled();
});

const catalogs = import.meta.glob<Record<string, string>>(
  "../../../i18n/locales/*/{common,settings}.json",
  {
    eager: true,
    import: "default",
  },
);

it.each(SUPPORTED_LOCALE_CODES)(
  "localizes delete confirmation and pending copy in %s",
  async (locale) => {
    const common = catalogs[`../../../i18n/locales/${locale}/common.json`];
    const settings = catalogs[`../../../i18n/locales/${locale}/settings.json`];
    const i18n = createInstance();
    await i18n.init({
      lng: locale,
      fallbackLng: false,
      resources: { [locale]: { common, settings } },
      interpolation: { escapeValue: false },
    });
    const view = () => (
      <I18nextProvider i18n={i18n}>
        <BackupRestoreForm />
      </I18nextProvider>
    );
    const { rerender } = render(view());
    const menu = document.querySelector<HTMLElement>('[aria-haspopup="menu"]')!;
    fireEvent.click(menu);
    fireEvent.click(screen.getByRole("menuitem", { name: common.delete }));
    expect(screen.getByRole("button", { name: common.cancel })).toBeVisible();
    mocks.remove.mockReturnValue(
      new Promise(() => {
        /* Keep the delete in flight. */
      }),
    );
    fireEvent.click(screen.getByRole("button", { name: common.delete }));
    expect(mocks.remove).toHaveBeenCalledWith("old.db");
    mocks.removing = true;
    rerender(view());
    expect(screen.getByRole("button", { name: settings.backup_deleting })).toBeDisabled();
  },
);
it("closes the delete prompt once the delete ends while its phone screen is out of sight", async () => {
  // A phone screen kept under another one is a hidden <Activity>; left open,
  // the prompt would offer to delete a backup that is gone.
  let finish: () => void = () => undefined;
  function useSlowRemove() {
    return useMutation({ mutationFn: () => new Promise<void>((resolve) => (finish = resolve)) });
  }
  mocks.useRemove = useSlowRemove;
  const client = new QueryClient();
  const view = (hidden: boolean) => (
    <QueryClientProvider client={client}>
      <Activity mode={hidden ? "hidden" : "visible"}>
        <BackupRestoreForm />
      </Activity>
    </QueryClientProvider>
  );
  const deleteStatus = () => client.getMutationCache().getAll()[0]?.state.status;
  // jsdom never ends the closing animation, so a closed dialog stays in the page.
  const promptOpen = () => screen.queryByRole("dialog")?.hasAttribute("data-open") ?? false;
  const { rerender } = render(view(false));
  openRowMenu(/^Options for backup from Sep 1, 2026/);
  fireEvent.click(screen.getByRole("menuitem", { name: "Delete" }));
  fireEvent.click(screen.getByRole("button", { name: "Delete" }));
  await waitFor(() => expect(deleteStatus()).toBe("pending"));
  expect(promptOpen()).toBe(true);

  rerender(view(true));
  act(() => finish());
  await waitFor(() => expect(deleteStatus()).toBe("success"));
  rerender(view(false));

  await waitFor(() => expect(promptOpen()).toBe(false));
});
