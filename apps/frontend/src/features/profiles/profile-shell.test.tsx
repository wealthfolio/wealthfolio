import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, expect, it, vi, type MockInstance } from "vitest";
import { nativeTouches } from "../../adapters/tauri/native-navigation";
import { profileChangesChannel } from "./api";
import { ProfileShell } from "./profile-shell";
import { ProfileMenu } from "./profile-menu";
import { MobileProfileMenu } from "./mobile-profile-menu";
import { AddonExternalUrlConfirmDialog } from "@/addons/addon-external-url-confirm-dialog";
import {
  getAddonExternalUrlConfirmation,
  requestAddonExternalUrlConfirmation,
} from "@/addons/addon-external-url-confirm";
import { AddonRedirectListener } from "@/addons/addon-redirect-listener";
import {
  assertAddonRedirectFlowsAvailable,
  startAddonRedirectFlow,
} from "@/addons/addon-redirect-flow";
const mocks = vi.hoisted(() => ({
  isWeb: true,
  isMobile: false,
  changed: () => {},
  ready: () => {},
  databaseChanged: () => {},
  command: vi.fn(),
  admitted: vi.fn(() => true),
  reload: vi.fn(),
  listen: vi.fn(async () => async () => {}),
}));
vi.mock("@/lib/reload-application", () => ({ reloadApplication: mocks.reload }));
vi.mock("@/hooks/use-platform", () => ({
  usePlatform: () => ({ isMobile: mocks.isMobile, isDesktop: !mocks.isMobile, loading: false }),
}));
vi.mock("@/adapters", () => ({
  get isWeb() {
    return mocks.isWeb;
  },
  listenPortfolioUpdateStart: mocks.listen,
  isTauri: true,
  getPlatform: async () => ({ is_desktop: true }),
  listenAddonRedirect: async () => async () => {},
  logger: { error: vi.fn() },
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (_event: string, callback: () => void) => {
    if (_event === "profile-session-changed") mocks.changed = callback;
    if (_event === "app:ready") mocks.ready = callback;
    if (_event === "database-state-changed") mocks.databaseChanged = callback;
    return () => {};
  }),
}));
vi.mock("./api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./api")>()),
  profileCommand: mocks.command,
  profileChangesChannel: new EventTarget(),
}));
vi.mock("./auth-bridge", () => ({ isNativeAuthPending: () => false }));
vi.mock("./session", () => ({
  installProfileSession: mocks.admitted,
  hasProfileSession: () => false,
  profileScope: () => "scope",
  matchesProfileScope: (scopeId: string) => scopeId === "scope",
  revokeProfileSession: () => window.dispatchEvent(new Event("wealthfolio:profile-locked")),
}));
const profile = { id: "a", name: "Personal", avatarId: "clay-pebble-animated", lockEnabled: false };
const unlocked = {
  profiles: [profile],
  session: { profileId: "a", scopeId: "scope" },
  starting: false,
};
const mount = () =>
  render(
    <QueryClientProvider client={new QueryClient()}>
      <ProfileShell>
        <ProfileMenu collapsed />
        <div>Private portfolio</div>
      </ProfileShell>
    </QueryClientProvider>,
  );
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  Reflect.deleteProperty(navigator, "clipboard");
});
beforeEach(() => {
  vi.stubGlobal(
    "Image",
    class {
      src = "";
      decode() {
        return Promise.resolve();
      }
    },
  );
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  vi.clearAllMocks();
  mocks.isWeb = true;
  mocks.command.mockResolvedValue(unlocked);
});
it.each(["Lock Wealthfolio", "Switch profile"])(
  "unmounts financial providers immediately on %s from the profile menu",
  async (action) => {
    if (action === "Lock Wealthfolio")
      mocks.command.mockResolvedValue({
        ...unlocked,
        profiles: [{ ...profile, lockEnabled: true }],
      });
    else
      mocks.command.mockResolvedValue({
        ...unlocked,
        profiles: [profile, { ...profile, id: "b", name: "Family" }],
      });
    mount();
    expect(await screen.findByText("Private portfolio")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Profile menu for Personal" }));
    const item = await screen.findByRole("menuitem", { name: action });
    mocks.command.mockResolvedValue({ ...unlocked, session: null });
    fireEvent.click(item);
    expect(screen.queryByText("Private portfolio")).not.toBeInTheDocument();
    expect(mocks.command).toHaveBeenCalledWith("lock_profile", { preserveAuth: false });
    expect(
      await screen.findByRole("heading", {
        name: "Who's using Wealthfolio?",
      }),
    ).toBeInTheDocument();
  },
);
it.each([true, false])(
  "opens an unprotected profile directly and keeps settings available (web: %s)",
  async (isWeb) => {
    mocks.isWeb = isWeb;
    mount();
    expect(await screen.findByText("Private portfolio")).toBeInTheDocument();
    expect(
      screen.queryByRole("heading", { name: "Who's using Wealthfolio?" }),
    ).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Profile menu for Personal" }));
    expect(await screen.findByRole("menuitem", { name: "Profile settings" })).toBeInTheDocument();
    expect(screen.getByRole("menuitem", { name: "Add profile" })).toBeInTheDocument();
    expect(screen.queryByRole("menuitem", { name: "Switch profile" })).not.toBeInTheDocument();
    expect(screen.queryByRole("menuitem", { name: "Lock Wealthfolio" })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("menuitem", { name: "Profile settings" }));
    fireEvent.click(await screen.findByRole("button", { name: "Enable password" }));
    expect(screen.getByLabelText("New password")).toBeInTheDocument();
    expect(screen.queryByLabelText("Current password or recovery code")).not.toBeInTheDocument();
  },
);
it.each([
  "PROFILE_UNAVAILABLE: The profile registry is missing. Restore profiles.json from a backup.",
  "PROFILE_UNAVAILABLE: The profile registry is invalid.",
])("keeps registry startup failures recoverable: %s", async (startupError) => {
  mocks.isWeb = false;
  const failed = { profiles: [], session: null, starting: false, startupError };
  mocks.command.mockResolvedValue(failed);
  mount();
  expect(await screen.findByText("We couldn’t open Wealthfolio")).toBeInTheDocument();
  expect(screen.queryByText("Private portfolio")).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Create profile" })).not.toBeInTheDocument();
  fireEvent.click(screen.getByText("Technical details"));
  expect(screen.getByText(startupError)).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: "Open data folder" }));
  await waitFor(() => expect(mocks.command).toHaveBeenCalledWith("open_profile_data_folder"));
  expect(mocks.reload).not.toHaveBeenCalled();
  await waitFor(() => expect(screen.getByRole("button", { name: "Try again" })).toBeEnabled());
  mocks.command.mockImplementation(async (command: string) => {
    if (command === "retry_profile_startup") throw new Error(startupError);
    return failed;
  });
  fireEvent.click(screen.getByRole("button", { name: "Try again" }));
  expect(
    await screen.findByText("We couldn’t complete that step. Please try again."),
  ).toBeInTheDocument();
  expect(mocks.reload).not.toHaveBeenCalled();
  mocks.command.mockImplementation(async (command: string) =>
    command === "get_profile_state" ? unlocked : null,
  );
  fireEvent.click(screen.getByRole("button", { name: "Try again" }));
  await waitFor(() => expect(mocks.reload).toHaveBeenCalledOnce());
});
it.each([false, true])(
  "requires confirmation before starting fresh and handles failure: %s",
  async (fails) => {
    mocks.isWeb = false;
    const failed = {
      profiles: [],
      session: null,
      starting: false,
      startupError: "PROFILE_UNAVAILABLE: The profile registry is missing.",
    };
    const empty = { ...failed, startupError: null };
    mocks.command.mockResolvedValue(failed);
    mount();
    fireEvent.click(await screen.findByRole("button", { name: "Set up a new profile" }));
    expect(
      screen.getByRole("heading", { name: "Start with an empty profile?" }),
    ).toBeInTheDocument();
    expect(mocks.command).not.toHaveBeenCalledWith("start_new_profile_setup");
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(mocks.command).not.toHaveBeenCalledWith("start_new_profile_setup");
    fireEvent.click(screen.getByRole("button", { name: "Set up a new profile" }));
    mocks.command.mockImplementation((command: string) => {
      if (command === "start_new_profile_setup") {
        return fails
          ? Promise.reject(new Error("Cannot preserve registry files"))
          : Promise.resolve(empty);
      }
      return Promise.resolve(fails ? failed : empty);
    });
    fireEvent.click(screen.getByRole("button", { name: "Continue to setup" }));
    await waitFor(() => expect(mocks.command).toHaveBeenCalledWith("start_new_profile_setup"));
    if (fails) {
      expect(await screen.findByRole("alert")).toHaveTextContent(
        "We couldn’t complete that step. Please try again.",
      );
      expect(screen.getByRole("button", { name: "Continue to setup" })).toBeEnabled();
    } else {
      expect(await screen.findByLabelText("Name")).toHaveValue("");
      expect(screen.getByRole("button", { name: "Enable password" })).toBeInTheDocument();
      expect(
        screen.queryByRole("heading", { name: "We couldn’t open Wealthfolio" }),
      ).not.toBeInTheDocument();
    }
    expect(screen.queryByText("Private portfolio")).not.toBeInTheDocument();
  },
);

