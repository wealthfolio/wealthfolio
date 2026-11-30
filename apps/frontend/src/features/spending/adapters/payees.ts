import { invoke, logger } from "#platform";
import type {
  NewPayee,
  Payee,
  PayeeBrand,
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

/** Sets the payee of transactions by hand; null clears it by hand. */
export const setActivityPayees = async (
  activityIds: string[],
  payeeId: string | null,
): Promise<void> => {
  try {
    await invoke<void>("set_activity_payees", { activityIds, payeeId });
  } catch (e) {
    logger.error("Error setting activity payees.");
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
