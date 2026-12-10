// The one channel from the host page to the app. The app accepts these
// messages only from the host page's own frame, never from an add-on iframe.
interface NativeHandler {
  postMessage(message: unknown): Promise<unknown>;
}

declare global {
  interface Window {
    webkit?: { messageHandlers?: Record<string, NativeHandler | undefined> };
  }
}

function handler(): NativeHandler {
  const found = window.webkit?.messageHandlers?.wealthfolio;
  if (!found) throw new Error("not_implemented");
  return found;
}

/** Runs a host command in the app. Rejects with the same error shapes Tauri does. */
export async function callNative<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  // The reply is JSON text so numbers and nulls survive the WebKit bridge unchanged.
  const reply = (await handler().postMessage({ kind: "invoke", command, args: args ?? {} })) as
    | string
    | null;
  const parsed = reply == null || reply === "" ? null : JSON.parse(reply);
  if (parsed && typeof parsed === "object" && "error" in parsed && !("ok" in parsed)) {
    throw parsed.error;
  }
  return (parsed as { ok: T }).ok;
}

/** Fire-and-forget notices for the app: toasts, navigation, add-on pages. */
export function notifyNative(kind: string, payload: Record<string, unknown> = {}) {
  window.webkit?.messageHandlers?.wealthfolio?.postMessage({ kind, ...payload }).catch(() => {});
}
