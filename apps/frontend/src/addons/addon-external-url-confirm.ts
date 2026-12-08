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
}

interface PendingConfirmation extends AddonExternalUrlConfirmRequest {
  resolve: (confirmed: boolean) => void;
}

let dialogMounted = false;
let pending: PendingConfirmation | null = null;
let snapshot: AddonExternalUrlConfirmRequest | null = null;
const listeners = new Set<() => void>();

function setPending(next: PendingConfirmation | null) {
  pending = next;
  snapshot = next
    ? {
        addonId: next.addonId,
        addonName: next.addonName,
        host: next.host,
        ...(next.returnsResult && { returnsResult: true }),
      }
    : null;
  for (const listener of listeners) {
    listener();
  }
}

/** Resolves to true when the user agrees to open the page. */
export function requestAddonExternalUrlConfirmation(
  request: AddonExternalUrlConfirmRequest,
): Promise<boolean> {
  if (!dialogMounted) {
    return Promise.reject(new Error("External URLs cannot be confirmed right now"));
  }
  if (pending) {
    return Promise.reject(new Error("Another external URL is already waiting for confirmation"));
  }
  return new Promise<boolean>((resolve) => {
    setPending({ ...request, resolve });
  });
}

export function settleAddonExternalUrlConfirmation(confirmed: boolean) {
  const current = pending;
  if (!current) {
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

export function getAddonExternalUrlConfirmation(): AddonExternalUrlConfirmRequest | null {
  return snapshot;
}
