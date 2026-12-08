import { invoke, logger } from "#platform";
import type { CashActivity } from "../types/cash-activity";
import type {
  AcceptedPayeeSuggestion,
  AppliedPayeeSuggestion,
  ClearedPayee,
  NewPayee,
  Payee,
  PayeeBrand,
  PayeeMatching,
  PayeeSuggestion,
  PayeeSummary,
  PayeeUsage,
  UpdatePayee,
} from "../types/payee";

export const listPayees = async (): Promise<Payee[]> => {
  try {
    return await invoke<Payee[]>("list_payees");
  } catch (e) {
    logger.error("Error listing payees.");
    throw e;
  }
};

export const listPayeeBrands = async (): Promise<PayeeBrand[]> => {
  try {
    return await invoke<PayeeBrand[]>("list_payee_brands");
  } catch (e) {
    logger.error("Error listing payee brands.");
    throw e;
  }
};

/** Returns the payee that already has this name, else creates it. */
export const createPayee = async (newPayee: NewPayee): Promise<PayeeSummary> => {
  try {
    return await invoke<PayeeSummary>("create_payee", { newPayee });
  } catch (e) {
    logger.error("Error creating payee.");
    throw e;
  }
};

export const updatePayee = async (id: string, patch: UpdatePayee): Promise<PayeeSummary> => {
  try {
    return await invoke<PayeeSummary>("update_payee", { id, patch });
  } catch (e) {
    logger.error("Error updating payee.");
    throw e;
  }
};

export const mergePayee = async (id: string, targetId: string): Promise<void> => {
  try {
    await invoke<void>("merge_payee", { id, targetId });
  } catch (e) {
    logger.error("Error merging payee.");
    throw e;
  }
};

export const deletePayee = async (id: string): Promise<void> => {
  try {
    await invoke<void>("delete_payee", { id });
  } catch (e) {
    logger.error("Error deleting payee.");
    throw e;
  }
};

export const getPayeeUsage = async (): Promise<PayeeUsage[]> => {
  try {
    return await invoke<PayeeUsage[]>("get_payee_usage");
  } catch (e) {
    logger.error("Error fetching payee usage.");
    throw e;
  }
};

/** The bank texts that find a payee for new transactions. */
export const getPayeeMatching = async (id: string): Promise<PayeeMatching> => {
  try {
    return await invoke<PayeeMatching>("get_payee_matching", { id });
  } catch (e) {
    logger.error("Error loading payee matching.");
    throw e;
  }
};

/** {@link getPayeeMatching} for several payees, by the ID asked for; one that is gone is left out. */
export const getPayeesMatching = async (ids: string[]): Promise<Record<string, PayeeMatching>> => {
  try {
    return await invoke<Record<string, PayeeMatching>>("get_payees_matching", { ids });
  } catch (e) {
    logger.error("Error loading payee matching.");
    throw e;
  }
};

/** Groups of payees that look like one: a brand or a name they share. */
export const getLookalikePayees = async (): Promise<string[][]> => {
  try {
    return await invoke<string[][]>("get_lookalike_payees");
  } catch (e) {
    logger.error("Error finding look-alike payees.");
    throw e;
  }
};

/** Sets the payee of transactions by hand; null clears it by hand. */
export const setActivityPayees = async (
  activityIds: string[],
  payeeId: string | null,
  // Off when the user chose the category in the same edit, so it stays theirs.
  categorize = true,
): Promise<void> => {
  try {
    await invoke<void>("set_activity_payees", { activityIds, payeeId, categorize });
  } catch (e) {
    logger.error("Error setting activity payees.");
    throw e;
  }
};

/**
 * Sets a payee by hand on the transactions that still have none. Returns how
 * many it set.
 */
export const setUnresolvedPayees = async (
  activityIds: string[],
  payeeId: string,
): Promise<number> => {
  try {
    return await invoke<number>("set_unresolved_payees", { activityIds, payeeId });
  } catch (e) {
    logger.error("Error setting unresolved payees.");
    throw e;
  }
};

/** The transactions similar to this one that have no payee yet, newest first. */
export const listSimilarActivities = async (activityId: string): Promise<CashActivity[]> => {
  try {
    return await invoke<CashActivity[]>("list_similar_activities", { activityId });
  } catch (e) {
    logger.error("Error finding similar transactions.");
    throw e;
  }
};

/** Finds the payees of transactions again instead of the user's choice. */
export const resumeActivityPayees = async (activityIds: string[]): Promise<void> => {
  try {
    await invoke<void>("resume_activity_payees", { activityIds });
  } catch (e) {
    logger.error("Error resuming automatic payees.");
    throw e;
  }
};

/**
 * Puts back the payees the user cleared, each with the source it had, on the
 * transactions still cleared. Returns how many it put back.
 */
export const restoreActivityPayees = async (cleared: ClearedPayee[]): Promise<number> => {
  try {
    return await invoke<number>("restore_activity_payees", { cleared });
  } catch (e) {
    logger.error("Error restoring cleared payees.");
    throw e;
  }
};

/** The payees proposed for transactions without one, by money. */
export const getPayeeSuggestions = async (): Promise<PayeeSuggestion[]> => {
  try {
    return await invoke<PayeeSuggestion[]>("get_payee_suggestions");
  } catch (e) {
    logger.error("Error suggesting payees.");
    throw e;
  }
};

/** Creates the accepted payees and sets them on the transactions without one. */
export const acceptPayeeSuggestions = async (
  accepted: AcceptedPayeeSuggestion[],
): Promise<AppliedPayeeSuggestion[]> => {
  try {
    return await invoke<AppliedPayeeSuggestion[]>("accept_payee_suggestions", { accepted });
  } catch (e) {
    logger.error("Error accepting payee suggestions.");
    throw e;
  }
};

export const undoPayeeSuggestions = async (applied: AppliedPayeeSuggestion[]): Promise<void> => {
  try {
    await invoke<void>("undo_payee_suggestions", { applied });
  } catch (e) {
    logger.error("Error undoing payee suggestions.");
    throw e;
  }
};
