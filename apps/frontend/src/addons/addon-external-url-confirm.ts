// Asks the user before an addon opens an external page, so an addon cannot
// open the browser on its own, at launch or in a loop. Only one request can
// wait at a time: further calls are refused instead of stacking dialogs.
// Requests are also refused while the dialog is unmounted, as behind the
// profile screens, so none can wait unseen and appear once the user returns.

export interface AddonExternalUrlConfirmRequest {
  addonId: string;
  addonName: string;
  host: string;
  /** Set for `startRedirectFlow`: the dialog says the result comes back to the addon. */
  returnsResult?: boolean;
  /**
   * Work that must finish before the page may open, such as registering a
   * sign-in redirect with the server. The confirm button stays disabled until
   * it settles, so the page still opens straight from the user's click, which
   * popup blockers require. If it rejects, the request rejects with its error.
   */
  ready?: Promise<unknown>;
}

/** What the dialog shows: `preparing` while `ready` has not settled. */
export interface AddonExternalUrlConfirmSnapshot {
  addonId: string;
  addonName: string;
  host: string;
  returnsResult?: boolean;
  preparing?: boolean;
}

interface PendingConfirmation extends AddonExternalUrlConfirmRequest {
  resolve: (confirmed: boolean) => void;
  reject: (error: Error) => void;
  preparing: boolean;
}

let dialogMounted = false;
let pending: PendingConfirmation | null = null;
let snapshot: AddonExternalUrlConfirmSnapshot | null = null;
const listeners = new Set<() => void>();

function setPending(next: PendingConfirmation | null) {
  pending = next;
  snapshot = next
    ? {
        addonId: next.addonId,
        addonName: next.addonName,
        host: next.host,
        ...(next.returnsResult && { returnsResult: true }),
        ...(next.preparing && { preparing: true }),
      }
    : null;
  for (const listener of listeners) {
    listener();
  }
}

/**
 * Throws the error a request made now would reject with, so a caller can
 * check before starting the work its `ready` stands for.
 */
export function assertAddonExternalUrlConfirmationAvailable() {
  if (!dialogMounted) {
    throw new Error("External URLs cannot be confirmed right now");
  }
  if (pending) {
    throw new Error("Another external URL is already waiting for confirmation");
  }
}

/** Resolves to true when the user agrees to open the page. */
export function requestAddonExternalUrlConfirmation(
  request: AddonExternalUrlConfirmRequest,
): Promise<boolean> {
  return new Promise<boolean>((resolve, reject) => {
    // Throwing here rejects the request.
    assertAddonExternalUrlConfirmationAvailable();
    const current: PendingConfirmation = {
      ...request,
      resolve,
      reject,
      preparing: !!request.ready,
    };
    setPending(current);
    request.ready?.then(
      () => {
        if (pending === current) {
          current.preparing = false;
          setPending(current);
        }
      },
      (error: unknown) => {
        if (pending === current) {
          setPending(null);
          reject(error instanceof Error ? error : new Error("The page cannot be opened right now"));
        }
      },
    );
  });
}

export function settleAddonExternalUrlConfirmation(confirmed: boolean) {
  const current = pending;
  if (!current || (confirmed && current.preparing)) {
    return;
  }
  setPending(null);
  current.resolve(confirmed);
}

/** Declines the pending request when it belongs to an addon that stopped. */
export function cancelAddonExternalUrlConfirmation(addonId: string) {
  if (pending?.addonId === addonId) {
    settleAddonExternalUrlConfirmation(false);
  }
}

/**
 * Lets requests through while the dialog is mounted. The returned cleanup
 * refuses new requests again and declines the one left waiting.
 */
export function mountAddonExternalUrlConfirmationDialog(): () => void {
  dialogMounted = true;
  return () => {
    dialogMounted = false;
    settleAddonExternalUrlConfirmation(false);
  };
}

export function subscribeAddonExternalUrlConfirmation(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function getAddonExternalUrlConfirmation(): AddonExternalUrlConfirmSnapshot | null {
  return snapshot;
}
