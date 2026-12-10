// Backend events reach the host page through window.wfHost.emit (see main.ts),
// called by the app when the native side changes data.
export type UnlistenFn = () => void;
export interface Event<T> {
  event: string;
  id: number;
  payload: T;
}
export type EventCallback<T> = (event: Event<T>) => void;

const listeners = new Map<string, Set<EventCallback<unknown>>>();
let nextId = 1;

export async function listen<T>(event: string, handler: EventCallback<T>): Promise<UnlistenFn> {
  const set = listeners.get(event) ?? new Set();
  set.add(handler as EventCallback<unknown>);
  listeners.set(event, set);
  return () => set.delete(handler as EventCallback<unknown>);
}

export function emitFromNative(event: string, payload: unknown) {
  for (const handler of listeners.get(event) ?? []) handler({ event, id: nextId++, payload });
}