it("does not expose a protected profile while startup authorization is pending", async () => {
  mocks.command.mockResolvedValue({
    profiles: [{ ...profile, lockEnabled: true }],
    session: null,
    starting: false,
  });
  mount();
  await screen.findByRole("heading", { name: "Who's using Wealthfolio?" });
  expect(screen.queryByLabelText("Password")).not.toBeInTheDocument();
  expect(screen.queryByText("Private portfolio")).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Personal" }));
  expect(screen.getByLabelText("Password")).toHaveAttribute("type", "password");
  fireEvent.click(screen.getByRole("button", { name: "Show password" }));
  expect(screen.getByLabelText("Password")).toHaveAttribute("type", "text");
  fireEvent.click(screen.getByRole("button", { name: "Hide password" }));
  expect(screen.getByLabelText("Password")).toHaveAttribute("type", "password");
});
it("prompts for the existing password when a migrated profile has a stale unlocked hint", async () => {
  mocks.command.mockImplementation(async (command: string, input?: { proof?: string }) => {
    if (command === "unlock_profile") {
      if (!input?.proof) throw new Error("PROFILE_LOCKED: Unlock this profile to continue.");
      if (input.proof === "wrong password") throw new Error("PROFILE_PASSWORD_INVALID: incorrect");
      return unlocked.session;
    }
    return { ...unlocked, session: null };
  });
  mount();
  fireEvent.click(await screen.findByRole("button", { name: "Personal" }));
  const password = await screen.findByLabelText("Password");
  expect(screen.queryByText("Private portfolio")).not.toBeInTheDocument();
  expect(mocks.reload).not.toHaveBeenCalled();
  // A state read restores the stale registry hint before the user submits their password.
  act(
    () =>
      void profileChangesChannel?.dispatchEvent(new MessageEvent("message", { data: "changed" })),
  );
  await waitFor(() =>
    expect(
      mocks.command.mock.calls.filter(([name]) => name === "get_profile_state").length,
    ).toBeGreaterThanOrEqual(2),
  );
  fireEvent.change(password, { target: { value: "wrong password" } });
  fireEvent.submit(password.closest("form")!);
  await waitFor(() =>
    expect(screen.getByLabelText("Password")).toHaveAttribute("aria-invalid", "true"),
  );
  expect(screen.getByLabelText("Password")).toHaveFocus();
  expect(mocks.reload).not.toHaveBeenCalled();
  fireEvent.change(password, { target: { value: "existing password" } });
  fireEvent.submit(password.closest("form")!);
  await waitFor(() =>
    expect(mocks.command).toHaveBeenCalledWith("unlock_profile", {
      profileId: "a",
      proof: "existing password",
    }),
  );
  await waitFor(() => expect(mocks.reload).toHaveBeenCalled());
});
it("keeps the new recovery code visible after password setup revokes the session", async () => {
  mount();
  fireEvent.click(await screen.findByRole("button", { name: "Profile menu for Personal" }));
  fireEvent.click(await screen.findByRole("menuitem", { name: "Profile settings" }));
  fireEvent.click(screen.getByRole("button", { name: "Enable password" }));
  fireEvent.change(screen.getByLabelText("New password"), {
    target: { value: "my passphrase 🔒" },
  });
  fireEvent.change(screen.getByLabelText("Re-enter password"), {
    target: { value: "my passphrase 🔒" },
  });
  mocks.command.mockImplementation(async (command: string) => {
    if (command === "set_profile_password") return "TEST-RECOVERY-CODE";
    if (command === "get_profile_state") return { ...unlocked, session: null };
    return null;
  });
  await act(async () =>
    fireEvent.click(screen.getByRole("button", { name: /^Save(?: changes)?$/ })),
  );
  await waitFor(() => expect(screen.getByText("TEST-RECOVERY-CODE")).toBeInTheDocument());
  expect(screen.getByRole("button", { name: "I've saved my recovery code" })).toBeInTheDocument();
  expect(screen.queryByText("Private portfolio")).not.toBeInTheDocument();
});

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}
async function menuAction(name: string) {
  fireEvent.click(await screen.findByRole("button", { name: "Profile menu for Personal" }));
  fireEvent.click(await screen.findByRole("menuitem", { name }));
}
it("does not show the chooser while the initial profile state is unresolved", async () => {
  const pending = deferred<typeof unlocked>();
  mocks.command.mockReturnValue(pending.promise);
  mount();
  expect(screen.getByRole("status")).toHaveTextContent("Opening Wealthfolio");
  expect(screen.getByRole("status")).toHaveClass("sr-only");
  expect(screen.getByRole("img", { name: "Wealthfolio" })).toHaveAttribute("src", "/logo-gold.png");
  expect(
    screen.queryByRole("heading", { name: "Who's using Wealthfolio?" }),
  ).not.toBeInTheDocument();
  expect(screen.queryByText("Private portfolio")).not.toBeInTheDocument();
  await act(async () => pending.resolve(unlocked));
  expect(await screen.findByText("Private portfolio")).toBeInTheDocument();
});
it("waits for teardown before allowing profile selection", async () => {
  const closing = deferred<void>();
  mocks.command.mockResolvedValue({
    ...unlocked,
    profiles: [profile, { ...profile, id: "b", name: "Family" }],
  });
  mount();
  await screen.findByText("Private portfolio");
  mocks.command.mockImplementation((command) =>
    command === "lock_profile" ? closing.promise : Promise.resolve({ ...unlocked, session: null }),
  );
  await menuAction("Switch profile");
  expect(screen.getByRole("status")).toHaveTextContent("Locking Wealthfolio");
  expect(screen.queryByRole("button", { name: "Personal" })).not.toBeInTheDocument();
  await act(async () => closing.resolve());
  fireEvent.click(await screen.findByRole("button", { name: "Personal" }));
  await waitFor(() => expect(mocks.reload).toHaveBeenCalledWith({ dashboard: true }));
});
it("keeps failed teardown covered and lets the user retry", async () => {
  mocks.command.mockResolvedValue({
    ...unlocked,
    profiles: [profile, { ...profile, id: "b", name: "Family" }],
  });
  mount();
  await screen.findByText("Private portfolio");
  mocks.command.mockImplementation((command) =>
    command === "lock_profile"
      ? Promise.reject(new Error("Teardown failed"))
      : Promise.resolve(unlocked),
  );
  await menuAction("Switch profile");
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "Something went wrong. Please try again.",
  );
  expect(screen.getByRole("status")).toHaveTextContent("Couldn’t finish locking");
  expect(screen.queryByText("Private portfolio")).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Personal" })).not.toBeInTheDocument();
  mocks.command.mockResolvedValue({ ...unlocked, session: null });
  fireEvent.click(screen.getByRole("button", { name: "Retry" }));
  expect(
    await screen.findByRole("heading", { name: "Who's using Wealthfolio?" }),
  ).toBeInTheDocument();
});
it("opens an unprotected profile from the explicitly requested profile picker", async () => {
  mocks.command.mockResolvedValue({
    ...unlocked,
    profiles: [profile, { ...profile, id: "b", name: "Family" }],
  });
  mount();
  await screen.findByText("Private portfolio");
  mocks.command.mockResolvedValue({ ...unlocked, session: null });
  await menuAction("Switch profile");
  expect(
    await screen.findByRole("heading", { name: "Who's using Wealthfolio?" }),
  ).toBeInTheDocument();
  expect(mocks.reload).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "Personal" }));
  await waitFor(() => expect(mocks.reload).toHaveBeenCalledWith({ dashboard: true }));
});
it("ignores a status read from before a switch started", async () => {
  const old = deferred<typeof unlocked>();
  mocks.command.mockResolvedValue({
    ...unlocked,
    profiles: [profile, { ...profile, id: "b", name: "Family" }],
  });
  mount();
  await screen.findByText("Private portfolio");
  // Hold a real background read, then invalidate it with an explicit switch.
  mocks.command.mockImplementation((command) =>
    command === "get_profile_state" ? old.promise : Promise.resolve(null),
  );
  mocks.command.mockClear();
  act(
    () =>
      void profileChangesChannel?.dispatchEvent(new MessageEvent("message", { data: "changed" })),
  );
  await waitFor(() => expect(mocks.command).toHaveBeenCalledWith("get_profile_state"));
  await menuAction("Switch profile");
  await screen.findByRole("heading", { name: "Who's using Wealthfolio?" });
  await act(async () => old.resolve(unlocked));
  expect(screen.queryByText("Private portfolio")).not.toBeInTheDocument();
});

it("centers the selected profile and lets users go back without retaining credentials", async () => {
  const second = { id: "b", name: "Family", avatarId: "clay-fluff-animated", lockEnabled: true };
  mocks.command.mockResolvedValue({
    profiles: [{ ...profile, lockEnabled: true }, second],
    session: null,
    starting: false,
  });
  mount();
  fireEvent.click(await screen.findByRole("button", { name: "Personal" }));
  fireEvent.change(screen.getByLabelText("Password"), { target: { value: "123456" } });
  expect(screen.getByRole("button", { name: "Personal" })).toHaveAttribute("aria-pressed", "true");
  fireEvent.click(screen.getByRole("button", { name: "Back" }));
  fireEvent.click(await screen.findByRole("button", { name: "Family" }));
  expect(screen.getByLabelText("Password")).toHaveValue("");
  await waitFor(() =>
    expect(screen.queryByRole("button", { name: "Personal" })).not.toBeInTheDocument(),
  );
  expect(screen.queryByText("password required")).not.toBeInTheDocument();
  expect(screen.queryByText("Open profile")).not.toBeInTheDocument();
  fireEvent.change(screen.getByLabelText("Password"), { target: { value: "654321" } });
  fireEvent.click(screen.getByRole("button", { name: "Unlock" }));
  await waitFor(() =>
    expect(mocks.command).toHaveBeenCalledWith("unlock_profile", {
      profileId: "b",
      proof: "654321",
    }),
  );
});

it("does not send another profile's password when selecting an unprotected profile", async () => {
  mocks.command.mockResolvedValue({
    profiles: [
      { ...profile, lockEnabled: true },
      {
        id: "b",
        name: "Family",
        avatarId: "clay-fluff-animated",
        lockEnabled: false,
      },
    ],
    session: null,
    starting: false,
  });
  mount();
  fireEvent.click(await screen.findByRole("button", { name: "Personal" }));
  fireEvent.change(screen.getByLabelText("Password"), { target: { value: "123456" } });
  fireEvent.click(screen.getByRole("button", { name: "Back" }));
  fireEvent.click(await screen.findByRole("button", { name: "Family" }));
  await waitFor(() =>
    expect(mocks.command).toHaveBeenCalledWith("unlock_profile", {
      profileId: "b",
      proof: null,
    }),
  );
});

it("keeps password entry hidden after locking until the selected profile is clicked", async () => {
  const protectedState = { ...unlocked, profiles: [{ ...profile, lockEnabled: true }] };
  mocks.command.mockResolvedValue(protectedState);
  mount();
  await screen.findByText("Private portfolio");
  mocks.command.mockResolvedValue({ ...protectedState, session: null });
  await menuAction("Lock Wealthfolio");
  const selected = await screen.findByRole("button", { name: "Personal" });
  expect(selected).toHaveAttribute("aria-pressed", "true");
  expect(screen.queryByLabelText("Password")).not.toBeInTheDocument();
  fireEvent.click(selected);
  expect(screen.getByLabelText("Password")).toHaveAttribute("type", "password");
});

it("keeps password verification on the lock screen and allows retry after an incorrect password", async () => {
  const locked = { ...unlocked, profiles: [{ ...profile, lockEnabled: true }], session: null };
  mocks.command.mockResolvedValue(locked);
  mount();
  fireEvent.click(await screen.findByRole("button", { name: "Personal" }));
  const input = screen.getByLabelText("Password");
  fireEvent.change(input, { target: { value: "111111" } });
  const pending = deferred<void>();
  mocks.command.mockImplementation((command) =>
    command === "unlock_profile" ? pending.promise : Promise.resolve(locked),
  );
  fireEvent.click(screen.getByRole("button", { name: "Unlock" }));
  expect(input).toBeInTheDocument();
  expect(input).toBeDisabled();
  expect(screen.queryByRole("status")).not.toBeInTheDocument();
  await waitFor(() =>
    expect(mocks.command).toHaveBeenCalledWith("unlock_profile", {
      profileId: "a",
      proof: "111111",
    }),
  );
  expect(input.closest("main")).toHaveClass("profile-centering");
  await act(async () =>
    pending.reject(
      new Error("PROFILE_PASSWORD_INVALID: The password or recovery code is incorrect."),
    ),
  );
  expect(screen.getByLabelText("Password")).toBe(input);
  expect(input).toHaveAttribute("aria-invalid", "true");
  expect(input).toHaveFocus();
  expect(screen.getByRole("alert")).not.toHaveClass("sr-only");
  expect(screen.getByRole("alert")).toHaveTextContent("Incorrect password. Try again.");
  expect(screen.queryByText(/PROFILE_PASSWORD_INVALID/)).not.toBeInTheDocument();
  expect(mocks.reload).not.toHaveBeenCalled();
  fireEvent.change(input, { target: { value: "123456" } });
  expect(input).toHaveAttribute("aria-invalid", "false");
  mocks.command.mockResolvedValue(unlocked.session);
  fireEvent.click(screen.getByRole("button", { name: "Unlock" }));
  await waitFor(() => expect(mocks.reload).toHaveBeenCalled());
  expect(screen.getByRole("status")).toHaveTextContent("Opening Personal");
});

