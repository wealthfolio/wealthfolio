import { fakeNativeNavigationAdapter, nativeNavigation } from "@/test/fake-native-navigation";
import { render } from "@/test/render";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import type { HTMLAttributes } from "react";
import { createPortal } from "react-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { MobileNavigationContainer } from "./mobile-navigation-container";

const mocks = vi.hoisted(() => ({
  platform: { isIOS: true, isTauri: true },
  location: { pathname: "/holdings", key: "1" },
  updatePortfolio: vi.fn(() => Promise.resolve()),
  isHapticFeedbackOff: vi.fn(() => false),
}));

vi.mock("@/adapters", async () => ({
  ...(await import("@/test/fake-native-navigation")).fakeNativeNavigationAdapter,
  updatePortfolio: mocks.updatePortfolio,
  syncTriggerCycle: () => Promise.resolve(),
}));
vi.mock("@/hooks/use-platform", () => ({ usePlatform: () => mocks.platform }));
vi.mock("@/hooks/use-calculate-portfolio", () => ({
  useUpdatePortfolioMutation: () => ({ mutateAsync: vi.fn() }),
}));
vi.mock("@/hooks/use-haptic-feedback", () => ({
  isHapticFeedbackOff: mocks.isHapticFeedbackOff,
  useHapticFeedback: () => ({ triggerHaptic: vi.fn() }),
}));
vi.mock("@tanstack/react-query", () => ({
  useQueryClient: () => ({ invalidateQueries: () => Promise.resolve() }),
}));
vi.mock("react-router-dom", () => ({ useLocation: () => mocks.location }));
vi.mock("./mobile-stack/mobile-stack-outlet", () => ({
  MobileStackOutlet: ({ scrollProps }: { scrollProps: HTMLAttributes<HTMLDivElement> }) => (
    <div data-page-scroll-container data-testid="page" {...scrollProps}>
      <p>In the page</p>
      {/* Set higher up in the app, but jsdom doesn't inherit variables. */}
      <div style={{ overflowY: "auto", "--page-header-height": "96px" } as React.CSSProperties}>
        Under a fixed header
      </div>
      {createPortal(<p>In a sheet</p>, document.body)}
    </div>
  ),
}));

/** jsdom has no animations. This is the page held down below the spinner. */
const gap = { effect: null, reverse: vi.fn() };
const animate = vi.fn((_keyframes: Keyframe[] | PropertyIndexedKeyframes | null) => gap);

beforeEach(() => {
  gap.reverse.mockReset();
  animate.mockClear();
  Element.prototype.animate = animate as unknown as Element["animate"];
  nativeNavigation.reset();
  mocks.platform = { isIOS: true, isTauri: true };
  mocks.location = { pathname: "/holdings", key: "1" };
  mocks.updatePortfolio.mockReset().mockResolvedValue(undefined);
});

const at = (y: number) => ({ touches: [{ clientX: 100, clientY: y }] });
const touch = (text: string) =>
  act(async () => void fireEvent.touchStart(screen.getByText(text), at(100)));

/** A pull that is long enough for the web pull to refresh. */
async function pull(text: string) {
  await touch(text);
  fireEvent.touchMove(screen.getByText(text), at(200));
  fireEvent.touchMove(screen.getByText(text), at(400));
  await act(async () => void fireEvent.touchEnd(screen.getByText(text), { touches: [] }));
}

