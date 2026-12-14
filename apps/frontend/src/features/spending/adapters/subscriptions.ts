import { invoke, logger } from "#platform";
import type {
  NewSubscription,
  Subscription,
  SubscriptionsOverview,
  UpdateSubscription,
} from "../types/subscription";

export const getSubscriptions = async (): Promise<SubscriptionsOverview> => {
  try {
    return await invoke<SubscriptionsOverview>("get_subscriptions");
  } catch (e) {
    logger.error("Error fetching subscriptions.");
    throw e;
  }
};

export const decideSubscription = async (decision: NewSubscription): Promise<Subscription> => {
  try {
    return await invoke<Subscription>("decide_subscription", { decision });
  } catch (e) {
    logger.error("Error saving subscription.");
    throw e;
  }
};

export const updateSubscription = async (
  id: string,
  patch: UpdateSubscription,
): Promise<Subscription> => {
  try {
    return await invoke<Subscription>("update_subscription", { id, patch });
  } catch (e) {
    logger.error("Error updating subscription.");
    throw e;
  }
};

/** Deletes the duplicates of a subscription. Returns the ID of the one kept. */
export const mergeSubscriptionDuplicates = async (id: string): Promise<string> => {
  try {
    return await invoke<string>("merge_subscription_duplicates", { id });
  } catch (e) {
    logger.error("Error merging subscriptions.");
    throw e;
  }
};
