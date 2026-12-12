import { readdirSync, readFileSync } from "node:fs";
import path from "node:path";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { NativeSheetConfig } from "../types";
import * as nativeNavigation from "./native-navigation";

const tauri = vi.hoisted(() => ({
  invoke: vi.fn((_command: string, _args: { onEvent: { send: (event: unknown) => void } }) =>
    Promise.resolve(),
  ),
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

beforeEach(() => {
  tauri.invoke.mockClear();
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
    expect(matches(swift, /\.sendEvent\("(\w+)"/g).sort()).toEqual(handled.sort());
  });
});

/** Sends an event as the native side does, through the channel of the last call. */
const send = (event: unknown) => tauri.invoke.mock.lastCall![1].onEvent.send(event);

describe("setNativeTabBar", () => {
  it("passes the bar's events on, with a channel of its own for each call", async () => {
    const config = { tabs: [], selectedId: null, rtl: false, dark: false, tint: "#000000ff" };
    const handlers = { onSelected: vi.fn(), onHeightChanged: vi.fn() };
    await nativeNavigation.setNativeTabBar(config, handlers);
    await nativeNavigation.setNativeTabBar(config, handlers);
    const [first, second] = tauri.invoke.mock.calls.map(([, args]) => args.onEvent);
    expect(first).not.toBe(second);

    send({ type: "selected", id: "/holdings" });
    expect(handlers.onSelected).toHaveBeenCalledWith("/holdings");
    expect(handlers.onHeightChanged).not.toHaveBeenCalled();
    send({ type: "heightChanged", height: 53 });
    expect(handlers.onHeightChanged).toHaveBeenCalledWith(53);
  });
});

describe("presentNativeSheet", () => {
  it("passes the sheet's events on", async () => {
    const handlers = { onRowSelected: vi.fn(), onSearchChanged: vi.fn(), onDismissed: vi.fn() };
    await nativeNavigation.presentNativeSheet({} as NativeSheetConfig, handlers);

    send({ type: "rowSelected", id: "row" });
    expect(handlers.onRowSelected).toHaveBeenCalledWith("row");
    send({ type: "searchChanged", text: "aapl" });
    expect(handlers.onSearchChanged).toHaveBeenCalledWith("aapl");
    expect(handlers.onDismissed).not.toHaveBeenCalled();
    send({ type: "dismissed" });
    expect(handlers.onDismissed).toHaveBeenCalledTimes(1);
  });
});