it("only edits the password when its management action is expanded", async () => {
  mount();
  await menuAction("Profile settings");
  expect(screen.queryByLabelText("New password")).not.toBeInTheDocument();
  const toggle = screen.getByRole("button", { name: "Enable password" });
  fireEvent.click(toggle);
  fireEvent.change(screen.getByLabelText("New password"), {
    target: { value: "my passphrase 🔒" },
  });
  fireEvent.change(screen.getByLabelText("Re-enter password"), {
    target: { value: "my passphrase 🔒" },
  });
  fireEvent.click(screen.getByRole("button", { name: "Disable password" }));
  expect(screen.queryByLabelText("New password")).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: /^Save(?: changes)?$/ }));
  await waitFor(() => expect(mocks.reload).toHaveBeenCalled());
  expect(mocks.command.mock.calls.some(([command]) => command === "set_profile_password")).toBe(
    false,
  );
});

it("does not show an addon link request made while profile settings are open", async () => {
  const linkRequest = {
    addonId: "bank-addon",
    addonName: "Bank Sync",
    host: "auth.provider.example",
  };
  render(
    <QueryClientProvider client={new QueryClient()}>
      <ProfileShell>
        <ProfileMenu collapsed />
        <AddonExternalUrlConfirmDialog />
        <div>Private portfolio</div>
      </ProfileShell>
    </QueryClientProvider>,
  );
  expect(await screen.findByText("Private portfolio")).toBeInTheDocument();

  await menuAction("Profile settings");
  expect(screen.queryByText("Private portfolio")).not.toBeInTheDocument();
  await expect(requestAddonExternalUrlConfirmation(linkRequest)).rejects.toThrow(
    "cannot be confirmed right now",
  );

  fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
  expect(await screen.findByText("Private portfolio")).toBeInTheDocument();
  expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
  expect(getAddonExternalUrlConfirmation()).toBeNull();
});

it("cancels a waiting addon sign-in when profile settings open", async () => {
  // The desktop path: web flows also need a server relay.
  mocks.isWeb = false;
  render(
    <QueryClientProvider client={new QueryClient()}>
      <ProfileShell>
        <ProfileMenu collapsed />
        <AddonRedirectListener />
        <div>Private portfolio</div>
      </ProfileShell>
    </QueryClientProvider>,
  );
  expect(await screen.findByText("Private portfolio")).toBeInTheDocument();
  await waitFor(() => expect(() => assertAddonRedirectFlowsAvailable()).not.toThrow());
  const flow = startAddonRedirectFlow("bank-addon", "state-0123456789abcdef", "scope");
  const cancelled = expect(flow).rejects.toThrow("The sign-in was cancelled");

  await menuAction("Profile settings");
  expect(screen.queryByText("Private portfolio")).not.toBeInTheDocument();
  await cancelled;
  expect(() => assertAddonRedirectFlowsAvailable()).toThrow(
    "Sign-in results cannot be received right now",
  );

  fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
  expect(await screen.findByText("Private portfolio")).toBeInTheDocument();
});

it("requires proof and removes an existing password only when disabling is saved", async () => {
  const protectedState = { ...unlocked, profiles: [{ ...profile, lockEnabled: true }] };
  mocks.command.mockResolvedValue(protectedState);
  mount();
  await menuAction("Profile settings");
  fireEvent.click(screen.getByRole("button", { name: "Disable password" }));
  expect(screen.queryByLabelText("New password")).not.toBeInTheDocument();
  expect(screen.getByLabelText("Current password or recovery code")).toBeRequired();
  expect(mocks.command.mock.calls.some(([command]) => command === "set_profile_password")).toBe(
    false,
  );
  fireEvent.change(screen.getByLabelText("Current password or recovery code"), {
    target: { value: "123456" },
  });
  mocks.command.mockImplementation((command) =>
    Promise.resolve(command === "get_profile_state" ? protectedState : null),
  );
  fireEvent.click(screen.getByRole("button", { name: /^Save(?: changes)?$/ }));
  await waitFor(() =>
    expect(mocks.command).toHaveBeenCalledWith(
      "set_profile_password",
      { proof: "123456", password: null },
      true,
    ),
  );
  await waitFor(() => expect(mocks.reload).toHaveBeenCalledWith({ dashboard: false }));
});

it.each(["setup", "change", "recovery"])(
  "requires matching passwords before any %s mutation",
  async (flow) => {
    const protectedState = {
      ...unlocked,
      profiles: [{ ...profile, lockEnabled: flow !== "setup" }],
      session: flow === "recovery" ? null : unlocked.session,
    };
    mocks.command.mockResolvedValue(protectedState);
    mount();
    if (flow === "recovery") {
      fireEvent.click(await screen.findByRole("button", { name: "Personal" }));
      fireEvent.click(screen.getByRole("button", { name: "Forgot password?" }));
      fireEvent.change(screen.getByLabelText("Recovery code"), {
        target: { value: "RECOVERY-CODE" },
      });
    } else {
      await menuAction("Profile settings");
      if (flow === "setup")
        fireEvent.click(screen.getByRole("button", { name: "Enable password" }));
      else
        fireEvent.change(screen.getByLabelText("Current password or recovery code"), {
          target: { value: "123456" },
        });
    }
    const password = "  My passphrase é🔒  ";
    fireEvent.change(screen.getByLabelText("New password"), { target: { value: password } });
    fireEvent.change(screen.getByLabelText("Re-enter password"), {
      target: { value: "different password" },
    });
    mocks.command.mockClear();
    fireEvent.click(screen.getByRole("button", { name: /^(?:Save(?: changes)?|Reset password)$/ }));
    expect(await screen.findByText("Passwords do not match.")).toBeInTheDocument();
    expect(screen.getByLabelText("Re-enter password")).toHaveFocus();
    expect(mocks.command).not.toHaveBeenCalled();
    fireEvent.change(screen.getByLabelText("Re-enter password"), { target: { value: password } });
    expect(screen.queryByText("Passwords do not match.")).not.toBeInTheDocument();
    mocks.command.mockImplementation((command) => {
      if (command === "set_profile_password" || command === "recover_profile_password")
        return Promise.resolve("NEW-RECOVERY-CODE");
      if (command === "get_profile_state")
        return Promise.resolve({ ...protectedState, session: null });
      return Promise.resolve(null);
    });
    fireEvent.click(screen.getByRole("button", { name: /^(?:Save(?: changes)?|Reset password)$/ }));
    await screen.findByText("NEW-RECOVERY-CODE");
    if (flow === "recovery") {
      expect(mocks.command).toHaveBeenCalledWith("recover_profile_password", {
        profileId: "a",
        recoveryCode: "RECOVERY-CODE",
        password,
      });
    } else {
      expect(mocks.command).toHaveBeenCalledWith(
        "set_profile_password",
        {
          proof: flow === "setup" ? null : "123456",
          password,
        },
        true,
      );
    }
  },
);

it("removes a password with current proof and reopens without a profile picker", async () => {
  mocks.command.mockResolvedValue({ ...unlocked, profiles: [{ ...profile, lockEnabled: true }] });
  mount();
  await menuAction("Profile settings");
  fireEvent.change(screen.getByLabelText("New password"), {
    target: { value: "discard this password" },
  });
  fireEvent.change(screen.getByLabelText("Re-enter password"), {
    target: { value: "different password" },
  });
  fireEvent.click(screen.getByRole("button", { name: "Disable password" }));
  expect(screen.queryByLabelText("Re-enter password")).not.toBeInTheDocument();
  fireEvent.change(screen.getByLabelText("Current password or recovery code"), {
    target: { value: "old password" },
  });
  mocks.command.mockResolvedValue(null);
  fireEvent.click(screen.getByRole("button", { name: /^Save(?: changes)?$/ }));
  await waitFor(() =>
    expect(mocks.command).toHaveBeenCalledWith(
      "set_profile_password",
      {
        proof: "old password",
        password: null,
      },
      true,
    ),
  );
  await waitFor(() => expect(mocks.reload).toHaveBeenCalledWith({ dashboard: false }));
  expect(mocks.command).toHaveBeenCalledWith("unlock_profile", { profileId: "a", proof: null });
  expect(
    screen.queryByRole("heading", { name: "Who's using Wealthfolio?" }),
  ).not.toBeInTheDocument();
});

it("deletes the last profile and returns to an empty profile picker", async () => {
  localStorage.setItem("profile:a:chart", "private preference");
  localStorage.setItem("profile:b:chart", "keep");
  mount();
  fireEvent.click(await screen.findByRole("button", { name: "Profile menu for Personal" }));
  fireEvent.click(await screen.findByRole("menuitem", { name: "Profile settings" }));
  fireEvent.click(screen.getByRole("button", { name: "Delete profile" }));
  fireEvent.change(screen.getByLabelText("Type Personal to confirm"), {
    target: { value: "Personal" },
  });
  mocks.command.mockImplementation(async (command: string) => {
    if (command === "get_profile_state") return { profiles: [], session: null, starting: false };
    return null;
  });
  const buttons = screen.getAllByRole("button", { name: "Delete profile" });
  fireEvent.click(buttons[buttons.length - 1]);
  expect(await screen.findByRole("button", { name: "Create profile" })).toBeInTheDocument();
  expect(localStorage.getItem("profile:a:chart")).toBeNull();
  expect(localStorage.getItem("profile:b:chart")).toBe("keep");
  expect(mocks.command).toHaveBeenCalledWith(
    "delete_profile",
    { profileId: "a", confirmation: "Personal", proof: "" },
    true,
  );
  expect(screen.queryByText("Private portfolio")).not.toBeInTheDocument();
});

