// Institution Commands
import type { Institution } from "@/lib/types";

import { invoke } from "./platform";

export async function getInstitutions(): Promise<Institution[]> {
  return invoke<Institution[]>("get_institutions");
}

/** Creates an institution of the user's own (synced), or returns the one with that name. */
export async function createInstitution(name: string): Promise<Institution> {
  return invoke<Institution>("create_institution", { name });
}
