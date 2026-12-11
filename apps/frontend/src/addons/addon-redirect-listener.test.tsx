import { render } from "@/test/render";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  isTauri: true,
  isDesktop: true,
  handler: undefined as ((event: { payload: unknown }) => void) | undefined,
  unlisten: vi.fn(),
  error: vi.fn(),
}));

vi.mock("@/adapters", () => ({
  get isTauri() {
    return mocks.isTauri;
  },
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
import { assertAddonRedirectFlowsAvailable, startAddonRedirectFlow } from "./addon-redirect-flow";
import { AddonRedirectListener } from "./addon-redirect-listener";

const STATE = "state-0123456789abcdef";
const CALLBACK = `wealthfolio://addon/bank-addon/callback?code=very-secret-code&state=${STATE}`;

describe("AddonRedirectListener", () => {
  beforeEach(() => {
    mocks.isTauri = true;
    mocks.isDesktop = true;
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

  it.each([
    ["mobile", true, false],
    ["web", false, true],
  ])("marks flows unsupported on %s without listening", async (_name, isTauri, isDesktop) => {
    mocks.isTauri = isTauri;
    mocks.isDesktop = isDesktop;
    const { unmount } = render(<AddonRedirectListener />);

    await vi.waitFor(() =>
      expect(() => assertAddonRedirectFlowsAvailable()).toThrow(
        "Sign-in redirects are available only in the desktop app",
      ),
    );
    expect(listenAddonRedirect).not.toHaveBeenCalled();
    unmount();
  });
});