it("can create a protected profile and shows recovery before unlocking it", async () => {
  const locked = { ...unlocked, session: null };
  const created = { id: "b", name: "Family", avatarId: "default", lockEnabled: true };
  mocks.command.mockImplementation((command) =>
    Promise.resolve(
      command === "create_profile" ? { ...created, recoveryCode: "ABCD-1234" } : locked,
    ),
  );
  mount();
  fireEvent.click(await screen.findByRole("button", { name: "Add profile" }));
  fireEvent.change(screen.getByLabelText("Name"), { target: { value: "Family" } });
  expect(
    screen
      .getByRole("group", { name: "All avatars" })
      .compareDocumentPosition(screen.getByRole("button", { name: "Save" })) &
      Node.DOCUMENT_POSITION_FOLLOWING,
  ).toBeTruthy();

  fireEvent.click(screen.getByRole("button", { name: "Enable password" }));
  fireEvent.change(screen.getByLabelText("New password"), { target: { value: "123" } });
  fireEvent.change(screen.getByLabelText("Re-enter password"), { target: { value: "123" } });
  fireEvent.click(screen.getByRole("button", { name: "Save" }));
  const passwordField = screen.getByLabelText("New password");
  const lengthError = screen.getByRole("alert");
  expect(lengthError).toHaveTextContent("Use 4–128 characters for your password.");
  expect(lengthError).toHaveAttribute("id", "profile-password-error");
  expect(passwordField).toHaveAttribute("aria-describedby", lengthError.id);
  expect(passwordField).toHaveAttribute("aria-invalid", "true");
  expect(passwordField).toHaveFocus();
  fireEvent.change(screen.getByLabelText("New password"), { target: { value: "1234" } });
  expect(screen.queryByText("Use 4–128 characters for your password.")).not.toBeInTheDocument();
  fireEvent.change(screen.getByLabelText("Re-enter password"), {
    target: { value: "different password" },
  });
  fireEvent.click(screen.getByRole("button", { name: "Save" }));
  expect(screen.getByText("Passwords do not match.")).toBeInTheDocument();
  expect(mocks.command).not.toHaveBeenCalledWith("create_profile", expect.anything());
  fireEvent.change(screen.getByLabelText("Re-enter password"), {
    target: { value: "1234" },
  });
  fireEvent.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByText("ABCD-1234")).toBeInTheDocument();
  const copy = vi
    .fn()
    .mockRejectedValueOnce(new Error("clipboard unavailable"))
    .mockResolvedValue(undefined);
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText: copy } });
  fireEvent.click(screen.getByRole("button", { name: "Copy recovery code" }));
  expect(
    await screen.findByText("Couldn't copy the code. Select it and copy it manually."),
  ).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Copy recovery code" }));
  expect(await screen.findByText("Copied to clipboard")).toBeInTheDocument();
  expect(copy).toHaveBeenLastCalledWith("ABCD-1234");

  expect(mocks.command).toHaveBeenCalledWith("create_profile", {
    name: "Family",
    avatarId: "default",
    password: "1234",
  });
  expect(mocks.command).not.toHaveBeenCalledWith("unlock_profile", expect.anything());
  expect(mocks.reload).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "I've saved my recovery code" }));
  await waitFor(() =>
    expect(mocks.command).toHaveBeenCalledWith("unlock_profile", {
      profileId: "b",
      proof: "1234",
    }),
  );
  await waitFor(() => expect(mocks.reload).toHaveBeenCalled());
});

it("keeps password setup optional when creating a profile", async () => {
  const locked = { ...unlocked, session: null };
  mocks.command.mockImplementation((command) =>
    Promise.resolve(
      command === "create_profile"
        ? { id: "b", name: "Family", avatarId: "default", lockEnabled: false, recoveryCode: null }
        : locked,
    ),
  );
  mount();
  fireEvent.click(await screen.findByRole("button", { name: "Add profile" }));
  fireEvent.change(screen.getByLabelText("Name"), { target: { value: "Family" } });
  fireEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(mocks.reload).toHaveBeenCalled());
  expect(mocks.command).toHaveBeenCalledWith("create_profile", {
    name: "Family",
    avatarId: "default",
    password: null,
  });
  expect(mocks.command).toHaveBeenCalledWith("unlock_profile", { profileId: "b", proof: null });
});

it("shows recovery-code errors inline and returns to the selected profile unlock", async () => {
  const locked = { ...unlocked, session: null, profiles: [{ ...profile, lockEnabled: true }] };
  mocks.command.mockImplementation((command) =>
    command === "recover_profile_password"
      ? Promise.reject(new Error("PROFILE_PASSWORD_INVALID: invalid recovery"))
      : Promise.resolve(locked),
  );
  mount();
  fireEvent.click(await screen.findByRole("button", { name: "Personal" }));
  fireEvent.click(screen.getByRole("button", { name: "Forgot password?" }));
  expect(screen.getByRole("heading", { name: "Reset your password" })).toBeInTheDocument();
  const code = screen.getByLabelText("Recovery code");
  expect(code).toHaveFocus();
  fireEvent.change(code, { target: { value: "incorrect" } });
  fireEvent.change(screen.getByLabelText("New password"), { target: { value: "1234" } });
  fireEvent.change(screen.getByLabelText("Re-enter password"), { target: { value: "1234" } });
  fireEvent.click(screen.getByRole("button", { name: "Reset password" }));
  expect(
    await screen.findByText("This recovery code is incorrect. Check it and try again."),
  ).toBeInTheDocument();
  expect(code).toHaveAttribute("aria-describedby", "profile-recovery-error");
  fireEvent.change(code, { target: { value: "replacement" } });
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Back to unlock" }));
  expect(screen.getByLabelText("Password")).toHaveValue("");
  expect(screen.getByRole("button", { name: "Unlock" })).toBeInTheDocument();
});

it("offers a prominent create action when there are no profiles", async () => {
  mocks.command.mockResolvedValue({ profiles: [], session: null, starting: false });
  mount();
  const title = await screen.findByRole("heading", { name: "Create your first profile" });
  expect(title).not.toHaveClass("sr-only");
  const create = screen.getByRole("button", { name: "Create profile" });
  expect(create).not.toHaveClass("profile-lock-add");
  fireEvent.click(create);
  expect(screen.getByRole("heading", { name: "Create a profile" })).toBeInTheDocument();
  expect(screen.getByLabelText("Name")).toBeInTheDocument();
});

it("keeps the native profile open when switching to another app", async () => {
  mocks.isWeb = false;
  mount();
  expect(await screen.findByText("Private portfolio")).toBeInTheDocument();
  const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(true);
  try {
    fireEvent(document, new Event("visibilitychange"));
    expect(mocks.command).not.toHaveBeenCalledWith("lock_profile", expect.anything());
    expect(screen.getByText("Private portfolio")).toBeInTheDocument();
  } finally {
    hidden.mockRestore();
  }
});

it("does not poll native profile state after startup settles", async () => {
  vi.useFakeTimers();
  mocks.isWeb = false;
  mount();
  await act(async () => {});
  expect(screen.getByText("Private portfolio")).toBeInTheDocument();
  await act(async () => {
    await vi.advanceTimersByTimeAsync(60_000);
  });
  expect(
    mocks.command.mock.calls.filter(([command]) => command === "get_profile_state"),
  ).toHaveLength(1);
});

it("reloads after native session subscription failure without admitting financial content", async () => {
  mocks.isWeb = false;
  const { listen } = await import("@tauri-apps/api/event");
  vi.mocked(listen).mockRejectedValueOnce(new Error("Session subscription failed"));
  mount();
  const retry = await screen.findByRole("button", { name: "Retry" });
  expect(listen).toHaveBeenCalledWith("profile-session-changed", expect.any(Function));
  expect(mocks.command).not.toHaveBeenCalled();
  expect(screen.queryByText("Private portfolio")).not.toBeInTheDocument();
  fireEvent.click(retry);
  await waitFor(() => expect(mocks.reload).toHaveBeenCalledTimes(1));
  expect(mocks.command).not.toHaveBeenCalled();
  expect(mocks.admitted).not.toHaveBeenCalled();
  expect(screen.queryByText("Private portfolio")).not.toBeInTheDocument();
});

it("uses native startup and lock events without polling", async () => {
  vi.useFakeTimers();
  mocks.isWeb = false;
  mocks.command.mockResolvedValueOnce({ profiles: [profile], session: null, starting: true });
  mount();
  await act(async () => {});
  expect(screen.queryByText("Private portfolio")).not.toBeInTheDocument();
  await act(async () => {
    await vi.advanceTimersByTimeAsync(10_000);
  });
  expect(mocks.command).toHaveBeenCalledTimes(1);
  await act(async () => mocks.ready());
  expect(screen.getByText("Private portfolio")).toBeInTheDocument();
  await act(async () => {
    await vi.advanceTimersByTimeAsync(60_000);
  });
  expect(
    mocks.command.mock.calls.filter(([command]) => command === "get_profile_state"),
  ).toHaveLength(2);
  mocks.command.mockResolvedValue({ ...unlocked, session: null });
  await act(async () => {
    mocks.changed();
  });
  expect(screen.queryByText("Private portfolio")).not.toBeInTheDocument();
  expect(screen.getByRole("heading", { name: "Who's using Wealthfolio?" })).toBeInTheDocument();
});

it("says why startup could not open the only profile", async () => {
  mocks.isWeb = false;
  const failure = "PROFILE_UNAVAILABLE: The profile credential store could not be accessed.";
  mocks.command.mockResolvedValueOnce({ profiles: [profile], session: null, starting: true });
  mount();
  await act(async () => {});
  mocks.command.mockResolvedValue({
    profiles: [profile],
    session: null,
    starting: false,
    autoOpenError: failure,
  });
  await act(async () => mocks.ready());
  expect(screen.getByRole("heading", { name: "Who's using Wealthfolio?" })).toBeInTheDocument();
  expect(screen.getByRole("alert")).toHaveTextContent(
    "We couldn’t access your saved sign-in details. Unlock your device and try again.",
  );
  expect(screen.queryByText("We couldn’t open Wealthfolio")).not.toBeInTheDocument();
  const pending = deferred<void>();
  mocks.command.mockImplementation((command) =>
    command === "unlock_profile"
      ? pending.promise
      : Promise.resolve({ profiles: [profile], session: null, starting: false }),
  );
  fireEvent.click(screen.getByRole("button", { name: "Personal" }));
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  await waitFor(() =>
    expect(mocks.command).toHaveBeenCalledWith("unlock_profile", { profileId: "a", proof: null }),
  );
  await act(async () => pending.reject(new Error(failure)));
  expect(screen.getByRole("alert")).toHaveTextContent(
    "We couldn’t access your saved sign-in details. Unlock your device and try again.",
  );
});

const profileStateReads = () =>
  mocks.command.mock.calls.filter(([command]) => command === "get_profile_state").length;

it.each([true, false])("never polls web profile state (active: %s)", async (active) => {
  vi.useFakeTimers();
  mocks.command.mockResolvedValue({ ...unlocked, session: active ? unlocked.session : null });
  mount();
  await act(async () => {});
  await act(async () => {
    await vi.advanceTimersByTimeAsync(300_000);
  });
  expect(profileStateReads()).toBe(1);
});

