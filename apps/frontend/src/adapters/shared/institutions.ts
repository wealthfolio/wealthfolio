// Institution Commands
import type { Platform } from "@/lib/types";

import { invoke } from "./platform";

export async function getPlatforms(): Promise<Platform[]> {
  return invoke<Platform[]>("get_platforms");
}

/** Creates an institution of the user's own (synced), or returns the one with that name. */
export async function createPlatform(name: string): Promise<Platform> {
  return invoke<Platform>("create_platform", { name });
}
