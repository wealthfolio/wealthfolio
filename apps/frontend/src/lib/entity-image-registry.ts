import { useEffect, useSyncExternalStore } from "react";

import { getEntityImage } from "@/adapters";
import type {
  EntityImage,
  EntityImageRole,
  EntityImageSummary,
  EntityImageType,
} from "@/lib/types";

/**
 * In-memory index of uploaded images (asset, platform, account and payee logos,
 * goal covers), shared by every avatar, cover and the addon sandbox bridge.
 *
 * Deliberately not react-query: avatars render in tests without a
 * `QueryClientProvider`, 20-50 of them per table must not each own a query,
 * and the bridge is plain TypeScript. `EntityImageRegistrySync` feeds the
 * index from react-query once at app start (and after invalidations, which
 * include the refresh after a sync applies remote edits); image bytes are
 * fetched lazily when an image is first needed, and cached by content hash.
 */

export interface EntityImageSlot {
  entityType: EntityImageType;
  entityId: string;
  role: EntityImageRole;
}

export interface EntityImageRef extends EntityImageSlot {
  /** The asset's display code, for the symbol index; assets only. */
  displayCode: string | null;
  sha256: string;
  updatedAt: string;
}

export interface AssetLogoLookup {
  assetId?: string | null;
  symbol?: string | null;
}

type Listener = () => void;
type ImageFetcher = (slot: EntityImageSlot) => Promise<EntityImage | null>;

const toDataUri = (image: EntityImage) => `data:${image.mimeType};base64,${image.dataBase64}`;
const slotKey = ({ entityType, entityId, role }: EntityImageSlot) =>
  `${entityType}\u0000${entityId}\u0000${role}`;

export const entityImageDataUri = toDataUri;

/** Images that load within this time of each other are shown together. */
const LOADED_BATCH_MS = 16;

export class EntityImageRegistry {
  private bySlot = new Map<string, EntityImageRef>();
  /** Asset logos by display code, only for codes owned by exactly one asset. */
  private bySymbol = new Map<string, EntityImageRef>();
  private dataBySha = new Map<string, string>();
  private inFlight = new Map<string, Promise<string | undefined>>();
  private listeners = new Set<Listener>();
  private loadedTimer: ReturnType<typeof setTimeout> | undefined;
  private version = 0;
  private indexSignature = "";

  // Lazy default so partially mocked `@/adapters` modules in tests never touch `getEntityImage`.
  constructor(
    private readonly fetchImage: ImageFetcher = (slot) =>
      getEntityImage(slot.entityType, slot.entityId, slot.role),
  ) {}

  /** Replace the index. */
  setIndex(summaries: readonly EntityImageSummary[]): void {
    const signature = summaries
      .map((s) => `${slotKey(s)}:${s.sha256}:${s.displayCode ?? ""}:${s.updatedAt}`)
      .join("|");
    if (signature === this.indexSignature) return;
    this.indexSignature = signature;

    this.bySlot = new Map();
    const symbolCounts = new Map<string, number>();
    for (const summary of summaries) {
      const ref: EntityImageRef = {
        entityType: summary.entityType,
        entityId: summary.entityId,
        role: summary.role,
        displayCode: summary.displayCode,
        sha256: summary.sha256,
        updatedAt: summary.updatedAt,
      };
      this.bySlot.set(slotKey(ref), ref);
      const code = isAssetLogo(ref) ? ref.displayCode?.trim().toUpperCase() : undefined;
      if (code) symbolCounts.set(code, (symbolCounts.get(code) ?? 0) + 1);
    }

    this.bySymbol = new Map();
    for (const ref of this.bySlot.values()) {
      const code = isAssetLogo(ref) ? ref.displayCode?.trim().toUpperCase() : undefined;
      if (code && symbolCounts.get(code) === 1) this.bySymbol.set(code, ref);
    }

    const activeHashes = new Set(summaries.map((summary) => summary.sha256));
    for (const sha256 of this.dataBySha.keys()) {
      if (!activeHashes.has(sha256)) this.dataBySha.delete(sha256);
    }

    this.notify();
  }

  resolveSlot(slot: EntityImageSlot): EntityImageRef | undefined {
    return slot.entityId ? this.bySlot.get(slotKey(slot)) : undefined;
  }

  /** Asset logos: asset ids are authoritative; the symbol is only for callers without an id. */
  resolve({ assetId, symbol }: AssetLogoLookup): EntityImageRef | undefined {
    if (assetId) return this.resolveSlot({ entityType: "asset", entityId: assetId, role: "logo" });
    const code = symbol?.trim().toUpperCase();
    return code ? this.bySymbol.get(code) : undefined;
  }

  getDataUri(sha256: string): string | undefined {
    return this.dataBySha.get(sha256);
  }

