import { readdirSync, readFileSync } from "node:fs";
import path from "node:path";
import { beforeEach, describe, expect, it, vi } from "vitest";
import * as nativeNavigation from "./native-navigation";

const tauri = vi.hoisted(() => ({
  invoke: vi.fn(() => Promise.resolve()),
  listeners: new Map<string, (payload: unknown) => void>(),
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: tauri.invoke,
  addPluginListener: (plugin: string, event: string, handler: (payload: unknown) => void) => {
    expect(plugin).toBe("native-navigation");
    tauri.listeners.set(event, handler);
    return Promise.resolve({
      unregister: () => {
        tauri.listeners.delete(event);
        return Promise.resolve();
      },
    });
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
  tauri.listeners.clear();
});

// Nothing else checks these names against each other: a wrong one fails only on a phone.
describe("the native navigation plugin", () => {
  const commands = matches(adapter, /plugin:native-navigation\|(\w+)/g).sort();

  it("implements, declares and allows the commands called here", () => {
    const toSnakeCase = (name: string) => name.replace(/[A-Z]/g, (c) => `_${c.toLowerCase()}`);
    const implemented = matches(swift, /@objc public func (\w+)\(_ invoke: Invoke\)/g);
    expect(implemented.map(toSnakeCase).sort()).toEqual(commands);

    // The listener commands are the plugin base class's.
    const all = [...commands, "register_listener", "remove_listener"].sort();
    const declared = /const COMMANDS[^=]*= &\[([^\]]*)\]/.exec(read("build.rs"))![1];
    expect(matches(declared, /"(\w+)"/g).sort()).toEqual(all);
    const allowed = matches(read("permissions/default.toml"), /"allow-([a-z-]+)"/g);
    expect(allowed.map((name) => name.replaceAll("-", "_")).sort()).toEqual(all);
  });

  it("sends the events listened to here", async () => {
    await nativeNavigation.listenNativeTabSelected(vi.fn());
    await nativeNavigation.listenNativeTabBarHeight(vi.fn());
    await nativeNavigation.listenNativeSheet("a", {
      onRowSelected: vi.fn(),
      onSearchChanged: vi.fn(),
      onDismissed: vi.fn(),
    });
    expect(matches(swift, /trigger\("(\w+)"/g).sort()).toEqual([...tauri.listeners.keys()].sort());
  });
});

describe("listenNativeSheet", () => {
  it("hears only its own sheet, until it stops", async () => {
    const handlers = { onRowSelected: vi.fn(), onSearchChanged: vi.fn(), onDismissed: vi.fn() };
    const unlisten = await nativeNavigation.listenNativeSheet("mine", handlers);

    tauri.listeners.get("sheetRowSelected")?.({ sheetId: "other", id: "row" });
    tauri.listeners.get("sheetDismissed")?.({ sheetId: "other" });
    expect(handlers.onRowSelected).not.toHaveBeenCalled();
    expect(handlers.onDismissed).not.toHaveBeenCalled();

    tauri.listeners.get("sheetRowSelected")?.({ sheetId: "mine", id: "row" });
    tauri.listeners.get("sheetSearchChanged")?.({ sheetId: "mine", text: "aapl" });
    tauri.listeners.get("sheetDismissed")?.({ sheetId: "mine" });
    expect(handlers.onRowSelected).toHaveBeenCalledWith("row");
    expect(handlers.onSearchChanged).toHaveBeenCalledWith("aapl");
    expect(handlers.onDismissed).toHaveBeenCalledTimes(1);

    await unlisten();
    expect(tauri.listeners.size).toBe(0);
  });
});
