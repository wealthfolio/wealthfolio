import { fakeNativeNavigationAdapter, nativeNavigation } from "@/test/fake-native-navigation";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  Dialog,
  DialogContent,
  DialogTitle,
  DialogTrigger,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
  Popover,
  PopoverContent,
  PopoverTrigger,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  Sheet,
  SheetContent,
  SheetTitle,
  SheetTrigger,
} from "@wealthfolio/ui";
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
  children: <nav>Web bar</nav>,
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
    expect(screen.queryByText("Web bar")).toBeNull();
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

  it("follows a change of page while it is being set up", async () => {
    let setUp = () => {};
    nativeNavigation.barGate = new Promise<void>((resolve) => (setUp = resolve));
    const setTabBar = vi.spyOn(fakeNativeNavigationAdapter, "setNativeTabBar");
    const view = render(<NativeTabBar {...props} />);
    await waitFor(() => expect(setTabBar).toHaveBeenCalledOnce());

    view.rerender(<NativeTabBar {...props} selectedId={null} />);
    setUp();
    await waitFor(() => expect(nativeNavigation.bar).not.toBeNull());
    await waitFor(() => expect(nativeNavigation.selectedId).toBeNull());
    setTabBar.mockRestore();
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
  // The real components: they differ in what they leave in the page once closed.
  it.each([
    [
      "dialog",
      <Dialog key="popup">
        <DialogTrigger>Open</DialogTrigger>
        <DialogContent>
          <DialogTitle>Title</DialogTitle>
        </DialogContent>
      </Dialog>,
    ],
    [
      "sheet",
      <Sheet key="popup">
        <SheetTrigger>Open</SheetTrigger>
        <SheetContent>
          <SheetTitle>Title</SheetTitle>
        </SheetContent>
      </Sheet>,
    ],
    [
      "select",
      <Select key="popup">
        <SelectTrigger aria-label="Open" />
        <SelectContent>
          <SelectItem value="a">A</SelectItem>
        </SelectContent>
      </Select>,
    ],
    [
      "menu",
      <DropdownMenu key="popup">
        <DropdownMenuTrigger>Open</DropdownMenuTrigger>
        <DropdownMenuContent>
          <DropdownMenuItem>A</DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>,
    ],
    [
      "popover",
      <Popover key="popup">
        <PopoverTrigger>Open</PopoverTrigger>
        <PopoverContent>Text</PopoverContent>
      </Popover>,
    ],
  ])("gives its place to the web bar for a %s, and returns, each time", async (_, popup) => {
    const user = userEvent.setup();
    render(popup);
    await renderBar();
    const trigger = screen.getByRole(popup.type === Select ? "combobox" : "button", {
      name: "Open",
    });

    for (let time = 0; time < 2; time++) {
      await user.click(trigger);
      await waitFor(() => expect(nativeNavigation.isBarHidden).toBe(true));
      expect(screen.getByText("Web bar")).toBeInTheDocument();
      await user.keyboard("{Escape}");
      await waitFor(() => expect(nativeNavigation.isBarHidden).toBe(false));
      await waitFor(() => expect(screen.queryByText("Web bar")).toBeNull());
    }
  });

  it("keeps the web bar until the native one is back", async () => {
    await renderBar();
    const popup = document.createElement("div");
    popup.dataset.slot = "dialog-overlay";
    popup.dataset.open = "";
    act(() => document.body.append(popup));
    await waitFor(() => expect(nativeNavigation.isBarHidden).toBe(true));

    let answer: () => void = () => undefined;
    nativeNavigation.hidingGate = new Promise((resolve) => (answer = resolve));
    act(() => popup.remove());
    await waitFor(() => expect(nativeNavigation.isBarHidden).toBe(false));
    expect(screen.getByText("Web bar")).toBeInTheDocument();

    answer();
    await waitFor(() => expect(screen.queryByText("Web bar")).toBeNull());
  });
});
