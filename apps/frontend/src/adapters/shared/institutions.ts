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

/** Renames an institution of the user's own, for every account linked to it. */
export async function renameInstitution(id: string, name: string): Promise<Institution> {
  return invoke<Institution>("rename_institution", { id, name });
}

/** Deletes an institution of the user's own; its accounts stay, without one. */
export async function deleteInstitution(id: string): Promise<void> {
  return invoke<void>("delete_institution", { id });
}
