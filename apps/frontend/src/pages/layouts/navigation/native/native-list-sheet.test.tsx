import { fakeNativeNavigationAdapter, nativeNavigation } from "@/test/fake-native-navigation";
import { act, render, waitFor } from "@testing-library/react";
import { DirectionProvider } from "@wealthfolio/ui";
import { StrictMode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { NativeListSheet, type NativeListSheetSection } from "./native-list-sheet";

vi.mock("@/adapters", async () => {
  return (await import("@/test/fake-native-navigation")).fakeNativeNavigationAdapter;
});
vi.mock("./draw-icon", async () => (await import("@/test/fake-native-navigation")).fakeDrawIcon);

const onSelect = vi.fn();
const sections: NativeListSheetSection[] = [
  {
    rows: [
      {
        id: "profile",
        title: "Personal",
        icon: <svg data-icon="face" />,
        isAvatar: true,
        accessibilityLabel: "Profile menu for Personal",
      },
    ],
  },
  { title: "Empty", rows: [] },
  {
    title: "Holdings",
    rows: [
      {
        id: "AAPL",
        title: "AAPL",
        subtitle: "Apple",
        icon: <svg data-icon="trend" />,
        iconKey: "holding",
        isActive: true,
        onSelect,
      },
      { id: "MSFT", title: "MSFT", icon: <svg data-icon="trend" />, iconKey: "holding" },
      { id: "loading", title: "Loading…", isDisabled: true },
    ],
  },
];
const props = {
  title: "Quick launch",
  closeLabel: "Close",
  sections,
  onClose: vi.fn(),
  onUnavailable: vi.fn(),
};

beforeEach(() => {
  nativeNavigation.reset();
  vi.clearAllMocks();
});

describe("NativeListSheet", () => {
  it("presents its rows in sections, with each icon once", async () => {
    render(<NativeListSheet {...props} showsChevrons />);
    await waitFor(() => expect(nativeNavigation.sheet).not.toBeNull());

    const plain = { isAvatar: false, isActive: false, isDisabled: false };
    expect(nativeNavigation.sheet).toMatchObject({
      title: "Quick launch",
      closeLabel: "Close",
      showsChevrons: true,
      rtl: false,
      dark: false,
      content: {
        sections: [
          {
            rows: [
              {
                ...plain,
                id: "profile",
                title: "Personal",
                iconKey: "profile",
                isAvatar: true,
                accessibilityLabel: "Profile menu for Personal",
              },
            ],
          },
          {
            title: "Holdings",
            rows: [
              {
                ...plain,
                id: "AAPL",
                title: "AAPL",
                subtitle: "Apple",
                iconKey: "holding",
                isActive: true,
              },
              { ...plain, id: "MSFT", title: "MSFT", iconKey: "holding" },
              { ...plain, id: "loading", title: "Loading…", isDisabled: true },
            ],
          },
        ],
        icons: { profile: "avatar:face", holding: "icon:trend" },
      },
    });
    expect(nativeNavigation.sheet?.search).toBeUndefined();
  });

  it.each([
    ["font-sans", "sans"],
    ["font-serif", "serif"],
    ["font-mono", "mono"],
  ])("follows the app's font setting: %s", async (fontClass, fontStyle) => {
    document.body.classList.add(fontClass);
    render(<NativeListSheet {...props} />);
    await waitFor(() => expect(nativeNavigation.sheet).toMatchObject({ fontStyle }));
    document.body.classList.remove(fontClass);
  });

  it("shows right-to-left text in sans, as the pages do", async () => {
    document.body.classList.add("font-mono");
    render(
      <DirectionProvider direction="rtl">
        <NativeListSheet {...props} />
      </DirectionProvider>,
    );
    await waitFor(() =>
      expect(nativeNavigation.sheet).toMatchObject({ rtl: true, fontStyle: "sans" }),
    );
    document.body.classList.remove("font-mono");
  });

  it("runs the tapped row's action", async () => {
    render(<NativeListSheet {...props} />);
    await waitFor(() => expect(nativeNavigation.sheet).not.toBeNull());

    nativeNavigation.tapRow("AAPL");

    expect(onSelect).toHaveBeenCalledTimes(1);
    expect(props.onClose).toHaveBeenCalledTimes(1);
  });

  it("passes on its search text, and shows the rows that change in the same sheet", async () => {
    const search = { placeholder: "Search", emptyText: "Nothing found", onChange: vi.fn() };
    const view = render(<NativeListSheet {...props} search={search} />);
    await waitFor(() => expect(nativeNavigation.sheet).not.toBeNull());
    expect(nativeNavigation.sheet?.search).toEqual({
      placeholder: "Search",
      emptyText: "Nothing found",
    });

    nativeNavigation.search("ms");
    expect(search.onChange).toHaveBeenCalledWith("ms");

    const matches = [{ title: "Holdings", rows: [sections[2].rows[1]] }];
    view.rerender(<NativeListSheet {...props} search={search} sections={matches} />);
    await waitFor(() => expect(nativeNavigation.rowIds()).toEqual(["MSFT"]));
    expect(nativeNavigation.sheet?.content.icons).toEqual({ holding: "icon:trend" });
    expect(nativeNavigation.presentations).toBe(1);
  });

  it("ends on the current rows when they change back during an update", async () => {
    let acknowledge = () => undefined as void;
    nativeNavigation.updateGate = new Promise((resolve) => (acknowledge = resolve));
    const view = render(<NativeListSheet {...props} />);
    await waitFor(() => expect(nativeNavigation.sheet).not.toBeNull());
    const allRows = nativeNavigation.rowIds();

    view.rerender(<NativeListSheet {...props} sections={[sections[0]]} />);
    await waitFor(() => expect(nativeNavigation.rowIds()).toEqual(["profile"]));
    view.rerender(<NativeListSheet {...props} />);
    acknowledge();
    await waitFor(() => expect(nativeNavigation.rowIds()).toEqual(allRows));
  });

  it("marks a row with a badge", async () => {
    const rows = [{ id: "connect", title: "Connect", badge: "error" as const }];
    render(<NativeListSheet {...props} sections={[{ rows }]} />);
    await waitFor(() => expect(nativeNavigation.sheet).not.toBeNull());
    expect(nativeNavigation.sheet?.content.sections[0].rows[0].badge).toBe("error");
  });

  it("shows rows that changed while it was opening", async () => {
    const view = render(<NativeListSheet {...props} />);
    view.rerender(<NativeListSheet {...props} sections={[sections[0]]} />);
    await waitFor(() => expect(nativeNavigation.rowIds()).toEqual(["profile"]));
  });

  it("closes when unmounted, also before it was presented", async () => {
    const view = render(<NativeListSheet {...props} />);
    await waitFor(() => expect(nativeNavigation.sheet).not.toBeNull());
    view.unmount();
    await waitFor(() => expect(nativeNavigation.sheet).toBeNull());

    render(<NativeListSheet {...props} />).unmount();
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve));
    });
    expect(nativeNavigation.presentations).toBe(1);
  });

  it("closes when unmounted while it is being presented", async () => {
    let present = () => undefined as void;
    nativeNavigation.presentationGate = new Promise((resolve) => (present = resolve));
    const presentNativeSheet = vi.spyOn(fakeNativeNavigationAdapter, "presentNativeSheet");
    const view = render(<NativeListSheet {...props} />);
    await waitFor(() => expect(presentNativeSheet).toHaveBeenCalled());

    view.unmount();
    present();
    await waitFor(() => expect(nativeNavigation.presentations).toBe(1));
    await waitFor(() => expect(nativeNavigation.sheet).toBeNull());
  });

  it("stays open in strict mode, which mounts it twice", async () => {
    const dismissNativeSheet = vi.spyOn(fakeNativeNavigationAdapter, "dismissNativeSheet");
    const view = render(<NativeListSheet {...props} />, { wrapper: StrictMode });
    await waitFor(() => expect(nativeNavigation.sheet).not.toBeNull());
    expect(nativeNavigation.presentations).toBe(1);
    expect(dismissNativeSheet).not.toHaveBeenCalled();

    view.unmount();
    await waitFor(() => expect(nativeNavigation.sheet).toBeNull());
  });

  it("opens the row that was on screen when a search is about to remove it", async () => {
    const view = render(<NativeListSheet {...props} />);
    await waitFor(() => expect(nativeNavigation.sheet).not.toBeNull());

    view.rerender(<NativeListSheet {...props} sections={[sections[0]]} />);
    nativeNavigation.tapRow("AAPL");
    expect(onSelect).toHaveBeenCalledTimes(1);
  });

  it("says when it can't be presented", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => undefined);
    nativeNavigation.isSheetBroken = true;
    render(<NativeListSheet {...props} />);
    await waitFor(() => expect(props.onUnavailable).toHaveBeenCalledTimes(1));
    expect(props.onClose).not.toHaveBeenCalled();
  });

  it("says when it can't be updated, and closing after that is not its user's", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => undefined);
    const view = render(<NativeListSheet {...props} />);
    await waitFor(() => expect(nativeNavigation.sheet).not.toBeNull());
    nativeNavigation.isUpdateBroken = true;
    view.rerender(<NativeListSheet {...props} sections={[sections[0]]} />);
    await waitFor(() => expect(props.onUnavailable).toHaveBeenCalledTimes(1));

    view.unmount();
    nativeNavigation.dismissSheet();
    expect(props.onClose).not.toHaveBeenCalled();
  });
});