it("refreshes only when visibility changes to visible", async () => {
  const visibility = vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
  try {
    mount();
    await act(async () => {});
    await act(async () => document.dispatchEvent(new Event("visibilitychange")));
    expect(profileStateReads()).toBe(1);
    visibility.mockReturnValue("visible");
    await act(async () => document.dispatchEvent(new Event("visibilitychange")));
    expect(profileStateReads()).toBe(2);
  } finally {
    visibility.mockRestore();
  }
});

it.each([
  ["web session admitted", true, true, 1],
  ["web session rejected", true, false, 0],
  ["desktop session", false, true, 0],
])(
  "keeps the profile event stream open on every route (%s)",
  async (_name, isWeb, admitted, calls) => {
    mocks.isWeb = isWeb;
    mocks.admitted.mockReturnValue(admitted);
    mocks.command.mockResolvedValue(unlocked);
    mocks.listen.mockClear();
    mount();
    await waitFor(() => expect(profileStateReads()).toBeGreaterThanOrEqual(1));
    await act(async () => {});
    expect(mocks.listen).toHaveBeenCalledTimes(calls);
    if (calls) expect(mocks.listen).toHaveBeenCalledWith(expect.any(Function));
    mocks.admitted.mockReturnValue(true);
  },
);

it("closes locally without locking the server when another tab already closed the session", async () => {
  mount();
  await screen.findByText("Private portfolio");
  mocks.command.mockClear();
  mocks.command.mockResolvedValue({ ...unlocked, session: null });
  await act(async () => {
    profileChangesChannel?.dispatchEvent(new MessageEvent("message", { data: "changed" }));
  });
  expect(screen.queryByText("Private portfolio")).not.toBeInTheDocument();
  expect(screen.getByRole("heading", { name: "Who's using Wealthfolio?" })).toBeInTheDocument();
  expect(mocks.command).not.toHaveBeenCalledWith("lock_profile", expect.anything());
});

it("keeps another tab's unlock queued behind a read that observed its lock", async () => {
  mount();
  await screen.findByText("Private portfolio");
  const closed = deferred<Omit<typeof unlocked, "session"> & { session: null }>();
  mocks.command.mockClear();
  mocks.command.mockReturnValueOnce(closed.promise).mockResolvedValue(unlocked);
  // The other tab's lock and unlock both arrive while the first read is in flight.
  await act(async () => {
    profileChangesChannel?.dispatchEvent(new MessageEvent("message", { data: "changed" }));
    profileChangesChannel?.dispatchEvent(new MessageEvent("message", { data: "changed" }));
  });
  await act(async () => closed.resolve({ ...unlocked, session: null }));
  await waitFor(() => expect(profileStateReads()).toBeGreaterThanOrEqual(2));
  expect(mocks.command).not.toHaveBeenCalledWith("lock_profile", expect.anything());
  expect(await screen.findByText("Private portfolio")).toBeInTheDocument();
});

it("follows another tab's unlock from the lock screen and unsubscribes on unmount", async () => {
  mocks.command.mockResolvedValue({ ...unlocked, session: null });
  const view = mount();
  await act(async () => {});
  expect(screen.queryByText("Private portfolio")).not.toBeInTheDocument();
  mocks.command.mockResolvedValue(unlocked);
  await act(async () => {
    profileChangesChannel?.dispatchEvent(new MessageEvent("message", { data: "changed" }));
  });
  expect(profileStateReads()).toBe(2);
  expect(screen.getByText("Private portfolio")).toBeInTheDocument();
  view.unmount();
  profileChangesChannel?.dispatchEvent(new MessageEvent("message", { data: "changed" }));
  expect(profileStateReads()).toBe(2);
});

it("re-reads a cross-tab unlock received during an in-flight locked-state read", async () => {
  const pending = deferred<Omit<typeof unlocked, "session"> & { session: null }>();
  mocks.command.mockReturnValueOnce(pending.promise);
  mount();
  await act(async () => {
    profileChangesChannel?.dispatchEvent(new MessageEvent("message", { data: "changed" }));
    profileChangesChannel?.dispatchEvent(new MessageEvent("message", { data: "changed" }));
  });
  expect(profileStateReads()).toBe(1);
  await act(async () => pending.resolve({ ...unlocked, session: null }));
  expect(profileStateReads()).toBe(2);
  expect(screen.getByText("Private portfolio")).toBeInTheDocument();
});

it.each(["online", "wealthfolio:event-stream-error"])(
  "re-reads web profile state on %s",
  async (event) => {
    vi.useFakeTimers();
    mount();
    await act(async () => {});
    expect(profileStateReads()).toBe(1);
    await act(async () => {
      window.dispatchEvent(new Event(event));
    });
    expect(profileStateReads()).toBe(2);
  },
);

it.each([true, false])(
  "keeps an open web session visible through an outage without locking (protected: %s)",
  async (lockEnabled) => {
    const active = { ...unlocked, profiles: [{ ...profile, lockEnabled }] };
    mocks.command.mockResolvedValue(active);
    mount();
    await screen.findByText("Private portfolio");
    mocks.command.mockRejectedValue(new TypeError("Failed to fetch"));
    await act(async () => window.dispatchEvent(new Event("wealthfolio:event-stream-error")));
    expect(screen.getByText("Private portfolio")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Retry" })).not.toBeInTheDocument();
    expect(mocks.command).not.toHaveBeenCalledWith("lock_profile", expect.anything());
    mocks.command.mockResolvedValue(active);
    await act(async () => window.dispatchEvent(new Event("online")));
    expect(await screen.findByText("Private portfolio")).toBeInTheDocument();
    expect(mocks.admitted).toHaveBeenLastCalledWith(active.session, undefined);
    expect(mocks.reload).not.toHaveBeenCalled();
  },
);

it("keeps an expired profile closed after reconnect without issuing another lock", async () => {
  const protectedState = { ...unlocked, profiles: [{ ...profile, lockEnabled: true }] };
  mocks.command.mockResolvedValue(protectedState);
  mount();
  await screen.findByText("Private portfolio");
  mocks.command.mockRejectedValue(new TypeError("Failed to fetch"));
  await act(async () => window.dispatchEvent(new Event("wealthfolio:event-stream-error")));
  mocks.command.mockResolvedValue({ ...protectedState, session: null });
  await act(async () => window.dispatchEvent(new Event("online")));
  expect(screen.queryByText("Private portfolio")).not.toBeInTheDocument();
  expect(
    await screen.findByRole("heading", { name: "Who's using Wealthfolio?" }),
  ).toBeInTheDocument();
  expect(mocks.command).not.toHaveBeenCalledWith("lock_profile", expect.anything());
});

it("offers sign-in recovery when an external authentication proxy interrupts profile verification", async () => {
  mocks.command.mockRejectedValue(new Error("PROFILE_AUTH_REQUIRED"));
  mount();
  const signIn = await screen.findByRole("button", { name: "Sign in again" });
  expect(screen.queryByText("Private portfolio")).not.toBeInTheDocument();
  fireEvent.click(signIn);
  expect(mocks.reload).toHaveBeenCalledOnce();
  expect(mocks.command).not.toHaveBeenCalledWith("lock_profile", expect.anything());
});

it("shows cooldown feedback below the unlock button and keeps the password form available", async () => {
  const locked = { ...unlocked, profiles: [{ ...profile, lockEnabled: true }], session: null };
  mocks.command.mockImplementation((command) =>
    command === "unlock_profile"
      ? Promise.reject(new Error('"PROFILE_COOLDOWN: Try again in 30 seconds."'))
      : Promise.resolve(locked),
  );
  mount();
  fireEvent.click(await screen.findByRole("button", { name: "Personal" }));
  const input = screen.getByLabelText("Password");
  fireEvent.change(input, { target: { value: "wrong password" } });
  const button = screen.getByRole("button", { name: "Unlock" });
  fireEvent.click(button);
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent("Too many attempts. Try again in 30 seconds.");
  expect(alert.closest("form")).toBe(input.closest("form"));
  expect(button.compareDocumentPosition(alert) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(input).toHaveAccessibleDescription("Too many attempts. Try again in 30 seconds.");
  expect(screen.queryByText(/PROFILE_COOLDOWN/)).not.toBeInTheDocument();
  fireEvent.change(input, { target: { value: "another password" } });
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
});

it("uses safe form feedback when creating a profile fails unexpectedly", async () => {
  mocks.command.mockImplementation((command) =>
    command === "create_profile"
      ? Promise.reject(new Error("database /private/internal/profile.db unavailable"))
      : Promise.resolve({ ...unlocked, profiles: [], session: null }),
  );
  mount();
  fireEvent.click(await screen.findByRole("button", { name: "Create profile" }));
  fireEvent.change(screen.getByLabelText("Name"), { target: { value: "Test" } });
  fireEvent.click(screen.getByRole("button", { name: "Save" }));
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent("Something went wrong. Please try again.");
  expect(alert.closest("form")).not.toBeNull();
  expect(screen.queryByText(/private\/internal/)).not.toBeInTheDocument();
});

it("rereads native startup when readiness arrives during the initial request", async () => {
  mocks.isWeb = false;
  const initial = deferred<unknown>();
  mocks.command.mockReturnValueOnce(initial.promise);
  mount();
  await waitFor(() => expect(mocks.command).toHaveBeenCalledOnce());
  await act(async () => {
    mocks.ready();
    initial.resolve({ profiles: [profile], session: null, starting: true });
  });
  expect(await screen.findByText("Private portfolio")).toBeInTheDocument();
  expect(mocks.command).toHaveBeenCalledTimes(2);
});

it("refreshes native admission after database maintenance while content is covered", async () => {
  mocks.isWeb = false;
  mount();
  await screen.findByText("Private portfolio");
  // A scoped read was rejected during teardown. Backend still holds the old
  // session until maintenance completes and it can issue its replacement.
  mocks.admitted.mockReturnValueOnce(false);
  await act(async () => mocks.changed());
  expect(screen.queryByText("Private portfolio")).not.toBeInTheDocument();
  const replacement = { profileId: "a", scopeId: "rebuilt" };
  mocks.command.mockResolvedValue({ ...unlocked, session: replacement });
  await act(async () => mocks.databaseChanged());
  expect(mocks.admitted).toHaveBeenLastCalledWith(replacement, undefined);
  expect(screen.getByText("Private portfolio")).toBeInTheDocument();
});

it.each([true, false])("adds a second profile directly from the menu (web: %s)", async (isWeb) => {
  mocks.isWeb = isWeb;
  mount();
  await screen.findByText("Private portfolio");
  fireEvent.click(screen.getByRole("button", { name: "Profile menu for Personal" }));
  fireEvent.click(await screen.findByRole("menuitem", { name: "Add profile" }));
  expect(screen.queryByText("Private portfolio")).not.toBeInTheDocument();
  expect(mocks.command).toHaveBeenCalledWith("lock_profile", { preserveAuth: false });
  expect(await screen.findByRole("heading", { name: "Create a profile" })).toBeInTheDocument();
  expect(
    screen.queryByRole("heading", { name: "Who's using Wealthfolio?" }),
  ).not.toBeInTheDocument();
});
it("does not open profile creation when closing the current profile fails", async () => {
  mount();
  await screen.findByText("Private portfolio");
  fireEvent.click(screen.getByRole("button", { name: "Profile menu for Personal" }));
  const add = await screen.findByRole("menuitem", { name: "Add profile" });
  mocks.command.mockRejectedValue(new Error("Unable to close profile"));
  fireEvent.click(add);
  expect(await screen.findByText("Couldn’t finish locking")).toBeInTheDocument();
  expect(screen.queryByRole("heading", { name: "Create a profile" })).not.toBeInTheDocument();
});

it.each([true, false])(
  "mobile profile selection waits for closing (success: %s)",
  async (closeSucceeds) => {
    const family = { ...profile, id: "b", name: "Family" };
    let finishClose!: () => void;
    const closing = new Promise<void>((resolve, reject) => {
      finishClose = () => (closeSucceeds ? resolve() : reject(new Error("Close failed")));
    });
    mocks.command.mockImplementation(async (command: string) => {
      if (command === "lock_profile") return closing;
      return { ...unlocked, profiles: [profile, family] };
    });
    render(
      <QueryClientProvider client={new QueryClient()}>
        <ProfileShell>
          <MobileProfileMenu onAction={() => {}} />
          <div>Private portfolio</div>
        </ProfileShell>
      </QueryClientProvider>,
    );
    fireEvent.click(await screen.findByRole("button", { name: "Family" }));
    expect(screen.queryByText("Private portfolio")).not.toBeInTheDocument();
    expect(mocks.command.mock.calls.some(([name]) => name === "unlock_profile")).toBe(false);
    await act(async () => finishClose());
    if (closeSucceeds) {
      await waitFor(() =>
        expect(mocks.command).toHaveBeenCalledWith("unlock_profile", {
          profileId: "b",
          proof: null,
        }),
      );
      await waitFor(() => expect(mocks.reload).toHaveBeenCalledWith({ dashboard: true }));
    } else {
      expect(mocks.command.mock.calls.some(([name]) => name === "unlock_profile")).toBe(false);
      expect(mocks.reload).not.toHaveBeenCalled();
    }
  },
);

it("shows a retryable web runtime failure without mounting financial content", async () => {
  mocks.command.mockRejectedValue(new Error("PROFILE_STARTUP_FAILED: private database detail"));
  mount();
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "The server couldn’t open this profile. Retry, or ask the server administrator to check the startup error.",
  );
  expect(screen.queryByText("Private portfolio")).not.toBeInTheDocument();
  expect(screen.queryByText(/private database detail/)).not.toBeInTheDocument();
  mocks.command.mockResolvedValue(unlocked);
  fireEvent.click(screen.getByRole("button", { name: /^Retry$/ }));
  expect(await screen.findByText("Private portfolio")).toBeInTheDocument();
  expect(mocks.command).not.toHaveBeenCalledWith("lock_profile", expect.anything());
});

it("offers a fresh-page retry when a revoked web session is still returned by the server", async () => {
  mount();
  await screen.findByText("Private portfolio");
  mocks.admitted.mockReturnValue(false);
  try {
    await act(async () => window.dispatchEvent(new Event("wealthfolio:profile-locked")));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Your profile session was interrupted. Retry to reopen it.",
    );
    expect(screen.queryByText("Private portfolio")).not.toBeInTheDocument();
    expect(mocks.reload).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: /^Retry$/ }));
    expect(mocks.reload).toHaveBeenCalledOnce();
    expect(screen.queryByText("Private portfolio")).not.toBeInTheDocument();
    expect(mocks.command).not.toHaveBeenCalledWith("unlock_profile", expect.anything());
  } finally {
    mocks.admitted.mockReturnValue(true);
  }
});

