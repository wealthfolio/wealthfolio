import { callNative } from "./native-channel";

export function invoke<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  return callNative<T>(command, args);
}

/** Streaming channels are not used by the add-on host; present for type parity. */
export class Channel<T> {
  onmessage: (message: T) => void = () => {};
}
