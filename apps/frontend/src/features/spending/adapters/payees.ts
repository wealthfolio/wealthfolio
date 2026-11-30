import { invoke, logger } from "#platform";
import type { NewPayee, Payee, PayeeBrand, PayeeSummary, UpdatePayee } from "../types/payee";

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