describe("pull to refresh in the iOS app", () => {
  it("refreshes when the native side says so, and then ends its spinner", async () => {
    let finish = () => {};
    mocks.updatePortfolio.mockReturnValue(new Promise<void>((resolve) => (finish = resolve)));
    render(<MobileNavigationContainer />);

    await pull("In the page");
    // The native side follows this touch: the web pull must not refresh too.
    expect(mocks.updatePortfolio).not.toHaveBeenCalled();
    expect(nativeNavigation.pull).toMatchObject({ x: 100, y: 100, top: 0 });

    nativeNavigation.releasePull();
    expect(mocks.updatePortfolio).toHaveBeenCalledOnce();
    expect(nativeNavigation.isSpinning).toBe(true);
    // The page stays down, clear of the spinner.
    expect(animate.mock.contexts).toEqual([screen.getByTestId("page")]);
    expect(animate).toHaveBeenCalledWith({ translate: ["0 0", "0 60px"] }, expect.anything());

    // One refresh at a time.
    nativeNavigation.pull = null;
    await pull("In the page");
    expect(nativeNavigation.pull).toBeNull();

    expect(gap.reverse).not.toHaveBeenCalled();
    finish();
    await waitFor(() => expect(nativeNavigation.isSpinning).toBe(false));
    expect(gap.reverse).toHaveBeenCalledOnce();
    await touch("In the page");
    expect(nativeNavigation.pull).not.toBeNull();
  });

  it("ends the spinner after a failed refresh too", async () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => undefined);
    mocks.updatePortfolio.mockRejectedValue(new Error("offline"));
    render(<MobileNavigationContainer />);
    await touch("In the page");
    nativeNavigation.releasePull();
    await waitFor(() => expect(nativeNavigation.isSpinning).toBe(false));
    expect(gap.reverse).toHaveBeenCalledOnce();
    error.mockRestore();
  });

  it("shows the spinner below a header that stays in place", async () => {
    render(<MobileNavigationContainer />);
    // jsdom has no layout. The scroller starts lower down, as below the banner for sync.
    const scroller = screen.getByText("Under a fixed header");
    vi.spyOn(scroller, "scrollHeight", "get").mockReturnValue(2000);
    vi.spyOn(scroller, "getBoundingClientRect").mockReturnValue(new DOMRect(0, 40, 390, 700));
    await touch("Under a fixed header");
    expect(nativeNavigation.pull?.top).toBe(136);
  });

  it.each(["canFollowPull", "isPullBroken"] as const)(
    "leaves the touch to the web pull if the native side can't follow it (%s)",
    async (flag) => {
      const warn = vi.spyOn(console, "warn").mockImplementation(() => undefined);
      nativeNavigation[flag] = !nativeNavigation[flag];
      render(<MobileNavigationContainer />);
      await pull("In the page");
      expect(mocks.updatePortfolio).toHaveBeenCalledOnce();
      warn.mockRestore();
    },
  );

  it("leaves alone touches in popups, down the page, and in Settings", async () => {
    const { rerender } = render(<MobileNavigationContainer />);
    await pull("In a sheet");
    const page = screen.getByTestId("page");
    page.scrollTop = 10;
    await pull("In the page");
    page.scrollTop = 0;
    mocks.location = { pathname: "/settings/general", key: "2" };
    rerender(<MobileNavigationContainer />);
    await pull("In the page");
    expect(nativeNavigation.pull).toBeNull();
    expect(mocks.updatePortfolio).not.toHaveBeenCalled();
  });

  it("takes the spinner off a popup that opens during the refresh", async () => {
    mocks.updatePortfolio.mockReturnValue(new Promise(() => {}));
    render(<MobileNavigationContainer />);
    await touch("In the page");
    nativeNavigation.releasePull();
    expect(nativeNavigation.isSpinning).toBe(true);

    const popup = document.createElement("div");
    popup.dataset.slot = "dialog-overlay";
    popup.dataset.open = "";
    document.body.append(popup);
    await waitFor(() => expect(nativeNavigation.isSpinning).toBe(false));
    expect(gap.reverse).toHaveBeenCalledOnce();
    popup.remove();
  });

  it("takes the spinner away once the page is scrolled or the phone turned", async () => {
    mocks.updatePortfolio.mockReturnValue(new Promise(() => {}));
    for (const move of ["scroll", "turn"]) {
      gap.reverse.mockReset();
      const { unmount } = render(<MobileNavigationContainer />);
      await touch("In the page");
      nativeNavigation.releasePull();
      const page = screen.getByTestId("page");
      // The bounce back to the top.
      fireEvent.scroll(page);
      expect(nativeNavigation.isSpinning).toBe(true);

      page.scrollTop = move === "scroll" ? 20 : 0;
      fireEvent(move === "scroll" ? page : window, new Event(move === "scroll" ? move : "resize"));
      expect(nativeNavigation.isSpinning).toBe(false);
      expect(gap.reverse).toHaveBeenCalledOnce();
      unmount();
    }
  });

  it("keeps bars at the bottom of the page above the tab bar", async () => {
    render(<MobileNavigationContainer />);
    const page = screen.getByTestId("page");
    page.insertAdjacentHTML(
      "beforeend",
      `<div class="sticky" style="position: sticky; top: 0; bottom: auto">Header</div>
       <div class="sticky" style="position: sticky; bottom: 80px">At the bottom</div>
       <div class="sticky" style="position: sticky; bottom: 80px">Near it</div>
       <div class="sticky" style="position: sticky; bottom: 80px">On a short page</div>`,
    );
    const bottoms = { "At the bottom": 720, "Near it": 700, "On a short page": 500 };
    vi.spyOn(page, "getBoundingClientRect").mockReturnValue(new DOMRect(0, 0, 390, 800));
    for (const [text, bottom] of Object.entries(bottoms)) {
      vi.spyOn(screen.getByText(text), "getBoundingClientRect").mockReturnValue(
        new DOMRect(0, bottom - 50, 390, 50),
      );
    }
    await touch("In the page");
    nativeNavigation.releasePull();
    const moves = animate.mock.contexts.map((element, i) => [
      element === page ? "Page" : (element as Element).textContent,
      (animate.mock.calls[i][0] as PropertyIndexedKeyframes).translate,
    ]);
    expect(moves).toEqual([
      ["Page", ["0 0", "0 60px"]],
      ["At the bottom", ["0 0", "0 -60px"]],
      ["Near it", ["0 0", "0 -40px"]],
    ]);
  });

  it("takes the spinner off another page that shows during the refresh", async () => {
    mocks.updatePortfolio.mockReturnValue(new Promise(() => {}));
    const { rerender } = render(<MobileNavigationContainer />);
    await touch("In the page");
    nativeNavigation.releasePull();
    rerender(<MobileNavigationContainer />);
    expect(nativeNavigation.isSpinning).toBe(true);

    mocks.location = { pathname: "/activities", key: "2" };
    rerender(<MobileNavigationContainer />);
    expect(nativeNavigation.isSpinning).toBe(false);
    expect(gap.reverse).toHaveBeenCalledOnce();
  });

  it("tells the native side at each pull whether it may vibrate", async () => {
    render(<MobileNavigationContainer />);
    await touch("In the page");
    expect(nativeNavigation.pull?.vibrates).toBe(true);
    mocks.isHapticFeedbackOff.mockReturnValueOnce(true);
    await touch("In the page");
    expect(nativeNavigation.pull?.vibrates).toBe(false);
  });

  it("doesn't leave the spinner behind when the pages go away during the refresh", async () => {
    mocks.updatePortfolio.mockReturnValue(new Promise(() => {}));
    const { unmount } = render(<MobileNavigationContainer />);
    await touch("In the page");
    nativeNavigation.releasePull();
    expect(nativeNavigation.isSpinning).toBe(true);
    unmount();
    expect(nativeNavigation.isSpinning).toBe(false);
  });
});

it("keeps the web pull to refresh everywhere else", async () => {
  mocks.platform = { isIOS: true, isTauri: false };
  const follow = vi.spyOn(fakeNativeNavigationAdapter, "followNativePull");
  const finish = vi.spyOn(fakeNativeNavigationAdapter, "finishNativeRefresh");
  const { unmount } = render(<MobileNavigationContainer />);
  await pull("In the page");
  expect(follow).not.toHaveBeenCalled();
  expect(nativeNavigation.pull).toBeNull();
  expect(mocks.updatePortfolio).toHaveBeenCalledOnce();
  unmount();
  expect(finish).not.toHaveBeenCalled();
});
