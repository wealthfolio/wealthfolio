import { nativeNavigation } from "@/test/fake-native-navigation";
import { act, render, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { NativeTabBar } from "./native-tab-bar";

vi.mock("@/adapters", async () => {
  return (await import("@/test/fake-native-navigation")).fakeNativeNavigationAdapter;
});
vi.mock("./draw-icon", async () => (await import("@/test/fake-native-navigation")).fakeDrawIcon);

const items = [
  { id: "/dashboard", title: "Dashboard", icon: <svg data-icon="dashboard" /> },
  { id: "#search", title: "Search", icon: <svg data-icon="search" />, isAction: true },
];
const props = {
  items,
  selectedId: "/dashboard",
  onSelect: vi.fn(),
  onHeightChange: vi.fn(),
  onUnavailable: vi.fn(),
};

async function renderBar(overrides: Partial<typeof props> = {}) {
  const view = render(<NativeTabBar {...props} {...overrides} />);
  await waitFor(() => expect(props.onHeightChange).toHaveBeenLastCalledWith(83));
  return view;
}

beforeEach(() => {
  nativeNavigation.reset();
  vi.clearAllMocks();
});

describe("NativeTabBar", () => {
  it("shows the items with their icons and the theme's colour", async () => {
    await renderBar();

    expect(nativeNavigation.bar).toEqual({
      tabs: [
        { id: "/dashboard", title: "Dashboard", icon: "icon:dashboard", isAction: false },
        { id: "#search", title: "Search", icon: "icon:search", isAction: true },
      ],
      selectedId: "/dashboard",
      rtl: false,
      dark: false,
      tint: "#1c1917ff",
    });
    expect(nativeNavigation.isBarHidden).toBe(false);
  });

  it("follows the theme, the titles and the selected item", async () => {
    const view = await renderBar();

    act(() => document.documentElement.classList.add("dark"));
    await waitFor(() => expect(nativeNavigation.bar?.dark).toBe(true));
    act(() => document.documentElement.classList.remove("dark"));
    await waitFor(() => expect(nativeNavigation.bar?.dark).toBe(false));

    const translated = [{ ...items[0], title: "Tableau de bord" }, items[1]];
    view.rerender(<NativeTabBar {...props} items={translated} />);
    await waitFor(() => expect(nativeNavigation.bar?.tabs[0].title).toBe("Tableau de bord"));

    view.rerender(<NativeTabBar {...props} items={translated} selectedId={null} />);
    expect(nativeNavigation.selectedId).toBeNull();
  });

  it("passes taps on", async () => {
    await renderBar();
    nativeNavigation.tapTab("#search");
    expect(props.onSelect).toHaveBeenCalledWith("#search");
  });

  it("reports its height, and hides when unmounted", async () => {
    const view = await renderBar();

    nativeNavigation.resizeBar(53);
    expect(props.onHeightChange).toHaveBeenLastCalledWith(53);

    view.unmount();
    expect(props.onHeightChange).toHaveBeenLastCalledWith(null);
    expect(nativeNavigation.isBarHidden).toBe(true);

    nativeNavigation.tapTab("#search");
    nativeNavigation.resizeBar(83);
    expect(props.onSelect).not.toHaveBeenCalled();
    expect(props.onHeightChange).toHaveBeenLastCalledWith(null);
  });

  it("says when it can't be set up", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => undefined);
    nativeNavigation.isBarBroken = true;
    render(<NativeTabBar {...props} />);
    await waitFor(() => expect(props.onUnavailable).toHaveBeenCalled());
  });

  it("says when it stops working", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => undefined);
    const view = await renderBar();
    expect(props.onUnavailable).not.toHaveBeenCalled();
    nativeNavigation.isBarBroken = true;
    view.rerender(<NativeTabBar {...props} selectedId={null} />);
    await waitFor(() => expect(props.onUnavailable).toHaveBeenCalled());
  });
});

describe("NativeTabBar under web content", () => {
  function addToPage(slot: string, { top, bottom }: { top: number; bottom: number }) {
    const element = document.createElement("div");
    element.dataset.slot = slot;
    element.getBoundingClientRect = () => ({ top, bottom, height: bottom - top }) as DOMRect;
    act(() => document.body.append(element));
    return element;
  }

  // jsdom's window is 768 tall, so the bar, 83 tall, is from 685 down.
  it.each([
    ["a dialog", "dialog-overlay", { top: 0, bottom: 768 }],
    ["a sheet", "sheet-overlay", { top: 0, bottom: 768 }],
    ["a popup that reaches it", "select-content", { top: 500, bottom: 700 }],
  ])("hides for %s, and returns", async (_name, slot, box) => {
    await renderBar();

    const element = addToPage(slot, box);
    await waitFor(() => expect(nativeNavigation.isBarHidden).toBe(true));

    act(() => element.remove());
    await waitFor(() => expect(nativeNavigation.isBarHidden).toBe(false));
  });

  it("stays for a popup above it", async () => {
    await renderBar();

    const popup = addToPage("select-content", { top: 80, bottom: 400 });
    await act(async () => {
      await new Promise((resolve) => requestAnimationFrame(resolve));
    });

    expect(nativeNavigation.isBarHidden).toBe(false);
    popup.remove();
  });
});