  /** Fetch a ref's bytes unless its hash is cached; concurrent callers for the same slot share the request. */
  ensureLoaded(ref: EntityImageRef): Promise<string | undefined> {
    const cached = this.dataBySha.get(ref.sha256);
    if (cached) return Promise.resolve(cached);

    const key = `${slotKey(ref)}\u0000${ref.sha256}`;
    const pending = this.inFlight.get(key);
    if (pending) return pending;

    // Executor form: the fetcher runs synchronously (dedupe stays observable) and a sync throw rejects.
    const request = new Promise<EntityImage | null>((resolve) => resolve(this.fetchImage(ref)))
      .then((image) => {
        if (!image) return undefined;
        const dataUri = toDataUri(image);
        this.dataBySha.set(image.sha256, dataUri);
        this.notifyLoaded();
        // The slot changed since the index was read. Another owner may still
        // use the old hash, so only the new one gets these bytes.
        return image.sha256 === ref.sha256 ? dataUri : undefined;
      })
      .catch(() => undefined)
      .finally(() => {
        this.inFlight.delete(key);
      });
    this.inFlight.set(key, request);
    return request;
  }

  /** Store bytes we already have (e.g. right after an upload). */
  prime(sha256: string, dataUri: string): void {
    if (this.dataBySha.get(sha256) === dataUri) return;
    this.dataBySha.set(sha256, dataUri);
    this.notify();
  }

  /** Non-React entry point (addon bridge): resolve an asset logo and load it. */
  load(lookup: AssetLogoLookup): Promise<string | undefined> {
    const ref = this.resolve(lookup);
    return ref ? this.ensureLoaded(ref) : Promise.resolve(undefined);
  }

  subscribe = (listener: Listener): (() => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };

  getSnapshot = (): number => this.version;

  reset(): void {
    this.bySlot = new Map();
    this.bySymbol = new Map();
    this.dataBySha = new Map();
    this.inFlight = new Map();
    this.indexSignature = "";
    this.notify();
  }

  /**
   * A list's images load a moment apart, and each one shown takes React several
   * commits. One by one, a long list passes React's nested update limit in
   * StrictMode.
   */
  private notifyLoaded() {
    this.loadedTimer ??= setTimeout(() => {
      this.loadedTimer = undefined;
      this.notify();
    }, LOADED_BATCH_MS);
  }

  private notify() {
    this.version += 1;
    for (const listener of this.listeners) listener();
  }
}

function isAssetLogo(ref: EntityImageSlot) {
  return ref.entityType === "asset" && ref.role === "logo";
}

export const entityImageRegistry = new EntityImageRegistry();

export interface EntityImageOverride {
  ref?: EntityImageRef;
  dataUri?: string;
}

/** Subscribe to one resolved ref and load its bytes when first needed. */
function useResolvedImage(
  resolve: () => EntityImageRef | undefined,
  registry: EntityImageRegistry,
): EntityImageOverride {
  // Per-lookup snapshot so a change to an unrelated image does not re-render this one.
  const getSnapshot = () => {
    const r = resolve();
    return r ? `${r.sha256}:${registry.getDataUri(r.sha256) ? 1 : 0}` : "";
  };
  useSyncExternalStore(registry.subscribe, getSnapshot, getSnapshot);

  const ref = resolve();
  const dataUri = ref ? registry.getDataUri(ref.sha256) : undefined;

  useEffect(() => {
    if (ref && !dataUri) void registry.ensureLoaded(ref);
  }, [ref, dataUri, registry]);

  return ref ? { ref, dataUri } : {};
}

/**
 * Synchronous lookup of an uploaded image. Returns nothing while the registry
 * is empty (tests, pre-login) or the slot has no owner id, so it needs no provider.
 */
export function useEntityImage(
  slot: { entityType: EntityImageType; entityId?: string | null; role: EntityImageRole },
  registry: EntityImageRegistry = entityImageRegistry,
): EntityImageOverride {
  const { entityType, entityId, role } = slot;
  return useResolvedImage(
    () => (entityId ? registry.resolveSlot({ entityType, entityId, role }) : undefined),
    registry,
  );
}

/** Synchronous lookup of a custom asset logo, by asset id or, failing that, display code. */
export function useAssetLogoOverride(
  lookup: AssetLogoLookup,
  registry: EntityImageRegistry = entityImageRegistry,
): EntityImageOverride {
  return useResolvedImage(() => registry.resolve(lookup), registry);
}

/**
 * An account's uploaded image: its own logo, or else its platform's. Remote
 * platform logos are not part of it; show one only without a `ref`, which is
 * there before the image has loaded.
 */
export function useAccountImage(
  accountId?: string | null,
  platformId?: string | null,
  registry: EntityImageRegistry = entityImageRegistry,
): EntityImageOverride {
  const account = useEntityImage(
    { entityType: "account", entityId: accountId, role: "logo" },
    registry,
  );
  // Not looked up, so not loaded either, when the account has its own logo.
  const platform = useEntityImage(
    { entityType: "platform", entityId: account.ref ? undefined : platformId, role: "logo" },
    registry,
  );
  return account.ref ? account : platform;
}
