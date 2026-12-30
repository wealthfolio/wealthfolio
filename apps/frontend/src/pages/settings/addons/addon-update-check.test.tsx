import { onlineManager, QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { AddonUpdateCheckResult } from "@wealthfolio/addon-sdk";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { InstalledAddon } from "@/adapters";
import { QueryKeys } from "@/lib/query-keys";
import AddonSettingsPage from "./addon-settings";

vi.mock("@/addons/addons-runtime-context", () => ({
  getDynamicNavItems: () => [],
  subscribeToNavigationUpdates: () => () => {},
}));
vi.mock("@/pages/layouts/navigation/addon-navigation-pins", () => ({
  useAddonNavigationPins: () => ({
    isAddonPinned: () => false,
    setAddonPinned: vi.fn(),
  }),
}));
vi.mock("@/pages/layouts/mobile-stack/use-mobile-stack", () => ({
  useBackNavigation: () => vi.fn(),
}));
vi.mock("./components/addon-permission-dialog", () => ({
  PermissionDialog: ({
    open,
    onApprove,
  }: {
    open: boolean;
    onApprove?: (hosts: string[]) => void;
  }) => (open ? <button onClick={() => onApprove?.([])}>Approve</button> : null),
}));
vi.mock("./components/addon-store-browser", () => ({
  AddonStoreBrowser: () => null,
}));
vi.mock("./components/rating-dialog", () => ({ RatingDialog: () => null }));
vi.mock("@/addons/addons-core", () => ({ reloadAllAddons: vi.fn() }));

const mocks = vi.hoisted(() => ({
  getInstalledAddons: vi.fn(),
  checkAddonUpdate: vi.fn(),
  checkAllAddonUpdates: vi.fn(),
  setAddonUpdateCheck: vi.fn(),
  installFromStaging: vi.fn(),
  openUrlInBrowser: vi.fn(),
  toast: vi.fn(),
}));

vi.mock("@/adapters", () => ({
  isTauri: false,
  logger: { error: vi.fn() },
  getInstalledAddons: mocks.getInstalledAddons,
  checkAddonUpdate: mocks.checkAddonUpdate,
  checkAllAddonUpdates: mocks.checkAllAddonUpdates,
  setAddonUpdateCheck: mocks.setAddonUpdateCheck,
  downloadAddonForReview: () => Promise.resolve({ metadata: {} }),
  installFromStaging: mocks.installFromStaging,
  openUrlInBrowser: mocks.openUrlInBrowser,
}));

vi.mock("@wealthfolio/ui/components/ui/use-toast", () => ({
  useToast: () => ({ toast: mocks.toast }),
}));

const RELEASE_URL = "https://github.com/someone/community/releases/tag/v1.2.0";

// What the host stores and answers, so each test follows one add-on through it.
let host: {
  version: string;
  officialVersion: string;
  repository: string;
  checked: boolean;
  githubError?: string;
};

function installedAddons(): InstalledAddon[] {
  return [
    {
      metadata: {
        id: "community",
        name: "Community",
        version: host.version,
        enabled: true,
        updateCheckEnabled: host.checked || undefined,
      },
      filePath: "/addons/community",
      isZipAddon: true,
      updateCheckRepository: host.repository,
    },
    {
      metadata: {
        id: "official",
        name: "Official",
        version: host.officialVersion,
        enabled: true,
      },
      filePath: "/addons/official",
      isZipAddon: true,
    },
  ];
}

function updateResults(): AddonUpdateCheckResult[] {
  const none = {
    currentVersion: host.version,
    latestVersion: host.version,
    updateAvailable: false,
  };
  const community: AddonUpdateCheckResult = !host.checked
    ? {
        addonId: "community",
        updateInfo: none,
        error: "Addon community not found",
      }
    : host.githubError
      ? { addonId: "community", updateInfo: none, error: host.githubError }
      : {
          addonId: "community",
          updateInfo:
            host.version === "1.2.0"
              ? none
              : {
                  currentVersion: host.version,
                  latestVersion: "1.2.0",
                  updateAvailable: true,
                  releaseUrl: `https://github.com/${host.repository}/releases/tag/v1.2.0`,
                },
        };
  return [
    community,
    {
      addonId: "official",
      updateInfo: {
        currentVersion: host.officialVersion,
        latestVersion: "2.0.0",
        updateAvailable: host.officialVersion !== "2.0.0",
        downloadUrl: "https://addons.wealthfolio.app/official.zip",
        releaseNotes: "Fixes",
      },
    },
  ];
}

function createQueryClient() {
  return new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
}

function renderPage(queryClient = createQueryClient()) {
  render(
    <QueryClientProvider client={queryClient}>
      <AddonSettingsPage />
    </QueryClientProvider>,
  );
  return queryClient;
}

async function tileOf(name: string) {
  const heading = await screen.findByRole("heading", { name });
  return within(heading.closest<HTMLElement>('[class*="sm:p-6"]')!);
}

const SWITCH = { name: "Check for updates" };
const never = new Promise<never>(() => undefined);

describe("community add-on update check", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    host = {
      version: "1.1.0",
      officialVersion: "1.0.0",
      repository: "someone/community",
      checked: false,
    };
    mocks.getInstalledAddons.mockImplementation(() => Promise.resolve(installedAddons()));
    mocks.checkAllAddonUpdates.mockImplementation(() => Promise.resolve(updateResults()));
    mocks.checkAddonUpdate.mockImplementation((addonId: string) =>
      Promise.resolve(updateResults().find((result) => result.addonId === addonId)),
    );
    mocks.setAddonUpdateCheck.mockImplementation((_addonId: string, enabled: boolean) => {
      host.checked = enabled;
      return Promise.resolve(installedAddons()[0].metadata);
    });
  });

  it("is offered, off, only for an add-on that names a GitHub repository", async () => {
    renderPage();
    const community = await tileOf("Community");
    const toggle = community.getByRole("switch", SWITCH);
    expect(toggle).not.toBeChecked();
    expect(toggle).toHaveAccessibleDescription(/someone\/community.*IP address/);
    expect((await tileOf("Official")).queryByRole("switch", SWITCH)).toBeNull();

    // The store not knowing the add-on is normal, not a problem to show.
    await screen.findByText("2.0.0");
    expect(community.queryByText(/not found/)).toBeNull();
  });

  it("announces a release once turned on, and hides it once turned off", async () => {
    renderPage();
    const community = await tileOf("Community");
    await screen.findByText("2.0.0");
    fireEvent.click(community.getByRole("switch", SWITCH));

    const link = await community.findByRole("link", { name: "View release" });
    expect(mocks.setAddonUpdateCheck).toHaveBeenCalledExactlyOnceWith("community", true);
    expect(community.getByRole("switch", SWITCH)).toBeChecked();
    expect(community.getByText("1.2.0")).toBeInTheDocument();
    expect(community.getByText(/“Install from file”/)).toBeInTheDocument();
    expect(community.queryByRole("button", { name: "Update" })).toBeNull();
    expect(community.queryByRole("link", { name: "Release notes" })).toBeNull();
    fireEvent.click(link);
    expect(mocks.openUrlInBrowser).toHaveBeenCalledExactlyOnceWith(RELEASE_URL);

    // A store update keeps its own button and link.
    const official = await tileOf("Official");
    expect(official.getByRole("button", { name: "Update" })).toBeEnabled();
    expect(official.getByRole("link", { name: "Release notes" })).toBeInTheDocument();
    expect(official.queryByText(/“Install from file”/)).toBeNull();

    fireEvent.click(community.getByRole("switch", SWITCH));
    await waitFor(() => expect(community.getByRole("switch", SWITCH)).not.toBeChecked());
    expect(community.queryByRole("link", { name: "View release" })).toBeNull();
    expect(official.getByRole("button", { name: "Update" })).toBeInTheDocument();

    // Only the add-on that was turned on was checked again, and only then.
    expect(mocks.checkAddonUpdate).toHaveBeenCalledExactlyOnceWith("community");
    expect(mocks.checkAllAddonUpdates).toHaveBeenCalledOnce();
    expect(mocks.toast).toHaveBeenCalledOnce();
  });

  it("still announces the release after leaving the page and coming back", async () => {
    const queryClient = renderPage();
    await screen.findByText("2.0.0");
    fireEvent.click((await tileOf("Community")).getByRole("switch", SWITCH));
    await screen.findByRole("link", { name: "View release" });

    cleanup();
    renderPage(queryClient);
    expect(await screen.findByRole("link", { name: "View release" })).toBeInTheDocument();
    expect(mocks.checkAllAddonUpdates).toHaveBeenCalledOnce();
  });

  it("is not undone by the check that was already running", async () => {
    const beforeTheChoice = updateResults();
    let endRunningCheck = () => undefined as void;
    mocks.checkAllAddonUpdates.mockReturnValue(
      new Promise((resolve) => {
        endRunningCheck = () => resolve(beforeTheChoice);
      }),
    );
    renderPage();
    const community = await tileOf("Community");
    fireEvent.click(community.getByRole("switch", SWITCH));
    await waitFor(() => expect(community.getByRole("switch", SWITCH)).toBeChecked());

    endRunningCheck();
    expect(await community.findByRole("link", { name: "View release" })).toBeInTheDocument();
    expect(await screen.findByText("2.0.0")).toBeInTheDocument();
  });

  it("saves the choice while the device is offline", async () => {
    const queryClient = createQueryClient();
    queryClient.setQueryData([QueryKeys.INSTALLED_ADDONS], installedAddons());
    onlineManager.setOnline(false);
    try {
      renderPage(queryClient);
      const community = await tileOf("Community");
      fireEvent.click(community.getByRole("switch", SWITCH));
      await waitFor(() => expect(community.getByRole("switch", SWITCH)).toBeChecked());
      expect(community.getByRole("switch", SWITCH)).not.toHaveAttribute("data-disabled");
    } finally {
      onlineManager.setOnline(true);
    }
  });

  it("drops the announcement once the new version is installed from a file", async () => {
    host.checked = true;
    const queryClient = renderPage();
    const community = await tileOf("Community");
    await community.findByRole("link", { name: "View release" });

    host.version = "1.2.0";
    mocks.checkAllAddonUpdates.mockReturnValue(never);
    await queryClient.invalidateQueries({ queryKey: [QueryKeys.INSTALLED_ADDONS] });
    await waitFor(() => expect(community.queryByRole("link", { name: "View release" })).toBeNull());
    expect((await tileOf("Official")).getByRole("button", { name: "Update" })).toBeEnabled();
  });

  it("does not show the release of a repository the add-on no longer names", async () => {
    host.checked = true;
    const queryClient = renderPage();
    const community = await tileOf("Community");
    await community.findByRole("link", { name: "View release" });

    // The same version, now published from another repository: the switch is off.
    host.repository = "someone-else/community";
    host.checked = false;
    await queryClient.invalidateQueries({ queryKey: [QueryKeys.INSTALLED_ADDONS] });
    await waitFor(() => expect(community.getByRole("switch", SWITCH)).not.toBeChecked());

    mocks.checkAddonUpdate.mockReturnValue(never);
    fireEvent.click(community.getByRole("switch", SWITCH));
    await waitFor(() => expect(community.getByRole("switch", SWITCH)).toBeChecked());
    expect(community.queryByRole("link", { name: "View release" })).toBeNull();
  });

  it("drops a store announcement once updated, before the next check ends", async () => {
    renderPage();
    const official = await tileOf("Official");
    fireEvent.click(await official.findByRole("button", { name: "Update" }));
    mocks.checkAllAddonUpdates.mockReturnValue(never);
    mocks.installFromStaging.mockImplementation(() => {
      host.officialVersion = "2.0.0";
      return Promise.resolve();
    });
    fireEvent.click(await screen.findByRole("button", { name: "Approve" }));

    await waitFor(() => expect(mocks.checkAllAddonUpdates).toHaveBeenCalledTimes(2));
    expect(official.queryByRole("button", { name: "Update" })).toBeNull();
  });

  it.each([
    ["ADDON_NO_RELEASE", /No published release/],
    ["ADDON_RELEASE_CHECK_FAILED", /GitHub could not be checked/],
  ])("explains %s without touching the other add-ons", async (code, message) => {
    host.checked = true;
    host.githubError = code;
    renderPage();
    const community = await tileOf("Community");
    expect(await community.findByRole("status")).toHaveTextContent(message);
    expect(community.getByRole("switch", SWITCH)).toHaveAccessibleDescription(message);
    const official = await tileOf("Official");
    expect(official.getByRole("button", { name: "Update" })).toBeEnabled();
    expect(official.queryByText(message)).toBeNull();
  });

  it("keeps the switch as it was when the choice can't be saved", async () => {
    mocks.setAddonUpdateCheck.mockRejectedValue(new Error("disk full"));
    renderPage();
    const community = await tileOf("Community");
    fireEvent.click(community.getByRole("switch", SWITCH));
    await waitFor(() =>
      expect(mocks.toast).toHaveBeenCalledWith(
        expect.objectContaining({
          variant: "destructive",
          description: "There was a problem updating your settings.",
        }),
      ),
    );
    await waitFor(() =>
      expect(community.getByRole("switch", SWITCH)).not.toHaveAttribute("data-disabled"),
    );
    expect(community.getByRole("switch", SWITCH)).not.toBeChecked();
  });
});
