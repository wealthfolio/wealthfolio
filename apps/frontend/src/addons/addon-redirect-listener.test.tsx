import { render } from "@/test/render";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  isTauri: true,
  isWeb: false,
  isDesktop: true,
  poll: vi.fn(),
  handler: undefined as ((event: { payload: unknown }) => void) | undefined,
  unlisten: vi.fn(),
  error: vi.fn(),
}));

vi.mock("@/adapters", () => ({
  get isTauri() {
    return mocks.isTauri;
  },
  get isWeb() {
    return mocks.isWeb;
  },
  registerAddonRedirectFlow: vi.fn(async () => "flow-1"),
  pollAddonRedirectFlow: mocks.poll,
  releaseAddonRedirectFlow: vi.fn(async () => undefined),
  getPlatform: vi.fn(async () => ({ is_desktop: mocks.isDesktop })),
  listenAddonRedirect: vi.fn(async (handler: (event: { payload: unknown }) => void) => {
    mocks.handler = handler;
    return mocks.unlisten;
  }),
  logger: { error: mocks.error },
}));

vi.mock("@/features/profiles/session", () => ({
  matchesProfileScope: (scopeId: string) => scopeId === "scope-1",
}));

import { listenAddonRedirect } from "@/adapters";
import {
  assertAddonRedirectFlowsAvailable,
  reserveAddonRedirectRelay,
  startAddonRedirectFlow,
} from "./addon-redirect-flow";
import { AddonRedirectListener } from "./addon-redirect-listener";

const STATE = "state-0123456789abcdef";
const CALLBACK = `wealthfolio://addon/bank-addon/callback?code=very-secret-code&state=${STATE}`;

describe("AddonRedirectListener", () => {
  beforeEach(() => {
    mocks.isTauri = true;
    mocks.isWeb = false;
    mocks.isDesktop = true;
    mocks.poll.mockResolvedValue({ status: "pending" });
    mocks.handler = undefined;
  });

  afterEach(() => {
    vi.clearAllMocks();
  });

  it("routes callbacks to the waiting flow once it listens", async () => {
    render(<AddonRedirectListener />);
    await vi.waitFor(() => expect(() => assertAddonRedirectFlowsAvailable()).not.toThrow());

    const flow = startAddonRedirectFlow("bank-addon", STATE, "scope-1");
    mocks.handler?.({ payload: { url: CALLBACK, scopeId: "scope-1" } });

    await expect(flow).resolves.toEqual({ code: "very-secret-code", state: STATE });
  });

  it("ends the flow instead of delivering once the native profile session expired", async () => {
    render(<AddonRedirectListener />);
    await vi.waitFor(() => expect(() => assertAddonRedirectFlowsAvailable()).not.toThrow());

    // The window still holds scope-1, but the protected profile timed out in
    // the native app while the user was signing in at the bank.
    const flow = startAddonRedirectFlow("bank-addon", STATE, "scope-1");
    mocks.handler?.({ payload: { url: CALLBACK, scopeId: null } });

    await expect(flow).rejects.toThrow("The sign-in was cancelled");
  });

  it("does not deliver a callback checked against another native session", async () => {
    render(<AddonRedirectListener />);
    await vi.waitFor(() => expect(() => assertAddonRedirectFlowsAvailable()).not.toThrow());

    const flow = startAddonRedirectFlow("bank-addon", STATE, "scope-1");
    mocks.handler?.({ payload: { url: CALLBACK, scopeId: "scope-2" } });

    await expect(flow).rejects.toThrow("The sign-in was cancelled");
  });

  it("cancels waiting flows when the profile locks", async () => {
    render(<AddonRedirectListener />);
    await vi.waitFor(() => expect(() => assertAddonRedirectFlowsAvailable()).not.toThrow());

    const flow = startAddonRedirectFlow("bank-addon", STATE, "scope-1");
    window.dispatchEvent(new Event("wealthfolio:profile-locked"));

    await expect(flow).rejects.toThrow("The sign-in was cancelled");
  });

  it("cancels waiting flows, stops listening and refuses new ones when it unmounts", async () => {
    const { unmount } = render(<AddonRedirectListener />);
    await vi.waitFor(() => expect(() => assertAddonRedirectFlowsAvailable()).not.toThrow());

    const flow = startAddonRedirectFlow("bank-addon", STATE, "scope-1");
    // Earlier tests unmount their listener during cleanup.
    mocks.unlisten.mockClear();
    unmount();

    await expect(flow).rejects.toThrow("The sign-in was cancelled");
    expect(mocks.unlisten).toHaveBeenCalledTimes(1);
    expect(() => assertAddonRedirectFlowsAvailable()).toThrow(
      "Sign-in results cannot be received right now",
    );
  });

  it("marks flows unsupported on mobile without listening", async () => {
    mocks.isDesktop = false;
    const { unmount } = render(<AddonRedirectListener />);

    await vi.waitFor(() =>
      expect(() => assertAddonRedirectFlowsAvailable()).toThrow(
        "Sign-in redirects are not available in the mobile app",
      ),
    );
    expect(listenAddonRedirect).not.toHaveBeenCalled();
    unmount();
  });

  it("supports web flows without deep links and polls them when the tab is shown", async () => {
    mocks.isTauri = false;
    mocks.isWeb = true;
    const { unmount } = render(<AddonRedirectListener />);
    await vi.waitFor(() => expect(() => assertAddonRedirectFlowsAvailable()).not.toThrow());
    expect(listenAddonRedirect).not.toHaveBeenCalled();

    const relay = reserveAddonRedirectRelay("bank-addon", STATE);
    await relay!.ready;
    const flow = startAddonRedirectFlow("bank-addon", STATE, "scope-1", relay);
    mocks.poll.mockResolvedValueOnce({
      status: "completed",
      result: { code: "very-secret-code", state: STATE },
    });
    document.dispatchEvent(new Event("visibilitychange"));

    await expect(flow).resolves.toEqual({ code: "very-secret-code", state: STATE });
    expect(mocks.poll).toHaveBeenCalledWith("flow-1");

    // The lock still ends web flows.
    const relay2 = reserveAddonRedirectRelay("bank-addon", STATE);
    await relay2!.ready;
    const locked = startAddonRedirectFlow("bank-addon", STATE, "scope-1", relay2);
    window.dispatchEvent(new Event("wealthfolio:profile-locked"));
    await expect(locked).rejects.toThrow("The sign-in was cancelled");
    unmount();
  });
});
