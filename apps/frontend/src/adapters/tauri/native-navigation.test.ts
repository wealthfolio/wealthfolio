import { readdirSync, readFileSync } from "node:fs";
import path from "node:path";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { NativeSheetConfig, NativeSheetHandlers } from "../types";

const tauri = vi.hoisted(() => ({
  invoke: vi.fn((_command: string, _args: Record<string, unknown>) => Promise.resolve()),
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: tauri.invoke,
  Channel: class {
    constructor(readonly send: (event: unknown) => void) {}
  },
}));

const pluginDir = path.resolve(import.meta.dirname, "../../../../tauri/plugins/native-navigation");
const swiftDir = path.join(pluginDir, "ios/Sources");
const read = (file: string) => readFileSync(path.join(pluginDir, file), "utf8");
const matches = (text: string, pattern: RegExp) =>
  Array.from(text.matchAll(pattern), (match) => match[1]);

const adapter = readFileSync(path.join(import.meta.dirname, "native-navigation.ts"), "utf8");
const swift = readdirSync(swiftDir)
  .map((file) => readFileSync(path.join(swiftDir, file), "utf8"))
  .join("\n");

let nativeNavigation: typeof import("./native-navigation");

beforeEach(async () => {
  tauri.invoke.mockReset().mockResolvedValue(undefined);
  // As after a page load: no channel yet.
  vi.resetModules();
  nativeNavigation = await import("./native-navigation");
});

// Nothing else checks these names against each other: a wrong one fails only on a phone.
describe("the native navigation plugin", () => {
  const commands = matches(adapter, /plugin:native-navigation\|(\w+)/g).sort();

  it("implements, declares and allows the commands called here", () => {
    const toSnakeCase = (name: string) => name.replace(/[A-Z]/g, (c) => `_${c.toLowerCase()}`);
    const implemented = matches(swift, /@objc public func (\w+)\(_ invoke: Invoke\)/g);
    expect(implemented.map(toSnakeCase).sort()).toEqual(commands);

    const declared = /const COMMANDS[^=]*= &\[([^\]]*)\]/.exec(read("build.rs"))![1];
    expect(matches(declared, /"(\w+)"/g).sort()).toEqual(commands);
    const allowed = matches(read("permissions/default.toml"), /"allow-([a-z-]+)"/g);
    expect(allowed.map((name) => name.replaceAll("-", "_")).sort()).toEqual(commands);
  });

  it("sends the events handled here", () => {
    const handled = matches(adapter, /\{ type: "(\w+)"/g);
    expect(matches(swift, /\bsendEvent\("(\w+)"/g).sort()).toEqual(handled.sort());
  });
});

const LISTEN = "plugin:native-navigation|listen";
const listenCalls = () => tauri.invoke.mock.calls.filter(([command]) => command === LISTEN);

/** Sends an event as the native side does. */
function send(event: unknown) {
  const { onEvent } = listenCalls().at(-1)![1] as { onEvent: { send: (event: unknown) => void } };
  onEvent.send(event);
}

const barConfig = { tabs: [], selectedId: null, rtl: false, dark: false, tint: "#000000ff" };
const barHandlers = () => ({ onSelected: vi.fn(), onHeightChanged: vi.fn() });
const sheetHandlers = () => ({
  onRowSelected: vi.fn(),
  onSearchChanged: vi.fn(),
  onDismissed: vi.fn(),
});
const presentSheet = (sheetId: string, handlers: NativeSheetHandlers) =>
  nativeNavigation.presentNativeSheet({ sheetId } as NativeSheetConfig, handlers);

describe("the events' channel", () => {
  it("is opened once, before the first command that has events", async () => {
    await Promise.all([
      nativeNavigation.setNativeTabBar(barConfig, barHandlers()),
      presentSheet("a", sheetHandlers()),
    ]);
    await presentSheet("b", sheetHandlers());
    expect(listenCalls()).toHaveLength(1);
    expect(tauri.invoke.mock.calls[0][0]).toBe(LISTEN);
  });

  it("fails the command if it can't be opened, and is tried again", async () => {
    tauri.invoke.mockRejectedValueOnce(new Error("No channel"));
    await expect(presentSheet("a", sheetHandlers())).rejects.toThrow("No channel");
    await expect(presentSheet("b", sheetHandlers())).resolves.toBeUndefined();
    expect(listenCalls()).toHaveLength(2);
  });
});

describe("setNativeTabBar", () => {
  it("passes the bar's events on to the last handlers", async () => {
    const [replaced, handlers] = [barHandlers(), barHandlers()];
    await nativeNavigation.setNativeTabBar(barConfig, replaced);
    await nativeNavigation.setNativeTabBar(barConfig, handlers);
    const onTouch = vi.fn();
    nativeNavigation.nativeTouches.addEventListener("touch", onTouch);

    send({ type: "tabSelected", id: "/holdings" });
    expect(handlers.onSelected).toHaveBeenCalledWith("/holdings");
    expect(handlers.onHeightChanged).not.toHaveBeenCalled();
    send({ type: "tabBarHeightChanged", height: 53 });
    expect(handlers.onHeightChanged).toHaveBeenCalledWith(53);
    expect(replaced.onSelected).not.toHaveBeenCalled();
    // Only the tap was the user's.
    expect(onTouch).toHaveBeenCalledOnce();
  });
});

describe("followNativePull", () => {
  it("opens the channel first, and refreshes through the last touch's handler", async () => {
    const pull = { x: 1, y: 2, top: 0, dark: false, label: "Refreshing", vibrates: true };
    const [replaced, onRefresh] = [vi.fn(), vi.fn()];
    tauri.invoke.mockImplementation((command: string) =>
      Promise.resolve((command === LISTEN ? undefined : { isFollowed: true }) as undefined),
    );
    await nativeNavigation.followNativePull(pull, replaced);
    await expect(nativeNavigation.followNativePull(pull, onRefresh)).resolves.toEqual({
      isFollowed: true,
    });

    expect(tauri.invoke.mock.calls[0][0]).toBe(LISTEN);
    send({ type: "refreshRequested" });
    expect(onRefresh).toHaveBeenCalledOnce();
    expect(replaced).not.toHaveBeenCalled();
  });
});

describe("presentNativeSheet", () => {
  it("passes each sheet's events on, until it is dismissed", async () => {
    const [handlers, other] = [sheetHandlers(), sheetHandlers()];
    await presentSheet("a", handlers);
    await presentSheet("b", other);

    send({ type: "sheetRowSelected", sheetId: "a", id: "row" });
    expect(handlers.onRowSelected).toHaveBeenCalledWith("row");
    send({ type: "sheetSearchChanged", sheetId: "a", text: "aapl" });
    expect(handlers.onSearchChanged).toHaveBeenCalledWith("aapl");
    expect(handlers.onDismissed).not.toHaveBeenCalled();
    send({ type: "sheetDismissed", sheetId: "a" });
    send({ type: "sheetDismissed", sheetId: "a" });
    expect(handlers.onDismissed).toHaveBeenCalledTimes(1);
    for (const handler of Object.values(other)) expect(handler).not.toHaveBeenCalled();
  });
});