// Invoke the registered DOM listener with trusted activity; synthetic DOM dispatches
// intentionally cannot extend a real profile's idle deadline.
async function activityListener(lockEnabled: boolean) {
  const registered = vi.spyOn(window, "addEventListener");
  mocks.command.mockResolvedValue({ ...unlocked, profiles: [{ ...profile, lockEnabled }] });
  mount();
  await act(async () => {});
  const listener = registered.mock.calls.find(([event]) => event === "pointerdown")?.[1];
  registered.mockRestore();
  return listener as ((event: Event) => void) | undefined;
}

it.each([true, false])(
  "does not register activity updates for an unprotected profile (web: %s)",
  async (isWeb) => {
    mocks.isWeb = isWeb;
    expect(await activityListener(false)).toBeUndefined();
    expect(mocks.command.mock.calls.some(([command]) => command === "profile_activity")).toBe(
      false,
    );
  },
);

it.each([true, false])(
  "throttles protected-profile activity to thirty seconds (web: %s)",
  async (isWeb) => {
    vi.useFakeTimers();
    mocks.isWeb = isWeb;
    const activity = (await activityListener(true))!;
    const trusted = { isTrusted: true } as Event;
    await act(async () => activity(trusted));
    await act(async () => activity(trusted));
    const updates = () =>
      mocks.command.mock.calls.filter(([command]) => command === "profile_activity");
    expect(updates()).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(29_999);
    await act(async () => activity(trusted));
    expect(updates()).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(1);
    await act(async () => activity(trusted));
    expect(updates()).toHaveLength(2);
  },
);

it("counts taps in the iOS app's native views as activity, but no event made in the page", async () => {
  await activityListener(true);
  const updates = () =>
    mocks.command.mock.calls.filter(([command]) => command === "profile_activity");
  await act(async () => window.dispatchEvent(new Event("touchstart")));
  expect(updates()).toHaveLength(0);
  await act(async () => nativeTouches.dispatchEvent(new Event("touch")));
  expect(updates()).toHaveLength(1);
});

it("leaves failed activity updates alone without another state request or revoking a grant", async () => {
  const activity = (await activityListener(true))!;
  mocks.command.mockImplementation((command) =>
    command === "profile_activity"
      ? Promise.reject(new TypeError("Failed to fetch"))
      : Promise.resolve({ ...unlocked, profiles: [{ ...profile, lockEnabled: true }] }),
  );
  await act(async () => activity({ isTrusted: true } as Event));
  expect(screen.getByText("Private portfolio")).toBeInTheDocument();
  expect(
    mocks.command.mock.calls.filter(([command]) => command === "get_profile_state"),
  ).toHaveLength(1);
  expect(mocks.command).not.toHaveBeenCalledWith("lock_profile", expect.anything());
  expect(mocks.reload).not.toHaveBeenCalled();
});

it("does not accept a late activity rejection after a lock has begun", async () => {
  const activity = (await activityListener(true))!;
  const pending = deferred<unknown>();
  mocks.command.mockImplementation((command) =>
    command === "profile_activity" ? pending.promise : Promise.resolve(unlocked),
  );
  await act(async () => activity({ isTrusted: true } as Event));
  await act(async () => window.dispatchEvent(new Event("wealthfolio:profile-locked")));
  const count = mocks.command.mock.calls.length;
  await act(async () => pending.reject(new Error("PROFILE_LOCKED")));
  expect(mocks.command.mock.calls).toHaveLength(count);
});

it("preserves a never-admitted unlock form when visibility refresh confirms no session", async () => {
  mocks.command.mockResolvedValue({
    ...unlocked,
    profiles: [{ ...profile, lockEnabled: true }],
    session: null,
  });
  mount();
  fireEvent.click(await screen.findByRole("button", { name: "Personal" }));
  fireEvent.change(screen.getByLabelText("Password"), { target: { value: "unfinished password" } });
  await act(async () => document.dispatchEvent(new Event("visibilitychange")));
  expect(screen.getByLabelText("Password")).toHaveValue("unfinished password");
  expect(mocks.command).not.toHaveBeenCalledWith("lock_profile", expect.anything());
});

it("resumes after an SSE reconnect without relying on a browser online event", async () => {
  mount();
  await screen.findByText("Private portfolio");
  mocks.command.mockRejectedValue(new Error("upstream unavailable"));
  await act(async () => window.dispatchEvent(new Event("wealthfolio:event-stream-error")));
  expect(screen.getByText("Private portfolio")).toBeInTheDocument();
  mocks.command.mockResolvedValue(unlocked);
  await act(async () => window.dispatchEvent(new Event("wealthfolio:event-stream-reconnected")));
  expect(screen.getByText("Private portfolio")).toBeInTheDocument();
  expect(mocks.reload).not.toHaveBeenCalled();
  expect(mocks.command).not.toHaveBeenCalledWith("lock_profile", expect.anything());
});

it.each(["Lock Wealthfolio", "Switch profile"])(
  "keeps content hidden when %s fails offline",
  async (action) => {
    mocks.command.mockResolvedValue({
      ...unlocked,
      profiles: [
        { ...profile, lockEnabled: true },
        { ...profile, id: "b", name: "Family" },
      ],
    });
    mount();
    await screen.findByText("Private portfolio");
    fireEvent.click(screen.getByRole("button", { name: "Profile menu for Personal" }));
    const item = await screen.findByRole("menuitem", { name: action });
    mocks.command.mockRejectedValue(new TypeError("Failed to fetch"));
    fireEvent.click(item);
    expect(screen.queryByText("Private portfolio")).not.toBeInTheDocument();
    await screen.findByRole("button", { name: "Retry" });
    await act(async () => window.dispatchEvent(new Event("online")));
    expect(screen.queryByText("Private portfolio")).not.toBeInTheDocument();
  },
);

it("keeps startup closed when the initial profile check fails", async () => {
  mocks.command.mockRejectedValue(new TypeError("Failed to fetch"));
  mount();
  await screen.findByRole("button", { name: "Retry" });
  expect(screen.queryByText("Private portfolio")).not.toBeInTheDocument();
});

