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

describe("NativeTabBar while the page has a popup", () => {
  it.each(["dialog-overlay", "sheet-overlay", "select-content", "dropdown-menu-content"])(
    "hides for a %s, and returns",
    async (slot) => {
      await renderBar();

      const popup = document.createElement("div");
      popup.dataset.slot = slot;
      act(() => document.body.append(popup));
      await waitFor(() => expect(nativeNavigation.isBarHidden).toBe(true));

      act(() => popup.remove());
      await waitFor(() => expect(nativeNavigation.isBarHidden).toBe(false));
    },
  );
});
