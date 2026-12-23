// @vitest-environment jsdom
import { act, renderHook, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import type { EntityImage, EntityImageSummary } from "@/lib/types";
import {
  EntityImageRegistry,
  useAccountImage,
  useAssetLogoOverride,
  useEntityImage,
  type EntityImageSlot,
} from "./entity-image-registry";

vi.mock("@/adapters", () => ({ getEntityImage: vi.fn() }));

/** An asset logo's index entry. */
function summary({
  assetId,
  ...overrides
}: Partial<EntityImageSummary> & { assetId: string }): EntityImageSummary {
  return {
    entityType: "asset",
    entityId: assetId,
    role: "logo",
    displayCode: null,
    sha256: `sha-${assetId}`,
    updatedAt: "2026-09-02T00:00:00Z",
    ...overrides,
  };
}

function logo(assetId: string, sha256 = `sha-${assetId}`): EntityImage {
  return {
    id: `asset:${assetId}:logo`,
    entityType: "asset",
    entityId: assetId,
    role: "logo",
    mimeType: "image/png",
    dataBase64: `bytes-${assetId}`,
    sha256,
    width: 256,
    height: 256,
    createdAt: "2026-09-02T00:00:00Z",
    updatedAt: "2026-09-02T00:00:00Z",
  };
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((r) => {
    resolve = r;
  });
  return { promise, resolve };
}

describe("EntityImageRegistry", () => {
  it("treats asset ids as authoritative and ignores ambiguous symbols", () => {
    const registry = new EntityImageRegistry(vi.fn());
    registry.setIndex([
      summary({ assetId: "a1", displayCode: "AAPL" }),
      summary({ assetId: "d1", displayCode: "DUP" }),
      summary({ assetId: "d2", displayCode: "dup" }),
    ]);

    expect(registry.resolve({ assetId: "a1" })?.sha256).toBe("sha-a1");
    expect(registry.resolve({ symbol: "aapl" })?.entityId).toBe("a1");
    expect(registry.resolve({ assetId: "missing", symbol: "AAPL" })).toBeUndefined();
    expect(registry.resolve({ assetId: "a1", symbol: "DUP" })?.entityId).toBe("a1");
    expect(registry.resolve({ symbol: "DUP" })).toBeUndefined();
    expect(registry.resolve({ assetId: "d2" })?.entityId).toBe("d2");
  });

  it("does not fall back to the base symbol for overrides", () => {
    const registry = new EntityImageRegistry(vi.fn());
    registry.setIndex([summary({ assetId: "a1", displayCode: "SHOP" })]);

    expect(registry.resolve({ symbol: "SHOP.TO" })).toBeUndefined();
    expect(registry.resolve({ symbol: "SHOP" })).toBeDefined();
  });

  it("fetches bytes once per hash even under concurrency", async () => {
    const pending = deferred<EntityImage | null>();
    const fetchLogo = vi.fn().mockReturnValue(pending.promise);
    const registry = new EntityImageRegistry(fetchLogo);
    registry.setIndex([summary({ assetId: "a1" })]);
    const ref = registry.resolve({ assetId: "a1" })!;

    const first = registry.ensureLoaded(ref);
    const second = registry.ensureLoaded(ref);
    expect(fetchLogo).toHaveBeenCalledTimes(1);
    expect(fetchLogo).toHaveBeenCalledWith(
      expect.objectContaining({ entityType: "asset", entityId: "a1", role: "logo" }),
    );

    pending.resolve(logo("a1"));
    await expect(first).resolves.toBe("data:image/png;base64,bytes-a1");
    await expect(second).resolves.toBe("data:image/png;base64,bytes-a1");
    expect(registry.getDataUri("sha-a1")).toBe("data:image/png;base64,bytes-a1");

    await registry.ensureLoaded(ref);
    expect(fetchLogo).toHaveBeenCalledTimes(1);
  });

  it("swallows fetch errors and allows a retry", async () => {
    const fetchLogo = vi
      .fn()
      .mockRejectedValueOnce(new Error("boom"))
      .mockResolvedValue(logo("a1"));
    const registry = new EntityImageRegistry(fetchLogo);
    registry.setIndex([summary({ assetId: "a1" })]);
    const ref = registry.resolve({ assetId: "a1" })!;

    await expect(registry.ensureLoaded(ref)).resolves.toBeUndefined();
    await expect(registry.ensureLoaded(ref)).resolves.toBe("data:image/png;base64,bytes-a1");
  });

  it("primes bytes without fetching and notifies subscribers", () => {
    const fetchLogo = vi.fn();
    const registry = new EntityImageRegistry(fetchLogo);
    const listener = vi.fn();
    registry.subscribe(listener);
    registry.setIndex([summary({ assetId: "a1" })]);
    const before = registry.getSnapshot();

    registry.prime("sha-a1", "data:image/png;base64,primed");

    expect(registry.getDataUri("sha-a1")).toBe("data:image/png;base64,primed");
    expect(registry.getSnapshot()).toBeGreaterThan(before);
    expect(listener).toHaveBeenCalledTimes(2);
    expect(fetchLogo).not.toHaveBeenCalled();
  });

  it("tells subscribers once about images that load together", async () => {
    vi.useFakeTimers();
    try {
      const fetchLogo = vi.fn((slot: EntityImageSlot) => Promise.resolve(logo(slot.entityId)));
      const registry = new EntityImageRegistry(fetchLogo);
      const ids = Array.from({ length: 30 }, (_, i) => `a${i}`);
      registry.setIndex(ids.map((assetId) => summary({ assetId })));
      const listener = vi.fn();
      registry.subscribe(listener);

      await Promise.all(ids.map((assetId) => registry.load({ assetId })));
      vi.runAllTimers();

      expect(listener).toHaveBeenCalledTimes(1);
      expect(registry.getDataUri("sha-a29")).toBe("data:image/png;base64,bytes-a29");

      // A later one is not missed.
      registry.setIndex([summary({ assetId: "late" })]);
      listener.mockClear();
      await registry.load({ assetId: "late" });
      vi.runAllTimers();
      expect(listener).toHaveBeenCalledTimes(1);
    } finally {
      vi.useRealTimers();
    }
  });

  it("prunes cached bytes that are no longer referenced by the index", () => {
    const registry = new EntityImageRegistry(vi.fn());
    registry.setIndex([summary({ assetId: "a1", sha256: "sha-old" })]);
    registry.prime("sha-old", "data:image/png;base64,old");
    registry.prime("sha-new", "data:image/png;base64,new");

    registry.setIndex([summary({ assetId: "a1", sha256: "sha-new" })]);

    expect(registry.getDataUri("sha-old")).toBeUndefined();
    expect(registry.getDataUri("sha-new")).toBe("data:image/png;base64,new");

    registry.setIndex([]);
    expect(registry.getDataUri("sha-new")).toBeUndefined();
  });

  it("skips notifications when the index is unchanged", () => {
    const registry = new EntityImageRegistry(vi.fn());
    const listener = vi.fn();
    registry.subscribe(listener);

    registry.setIndex([summary({ assetId: "a1" })]);
    registry.setIndex([summary({ assetId: "a1" })]);

    expect(listener).toHaveBeenCalledTimes(1);
  });

  it("applies a refetched index whose display code or timestamp changed", () => {
    const registry = new EntityImageRegistry(vi.fn());
    registry.setIndex([summary({ assetId: "a1", displayCode: "OLD" })]);

    registry.setIndex([summary({ assetId: "a1", displayCode: "NEW" })]);
    expect(registry.resolve({ symbol: "OLD" })).toBeUndefined();
    expect(registry.resolve({ symbol: "NEW" })?.entityId).toBe("a1");

    registry.setIndex([
      summary({ assetId: "a1", displayCode: "NEW", updatedAt: "2026-09-03T00:00:00Z" }),
    ]);
    expect(registry.resolve({ assetId: "a1" })?.updatedAt).toBe("2026-09-03T00:00:00Z");
  });

  it("load resolves then fetches for the bridge", async () => {
    const registry = new EntityImageRegistry(vi.fn().mockResolvedValue(logo("a1")));
    registry.setIndex([summary({ assetId: "a1", displayCode: "AAPL" })]);

    await expect(registry.load({ symbol: "AAPL" })).resolves.toBe("data:image/png;base64,bytes-a1");
    await expect(registry.load({ symbol: "MSFT" })).resolves.toBeUndefined();
  });

  it("reset clears index, bytes and in-flight requests", () => {
    const pending = deferred<EntityImage | null>();
    const fetchLogo = vi.fn().mockReturnValueOnce(pending.promise).mockResolvedValue(logo("a1"));
    const registry = new EntityImageRegistry(fetchLogo);
    registry.setIndex([summary({ assetId: "a1", displayCode: "AAPL" })]);
    const ref = registry.resolve({ assetId: "a1" })!;
    void registry.ensureLoaded(ref);

    registry.reset();

    expect(registry.resolve({ assetId: "a1" })).toBeUndefined();
    expect(registry.resolve({ symbol: "AAPL" })).toBeUndefined();
    expect(registry.getDataUri("sha-a1")).toBeUndefined();

    registry.setIndex([summary({ assetId: "a1" })]);
    void registry.ensureLoaded(registry.resolve({ assetId: "a1" })!);
    expect(fetchLogo).toHaveBeenCalledTimes(2);
    pending.resolve(null);
  });
});

describe("useAssetLogoOverride", () => {
  it("returns nothing with an empty registry and no provider", () => {
    const registry = new EntityImageRegistry(vi.fn());
    const { result } = renderHook(() => useAssetLogoOverride({ symbol: "AAPL" }, registry));

    expect(result.current).toEqual({});
  });

  it("kicks off one load and re-renders when the bytes arrive", async () => {
    const pending = deferred<EntityImage | null>();
    const fetchLogo = vi.fn().mockReturnValue(pending.promise);
    const registry = new EntityImageRegistry(fetchLogo);
    registry.setIndex([summary({ assetId: "a1", displayCode: "AAPL" })]);

    const { result } = renderHook(() =>
      useAssetLogoOverride({ assetId: "a1", symbol: "AAPL" }, registry),
    );

    expect(result.current.ref?.entityId).toBe("a1");
    expect(result.current.dataUri).toBeUndefined();
    expect(fetchLogo).toHaveBeenCalledTimes(1);

    pending.resolve(logo("a1"));

    await waitFor(() => expect(result.current.dataUri).toBe("data:image/png;base64,bytes-a1"));
    expect(fetchLogo).toHaveBeenCalledTimes(1);
  });

  it("does not re-render when an unrelated logo is primed", () => {
    const registry = new EntityImageRegistry(vi.fn().mockResolvedValue(null));
    registry.setIndex([summary({ assetId: "a1", displayCode: "AAPL" })]);
    let renders = 0;
    renderHook(() => {
      renders += 1;
      return useAssetLogoOverride({ assetId: "a1" }, registry);
    });
    const before = renders;

    act(() => registry.prime("sha-other", "data:image/png;base64,other"));
    expect(renders).toBe(before);

    act(() => registry.prime("sha-a1", "data:image/png;base64,mine"));
    expect(renders).toBe(before + 1);
  });
});

describe("entity image slots", () => {
  const cover: EntityImageSummary = {
    entityType: "goal",
    entityId: "g1",
    role: "cover",
    displayCode: null,
    sha256: "sha-cover-1",
    updatedAt: "2026-11-29T00:00:00Z",
  };

  it("keeps each owner type apart and indexes display codes of asset logos only", () => {
    const registry = new EntityImageRegistry(vi.fn());
    registry.setIndex([
      summary({ assetId: "x1", displayCode: "AAPL" }),
      { ...cover, entityType: "account", entityId: "x1", role: "logo", sha256: "sha-acc" },
      { ...cover, entityType: "platform", entityId: "IBKR", role: "logo", displayCode: "MSFT" },
    ]);

    expect(registry.resolve({ assetId: "x1" })?.sha256).toBe("sha-x1");
    expect(
      registry.resolveSlot({ entityType: "account", entityId: "x1", role: "logo" })?.sha256,
    ).toBe("sha-acc");
    expect(registry.resolveSlot({ entityType: "goal", entityId: "x1", role: "cover" })).toBe(
      undefined,
    );
    expect(registry.resolve({ symbol: "AAPL" })?.entityId).toBe("x1");
    expect(registry.resolve({ symbol: "MSFT" })).toBeUndefined();
  });

  it("fetches a slot's bytes with its type, id and role", async () => {
    const fetchImage = vi.fn().mockResolvedValue({
      ...logo("g1", "sha-cover-1"),
      entityType: "goal",
      role: "cover",
      mimeType: "image/jpeg",
    });
    const registry = new EntityImageRegistry(fetchImage);
    registry.setIndex([cover]);

    const { result } = renderHook(() =>
      useEntityImage({ entityType: "goal", entityId: "g1", role: "cover" }, registry),
    );

    await waitFor(() => expect(result.current.dataUri).toBe("data:image/jpeg;base64,bytes-g1"));
    expect(fetchImage).toHaveBeenCalledWith(
      expect.objectContaining({ entityType: "goal", entityId: "g1", role: "cover" }),
    );
  });

  it("never gives one owner's newer image to another owner of the old hash", async () => {
    const platform = { entityType: "platform", entityId: "BANK", role: "logo" } as const;
    const fetchImage = vi.fn((slot: EntityImageSlot) =>
      Promise.resolve(
        slot.entityType === "platform"
          ? { ...logo("BANK", "sha-replaced"), entityType: "platform" as const }
          : logo("a1", "sha-shared"),
      ),
    );
    const registry = new EntityImageRegistry(fetchImage);
    // The bank's logo was replaced, but the index still names the shared hash.
    registry.setIndex([
      summary({ assetId: "a1", displayCode: "AAPL", sha256: "sha-shared" }),
      { ...cover, ...platform, sha256: "sha-shared" },
    ]);

    const [bank, asset] = await Promise.all([
      registry.ensureLoaded(registry.resolveSlot(platform)!),
      registry.load({ symbol: "AAPL" }),
    ]);

    expect(bank).toBeUndefined();
    expect(asset).toBe("data:image/png;base64,bytes-a1");
    expect(registry.getDataUri("sha-shared")).toBe("data:image/png;base64,bytes-a1");
    expect(registry.getDataUri("sha-replaced")).toBe("data:image/png;base64,bytes-BANK");
  });

  it("loads an institution's logo only for an account without its own", async () => {
    const fetchImage = vi.fn((slot: EntityImageSlot) =>
      Promise.resolve({ ...logo(slot.entityId), entityType: slot.entityType }),
    );
    const registry = new EntityImageRegistry(fetchImage);
    registry.setIndex([
      { ...cover, entityType: "account", entityId: "acc", role: "logo", sha256: "sha-acc" },
      { ...cover, entityType: "platform", entityId: "BANK", role: "logo", sha256: "sha-BANK" },
    ]);
    const load = async (accountId: string) => {
      const { result } = renderHook(() => useAccountImage(accountId, "BANK", registry).dataUri);
      await waitFor(() => expect(result.current).toBeDefined());
      return result.current;
    };

    expect(await load("acc")).toBe("data:image/png;base64,bytes-acc");
    expect(fetchImage.mock.calls.map(([slot]) => slot.entityType)).toEqual(["account"]);
    expect(await load("other")).toBe("data:image/png;base64,bytes-BANK");
  });

  it("returns nothing for a slot without an owner id", () => {
    const registry = new EntityImageRegistry(vi.fn());
    registry.setIndex([cover]);
    const { result } = renderHook(() =>
      useEntityImage({ entityType: "goal", entityId: null, role: "cover" }, registry),
    );
    expect(result.current).toEqual({});
  });

  it("follows a refetched index after a remote edit or delete", () => {
    const registry = new EntityImageRegistry(vi.fn().mockResolvedValue(null));
    registry.setIndex([cover]);
    registry.prime("sha-cover-1", "data:image/jpeg;base64,first");
    const { result } = renderHook(() =>
      useEntityImage({ entityType: "goal", entityId: "g1", role: "cover" }, registry),
    );
    expect(result.current.dataUri).toBe("data:image/jpeg;base64,first");

    // Another device replaced the cover: the refetched index names a new hash.
    act(() => registry.setIndex([{ ...cover, sha256: "sha-cover-2" }]));
    expect(result.current.ref?.sha256).toBe("sha-cover-2");
    expect(result.current.dataUri).toBeUndefined();
    expect(registry.getDataUri("sha-cover-1")).toBeUndefined();

    // Another device removed it, or deleted the goal.
    act(() => registry.setIndex([]));
    expect(result.current).toEqual({});
  });
});