it.each([false, true])(
  "preserves the selected profile and unlock input through a connection failure (switching: %s)",
  async (switching) => {
    const profiles = [
      { ...profile, lockEnabled: true },
      { ...profile, id: "b", name: "Family", lockEnabled: true },
    ];
    const locked = { ...unlocked, profiles, session: null };
    mocks.command.mockResolvedValue(switching ? { ...unlocked, profiles } : locked);
    mount();
    if (switching) {
      await screen.findByText("Private portfolio");
      fireEvent.click(screen.getByRole("button", { name: "Profile menu for Personal" }));
      mocks.command.mockResolvedValue(locked);
      fireEvent.click(await screen.findByRole("menuitem", { name: "Switch profile" }));
    }
    fireEvent.click(await screen.findByRole("button", { name: "Family" }));
    const input = screen.getByLabelText("Password");
    fireEvent.change(input, { target: { value: "unfinished password" } });
    const callsBeforeOutage = mocks.command.mock.calls.length;
    mocks.command.mockRejectedValue(new TypeError("Failed to fetch"));
    await act(async () => window.dispatchEvent(new Event("wealthfolio:event-stream-error")));
    expect(screen.getByLabelText("Password")).toBe(input);
    expect(input).toHaveValue("unfinished password");
    expect(screen.queryByText("Private portfolio")).not.toBeInTheDocument();
    expect(
      mocks.command.mock.calls
        .slice(callsBeforeOutage)
        .every(([name]) => name === "get_profile_state"),
    ).toBe(true);
    mocks.command.mockResolvedValue(locked);
    await act(async () => window.dispatchEvent(new Event("online")));
    expect(screen.getByLabelText("Password")).toBe(input);
    expect(input).toHaveValue("unfinished password");
    fireEvent.submit(input.closest("form")!);
    await waitFor(() =>
      expect(mocks.command).toHaveBeenCalledWith("unlock_profile", {
        profileId: "b",
        proof: "unfinished password",
      }),
    );
  },
);

it("does not send state requests when going offline or receiving an offline stream error", async () => {
  mount();
  await screen.findByText("Private portfolio");
  const before = profileStateReads();
  vi.spyOn(navigator, "onLine", "get").mockReturnValue(false);
  try {
    await act(async () => {
      window.dispatchEvent(new Event("offline"));
      window.dispatchEvent(new Event("wealthfolio:event-stream-error"));
    });
    expect(profileStateReads()).toBe(before);
    expect(screen.getByText("Private portfolio")).toBeInTheDocument();
  } finally {
    vi.restoreAllMocks();
  }
});

const lockedProfile = { ...profile, lockEnabled: true };
const lockedState = { ...unlocked, profiles: [lockedProfile], session: null };
const twoLockedProfiles = {
  ...lockedState,
  profiles: [lockedProfile, { ...lockedProfile, id: "b", name: "Work" }],
};
let inFront: MockInstance<() => boolean> | undefined;
afterEach(() => {
  inFront?.mockRestore();
  mocks.isMobile = false;
});
/**
 * The native app's answers, with the app in front. `biometricUnlock` fails as
 * a cancelled check does.
 */
function nativeBiometrics(
  offer: unknown,
  biometricUnlock?: () => Promise<unknown>,
  state: unknown = lockedState,
) {
  mocks.isWeb = false;
  inFront = vi.spyOn(document, "hasFocus").mockReturnValue(true);
  mocks.command.mockImplementation((command) => {
    if (command === "get_biometric_unlock") return Promise.resolve(offer);
    if (command === "unlock_profile_with_biometrics")
      return (
        biometricUnlock?.() ??
        Promise.reject(new Error("PROFILE_LOCKED: Unlock this profile to continue."))
      );
    if (command === "unlock_profile") return Promise.resolve(unlocked.session);
    return Promise.resolve(state);
  });
}
const biometricPrompts = () =>
  mocks.command.mock.calls.filter(([command]) => command === "unlock_profile_with_biometrics")
    .length;
/** A system prompt that nobody answers. */
const promptLeftOpen = () => new Promise<unknown>(() => undefined);

it.each([
  // A Mac's prompt finishes its own sentence with the reason.
  ["a desktop window in use", false, true, "unlock your profile"],
  // A phone's web view reports no focus until it is touched, and its prompt
  // shows the reason alone, as a title.
  ["a phone that was just opened", true, false, "Unlock Personal"],
])(
  "asks the only profile for Face ID as its chooser appears on %s, and opens it on a pass",
  async (_name, isMobile, focused, reason) => {
    nativeBiometrics({ kind: "faceId", enabled: true }, () => Promise.resolve(unlocked.session));
    mocks.isMobile = isMobile;
    inFront?.mockReturnValue(focused);
    mount();
    await waitFor(() => expect(mocks.reload).toHaveBeenCalledWith({ dashboard: false }));
    expect(mocks.command).toHaveBeenCalledWith("get_biometric_unlock", { profileId: "a" });
    expect(mocks.command).toHaveBeenCalledWith("unlock_profile_with_biometrics", {
      profileId: "a",
      reason,
    });
    expect(biometricPrompts()).toBe(1);
    expect(mocks.command).not.toHaveBeenCalledWith("unlock_profile", expect.anything());
    expect(screen.getByRole("status")).toHaveTextContent("Opening Personal");
  },
);

it("keeps the password form after a cancelled Touch ID check and asks again only when told to", async () => {
  nativeBiometrics({ kind: "touchId", enabled: true });
  mount();
  const again = await screen.findByRole("button", { name: "Unlock with Touch ID" });
  await waitFor(() => expect(again).toBeEnabled());
  expect(biometricPrompts()).toBe(1);
  const input = screen.getByLabelText("Password");
  expect(input).toBeEnabled();
  expect(input).toHaveFocus();
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  expect(mocks.reload).not.toHaveBeenCalled();

  // Back at the chooser it does not ask by itself a second time.
  fireEvent.click(screen.getByRole("button", { name: "Back" }));
  await act(async () => {});
  expect(screen.queryByLabelText("Password")).not.toBeInTheDocument();
  expect(biometricPrompts()).toBe(1);

  // Picking the profile asks, and so does the button.
  fireEvent.click(screen.getByRole("button", { name: "Personal" }));
  await waitFor(() => expect(biometricPrompts()).toBe(2));
  const button = await screen.findByRole("button", { name: "Unlock with Touch ID" });
  await waitFor(() => expect(button).toBeEnabled());
  fireEvent.click(button);
  await waitFor(() => expect(biometricPrompts()).toBe(3));
  await waitFor(() => expect(button).toBeEnabled());

  // The password still opens the profile.
  const password = screen.getByLabelText("Password");
  fireEvent.change(password, { target: { value: "123456" } });
  fireEvent.click(screen.getByRole("button", { name: "Unlock" }));
  await waitFor(() =>
    expect(mocks.command).toHaveBeenCalledWith("unlock_profile", {
      profileId: "a",
      proof: "123456",
    }),
  );
  await waitFor(() => expect(mocks.reload).toHaveBeenCalled());
  expect(biometricPrompts()).toBe(3);
});

it.each([
  ["a desktop window is not the one in use", lockedState, false],
  ["there are several profiles", twoLockedProfiles, true],
])(
  "waits for a tap when %s, then asks without showing the password form",
  async (_name, state, front) => {
    nativeBiometrics({ kind: "faceId", enabled: true }, promptLeftOpen, state);
    inFront?.mockReturnValue(front);
    mount();
    const option = await screen.findByRole("button", { name: "Personal" });
    await waitFor(() =>
      expect(mocks.command).toHaveBeenCalledWith("get_biometric_unlock", { profileId: "a" }),
    );
    await act(async () => {});
    expect(biometricPrompts()).toBe(0);
    expect(screen.queryByLabelText("Password")).not.toBeInTheDocument();

    fireEvent.click(option);
    expect(biometricPrompts()).toBe(1);
    // The field is never usable before the prompt, so it takes no focus and
    // brings up no keyboard.
    const input = screen.getByLabelText("Password");
    expect(input).toBeDisabled();
    expect(input).not.toHaveFocus();
  },
);

it("does not ask by itself after the user locks the app", async () => {
  nativeBiometrics({ kind: "faceId", enabled: true }, promptLeftOpen, {
    ...unlocked,
    profiles: [lockedProfile],
  });
  mount();
  await menuAction("Lock Wealthfolio");
  const option = await screen.findByRole("button", { name: "Personal" });
  await act(async () => {});
  expect(mocks.command).toHaveBeenCalledWith("get_biometric_unlock", { profileId: "a" });
  expect(biometricPrompts()).toBe(0);

  fireEvent.click(option);
  expect(biometricPrompts()).toBe(1);
});

it("does not ask by itself later when its chooser appeared behind another window", async () => {
  nativeBiometrics({ kind: "touchId", enabled: true });
  inFront?.mockReturnValue(false);
  mount();
  const option = await screen.findByRole("button", { name: "Personal" });
  await waitFor(() =>
    expect(mocks.command).toHaveBeenCalledWith("get_biometric_unlock", { profileId: "a" }),
  );
  await act(async () => {});
  expect(biometricPrompts()).toBe(0);

  // The user comes back, picks the profile, cancels the prompt and goes Back.
  inFront?.mockReturnValue(true);
  fireEvent.click(option);
  const again = await screen.findByRole("button", { name: "Unlock with Touch ID" });
  await waitFor(() => expect(again).toBeEnabled());
  expect(biometricPrompts()).toBe(1);
  fireEvent.click(screen.getByRole("button", { name: "Back" }));
  await act(async () => {});
  expect(biometricPrompts()).toBe(1);
});

it("does not ask by itself when the setting arrives after the user picked and went Back", async () => {
  const offer = deferred<unknown>();
  nativeBiometrics(offer.promise, promptLeftOpen);
  mount();
  fireEvent.click(await screen.findByRole("button", { name: "Personal" }));
  expect(screen.getByLabelText("Password")).toBeEnabled();
  fireEvent.click(screen.getByRole("button", { name: "Back" }));
  await act(async () => offer.resolve({ kind: "faceId", enabled: true }));
  expect(biometricPrompts()).toBe(0);
  expect(screen.queryByLabelText("Password")).not.toBeInTheDocument();

  // Picking the profile again asks, as any tap does.
  fireEvent.click(screen.getByRole("button", { name: "Personal" }));
  expect(biometricPrompts()).toBe(1);
});

it("does not ask on a phone whose page is hidden", async () => {
  nativeBiometrics({ kind: "faceId", enabled: true }, promptLeftOpen);
  mocks.isMobile = true;
  const visibility = vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
  try {
    mount();
    await screen.findByRole("button", { name: "Personal" });
    await waitFor(() =>
      expect(mocks.command).toHaveBeenCalledWith("get_biometric_unlock", { profileId: "a" }),
    );
    await act(async () => {});
    expect(biometricPrompts()).toBe(0);
  } finally {
    visibility.mockRestore();
  }
});

it("does not ask over an open profile when a failed save is cancelled", async () => {
  nativeBiometrics({ kind: "touchId", enabled: true }, promptLeftOpen, {
    ...unlocked,
    profiles: [lockedProfile],
  });
  const native = mocks.command.getMockImplementation();
  mocks.command.mockImplementation((command, ...rest) =>
    command === "update_profile"
      ? Promise.reject(new Error("The profile could not be saved."))
      : native?.(command, ...rest),
  );
  mount();
  await menuAction("Profile settings");
  await screen.findByRole("switch", { name: "Unlock with Touch ID" });
  fireEvent.click(screen.getByRole("button", { name: /^Save(?: changes)?$/ }));
  await screen.findByRole("alert");
  fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
  await act(async () => {});
  expect(biometricPrompts()).toBe(0);
  expect(screen.getByText("Private portfolio")).toBeInTheDocument();
});

