import { act, render, screen } from "@testing-library/react";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { AddonRouteFallback } from "./addon-route-fallback";
import { loadAllAddons } from "./addons-loader";

// Stand-in for the runtime context's "first load settled" flag and its
// navigation-update channel.
const runtime = vi.hoisted(() => {
  const listeners = new Set<() => void>();
  let settled = false;
  return {
    reset: () => {
      settled = false;
    },
    isInitialAddonLoadSettled: () => settled,
    markInitialAddonLoadSettled: vi.fn(() => {
      settled = true;
      listeners.forEach((listener) => listener());
    }),
    subscribeToNavigationUpdates: (callback: () => void) => {
      listeners.add(callback);
      return () => listeners.delete(callback);
    },
  };
});

const core = vi.hoisted(() => ({
  loadInstalledAddons: vi.fn<() => Promise<void>>(),
}));

vi.mock("./addons-runtime-context", () => runtime);
vi.mock("@/addons/addons-runtime-context", () => runtime);
vi.mock("@/addons/addons-core", () => ({
  loadInstalledAddons: core.loadInstalledAddons,
  unloadAllAddons: vi.fn(),
}));
vi.mock("@/adapters", () => ({
  logger: { info: vi.fn(), warn: vi.fn(), error: vi.fn() },
}));
vi.mock("./iframe/addon-iframe-route", () => ({
  AddonRouteSkeleton: () => <div>addon-skeleton</div>,
}));
vi.mock("@/pages/not-found", () => ({
  default: () => <div>not-found-page</div>,
}));

function renderAt(path: string, addonRoutePath?: string) {
  return render(
    <MemoryRouter initialEntries={[path]}>
      <Routes>
        {addonRoutePath ? <Route path={addonRoutePath} element={<div>addon-page</div>} /> : null}
        <Route path="addon/*" element={<AddonRouteFallback />} />
        <Route path="addons/*" element={<AddonRouteFallback />} />
        <Route path="*" element={<div>catch-all</div>} />
      </Routes>
    </MemoryRouter>,
  );
}

describe("AddonRouteFallback", () => {
  beforeEach(() => {
    runtime.reset();
    runtime.markInitialAddonLoadSettled.mockClear();
    core.loadInstalledAddons.mockReset();
  });

  it.each(["/addons/equity", "/addon/equity/awards"])(
    "shows the loading skeleton for %s until the first load settles",
    (path) => {
      renderAt(path);

      expect(screen.getByText("addon-skeleton")).toBeTruthy();
      expect(screen.queryByText("not-found-page")).toBeNull();

      act(() => runtime.markInitialAddonLoadSettled());

      expect(screen.queryByText("addon-skeleton")).toBeNull();
      expect(screen.getByText("not-found-page")).toBeTruthy();
    },
  );

  it("lets a registered add-on route win over the fallback", () => {
    renderAt("/addons/equity", "addons/equity");

    expect(screen.getByText("addon-page")).toBeTruthy();
    expect(screen.queryByText("addon-skeleton")).toBeNull();
  });

  it("settles after a successful load", async () => {
    core.loadInstalledAddons.mockResolvedValue(undefined);

    await loadAllAddons();

    expect(runtime.markInitialAddonLoadSettled).toHaveBeenCalledTimes(1);
  });

  it("settles after a failed load, so the path ends in a 404", async () => {
    core.loadInstalledAddons.mockRejectedValue(new Error("boom"));
    renderAt("/addons/equity");
    expect(screen.getByText("addon-skeleton")).toBeTruthy();

    await act(() => loadAllAddons());

    expect(runtime.markInitialAddonLoadSettled).toHaveBeenCalledTimes(1);
    expect(screen.getByText("not-found-page")).toBeTruthy();
  });
});
