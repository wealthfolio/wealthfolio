// Asks the user before an addon opens an external page, so an addon cannot
// open the browser on its own, at launch or in a loop. Only one request can
// wait at a time: further calls are refused instead of stacking dialogs.

export interface AddonExternalUrlConfirmRequest {
  addonName: string;
  host: string;
}

interface PendingConfirmation extends AddonExternalUrlConfirmRequest {
  resolve: (confirmed: boolean) => void;
}

let pending: PendingConfirmation | null = null;
let snapshot: AddonExternalUrlConfirmRequest | null = null;
const listeners = new Set<() => void>();

function setPending(next: PendingConfirmation | null) {
  pending = next;
  snapshot = next ? { addonName: next.addonName, host: next.host } : null;
  for (const listener of listeners) {
    listener();
  }
}

/** Resolves to true when the user agrees to open the page. */
export function requestAddonExternalUrlConfirmation(
  request: AddonExternalUrlConfirmRequest,
): Promise<boolean> {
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

export function subscribeAddonExternalUrlConfirmation(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function getAddonExternalUrlConfirmation(): AddonExternalUrlConfirmRequest | null {
  return snapshot;
}