it("shows a Touch ID setting that arrives late and leaves it alone on save", async () => {
  const offer = deferred<unknown>();
  mocks.isWeb = false;
  mocks.command.mockImplementation((command) =>
    command === "get_biometric_unlock"
      ? offer.promise
      : Promise.resolve(
          command === "get_profile_state" ? { ...unlocked, profiles: [lockedProfile] } : null,
        ),
  );
  mount();
  await menuAction("Profile settings");
  expect(screen.queryByRole("switch")).not.toBeInTheDocument();
  await act(async () => offer.resolve({ kind: "touchId", enabled: true }));
  expect(screen.getByRole("switch", { name: "Unlock with Touch ID" })).toHaveAttribute(
    "aria-checked",
    "true",
  );
  fireEvent.click(screen.getByRole("button", { name: /^Save(?: changes)?$/ }));
  await waitFor(() => expect(mocks.reload).toHaveBeenCalled());
  expect(mocks.command).not.toHaveBeenCalledWith("set_biometric_unlock", expect.anything(), true);
});

it("leaves the recovery form alone after a cancelled Touch ID check", async () => {
  nativeBiometrics({ kind: "touchId", enabled: true });
  const native = mocks.command.getMockImplementation();
  mocks.command.mockImplementation((command, ...rest) =>
    command === "recover_profile_password"
      ? Promise.reject(new Error("PROFILE_PASSWORD_INVALID: invalid recovery"))
      : native?.(command, ...rest),
  );
  mount();
  const again = await screen.findByRole("button", { name: "Unlock with Touch ID" });
  await waitFor(() => expect(again).toBeEnabled());
  fireEvent.click(screen.getByRole("button", { name: "Forgot password?" }));
  fireEvent.change(screen.getByLabelText("Recovery code"), { target: { value: "incorrect" } });
  const password = screen.getByLabelText("New password");
  fireEvent.change(password, { target: { value: "1234" } });
  fireEvent.change(screen.getByLabelText("Re-enter password"), { target: { value: "1234" } });
  fireEvent.click(screen.getByRole("button", { name: "Reset password" }));
  await screen.findByText("This recovery code is incorrect. Check it and try again.");
  await waitFor(() => expect(screen.getByRole("button", { name: "Reset password" })).toBeEnabled());
  expect(password).not.toHaveFocus();
});

it.each([
  ["it is turned off", { kind: "touchId", enabled: false }, false],
  ["the device has none", { kind: null, enabled: false }, false],
  ["the app runs in a browser", { kind: "faceId", enabled: true }, true],
])("offers only the password when %s", async (_name, offer, isWeb) => {
  nativeBiometrics(offer);
  mocks.isWeb = isWeb;
  mount();
  fireEvent.click(await screen.findByRole("button", { name: "Personal" }));
  expect(screen.getByLabelText("Password")).toBeEnabled();
  expect(screen.getByLabelText("Password")).toHaveFocus();
  if (!isWeb)
    await waitFor(() =>
      expect(mocks.command).toHaveBeenCalledWith("get_biometric_unlock", { profileId: "a" }),
    );
  await act(async () => {});
  expect(screen.queryByRole("button", { name: /Unlock with/ })).not.toBeInTheDocument();
  expect(biometricPrompts()).toBe(0);
  if (isWeb)
    expect(mocks.command).not.toHaveBeenCalledWith("get_biometric_unlock", expect.anything());
});

it.each([
  [false, { enabled: true, proof: "123456" }],
  [true, { enabled: false, proof: null }],
])(
  "saves the Touch ID switch from profile settings (already on: %s)",
  async (enabled, expected) => {
    const protectedState = { ...unlocked, profiles: [lockedProfile] };
    mocks.isWeb = false;
    mocks.command.mockImplementation((command) =>
      Promise.resolve(
        command === "get_biometric_unlock"
          ? { kind: "touchId", enabled }
          : command === "get_profile_state"
            ? protectedState
            : null,
      ),
    );
    mount();
    await menuAction("Profile settings");
    const toggle = await screen.findByRole("switch", { name: "Unlock with Touch ID" });
    expect(toggle).toHaveAccessibleDescription(
      "Your password still works. Changing or removing it turns this off.",
    );
    expect(toggle).toHaveAttribute("aria-checked", String(enabled));
    const current = screen.getByLabelText("Current password or recovery code");
    expect(current).not.toBeRequired();
    fireEvent.click(toggle);
    // Turning it on takes the current password; turning it off does not.
    if (enabled) expect(current).not.toBeRequired();
    else {
      expect(current).toBeRequired();
      fireEvent.change(current, { target: { value: "123456" } });
    }
    fireEvent.click(screen.getByRole("button", { name: /^Save(?: changes)?$/ }));
    await waitFor(() =>
      expect(mocks.command).toHaveBeenCalledWith("set_biometric_unlock", expected, true),
    );
    await waitFor(() => expect(mocks.reload).toHaveBeenCalled());
    expect(mocks.command).not.toHaveBeenCalledWith("set_profile_password", expect.anything(), true);
  },
);

it("shows a wrong current password under its field when turning Touch ID on", async () => {
  const protectedState = { ...unlocked, profiles: [lockedProfile] };
  mocks.isWeb = false;
  mocks.command.mockImplementation((command) => {
    if (command === "set_biometric_unlock")
      return Promise.reject(new Error("PROFILE_PASSWORD_INVALID: Incorrect password."));
    return Promise.resolve(
      command === "get_biometric_unlock"
        ? { kind: "touchId", enabled: false }
        : command === "get_profile_state"
          ? protectedState
          : null,
    );
  });
  mount();
  await menuAction("Profile settings");
  fireEvent.click(await screen.findByRole("switch", { name: "Unlock with Touch ID" }));
  const current = screen.getByLabelText("Current password or recovery code");
  fireEvent.change(current, { target: { value: "wrong" } });
  const save = screen.getByRole("button", { name: /^Save(?: changes)?$/ });
  fireEvent.click(save);
  const error = await screen.findByRole("alert");
  expect(error).toHaveTextContent("The password or recovery code is incorrect. Please try again.");
  // Next to the field, which a phone keeps above its keyboard; the Save bar
  // is behind the keyboard while it is up.
  expect(current).toHaveAttribute("aria-invalid", "true");
  expect(current).toHaveAccessibleDescription(error.textContent ?? "");
  expect(save.parentElement?.parentElement).not.toContainElement(error);
  expect(mocks.reload).not.toHaveBeenCalled();
  expect(screen.getByRole("switch", { name: "Unlock with Touch ID" })).toBeInTheDocument();

  fireEvent.change(current, { target: { value: "123456" } });
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  expect(current).toHaveAttribute("aria-invalid", "false");
});

it("keeps a wrong password in the delete dialog off the settings form behind it", async () => {
  mocks.command.mockImplementation((command) =>
    command === "delete_profile"
      ? Promise.reject(new Error("PROFILE_PASSWORD_INVALID: Incorrect password."))
      : Promise.resolve({ ...unlocked, profiles: [lockedProfile] }),
  );
  mount();
  await menuAction("Profile settings");
  fireEvent.click(await screen.findByRole("button", { name: "Delete profile" }));
  fireEvent.change(screen.getByLabelText("Type Personal to confirm"), {
    target: { value: "Personal" },
  });
  const dialogProof = document.getElementById("delete-profile-proof");
  if (!dialogProof) throw new Error("the delete dialog asks for the password");
  fireEvent.change(dialogProof, { target: { value: "wrong" } });
  const buttons = screen.getAllByRole("button", { name: "Delete profile" });
  fireEvent.click(buttons[buttons.length - 1]);
  await waitFor(() =>
    expect(document.getElementById("delete-profile-proof-error")).toBeInTheDocument(),
  );
  expect(document.getElementById("profile-proof")).toHaveAttribute("aria-invalid", "false");
  expect(document.getElementById("profile-recovery-error")).not.toBeInTheDocument();

  // Closing the dialog takes its error with it.
  const cancels = screen.getAllByRole("button", { name: "Cancel" });
  fireEvent.click(cancels[cancels.length - 1]);
  expect(document.getElementById("delete-profile-proof")).not.toBeInTheDocument();
  expect(document.getElementById("profile-proof")).toHaveAttribute("aria-invalid", "false");
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
});

it("shows other save errors beside the Save button in profile settings", async () => {
  mocks.command.mockImplementation((command) =>
    command === "update_profile"
      ? Promise.reject(new Error("The profile could not be saved."))
      : Promise.resolve(unlocked),
  );
  mount();
  await menuAction("Profile settings");
  const save = await screen.findByRole("button", { name: /^Save(?: changes)?$/ });
  fireEvent.click(save);
  const error = await screen.findByRole("alert");
  expect(error).not.toBeEmptyDOMElement();
  // In the bar that holds Save, which a phone keeps on screen, not at the
  // end of the page under the avatars.
  expect(save.parentElement?.parentElement).toContainElement(error);
  expect(error.parentElement).toHaveClass("fixed");
});

it("shows the Touch ID switch off while a new password is typed", async () => {
  const protectedState = { ...unlocked, profiles: [lockedProfile] };
  mocks.isWeb = false;
  mocks.command.mockImplementation((command) =>
    Promise.resolve(
      command === "get_biometric_unlock"
        ? { kind: "touchId", enabled: false }
        : command === "get_profile_state"
          ? protectedState
          : null,
    ),
  );
  mount();
  await menuAction("Profile settings");
  const toggle = await screen.findByRole("switch", { name: "Unlock with Touch ID" });
  fireEvent.click(toggle);
  expect(toggle).toHaveAttribute("aria-checked", "true");
  // The new password's lock record starts with it off.
  fireEvent.change(screen.getByLabelText("New password"), { target: { value: "654321" } });
  expect(toggle).toHaveAttribute("aria-checked", "false");
  expect(toggle).toHaveAttribute("aria-disabled", "true");
});

it.each([
  ["the device has no Face ID or Touch ID", false, { kind: null, enabled: false }],
  ["the app runs in a browser", true, { kind: "touchId", enabled: false }],
])("shows no biometric switch in profile settings when %s", async (_name, isWeb, offer) => {
  const protectedState = { ...unlocked, profiles: [lockedProfile] };
  mocks.command.mockImplementation((command) =>
    Promise.resolve(
      command === "get_biometric_unlock"
        ? offer
        : command === "get_profile_state"
          ? protectedState
          : null,
    ),
  );
  mocks.isWeb = isWeb;
  mount();
  await menuAction("Profile settings");
  expect(screen.getByLabelText("Current password or recovery code")).toBeInTheDocument();
  await act(async () => {});
  expect(screen.queryByRole("switch")).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: /^Save(?: changes)?$/ }));
  await waitFor(() => expect(mocks.reload).toHaveBeenCalled());
  expect(mocks.command).not.toHaveBeenCalledWith("set_biometric_unlock", expect.anything(), true);
});
