// Goal Commands
import type {
  Goal,
  GoalUpdate,
  GoalFundingRule,
  GoalFundingRuleInput,
  ApplyRetirementProposal,
  GoalPlan,
  NewGoal,
  PairedMarketPath,
  PairedMarketRisk,
  RetirementComparison,
  RetirementOverview,
  RetirementProposal,
  SaveGoalPlan,
  SaveUpOverviewDTO,
  SaveUpPreviewInputDTO,
} from "@/lib/types";

import { invoke, logger } from "./platform";

export const getGoals = async (): Promise<Goal[]> => {
  try {
    return await invoke<Goal[]>("get_goals");
  } catch (error) {
    logger.error("Error fetching goals.");
    throw error;
  }
};

export const getGoal = async (goalId: string): Promise<Goal> => {
  try {
    return await invoke<Goal>("get_goal", { goalId });
  } catch (error) {
    logger.error("Error fetching goal.");
    throw error;
  }
};

export const createGoal = async (goal: NewGoal): Promise<Goal> => {
  try {
    return await invoke<Goal>("create_goal", { goal });
  } catch (error) {
    logger.error("Error creating goal.");
    throw error;
  }
};

export const updateGoal = async (goal: GoalUpdate): Promise<Goal> => {
  try {
    return await invoke<Goal>("update_goal", { goal });
  } catch (error) {
    logger.error("Error updating goal.");
    throw error;
  }
};

export const deleteGoal = async (goalId: string): Promise<void> => {
  try {
    await invoke<void>("delete_goal", { goalId });
  } catch (error) {
    logger.error("Error deleting goal.");
    throw error;
  }
};

export const getGoalFunding = async (goalId: string): Promise<GoalFundingRule[]> => {
  try {
    return await invoke<GoalFundingRule[]>("get_goal_funding", { goalId });
  } catch (error) {
    logger.error("Error fetching goal funding.");
    throw error;
  }
};

export const saveGoalFunding = async (
  goalId: string,
  rules: GoalFundingRuleInput[],
): Promise<GoalFundingRule[]> => {
  try {
    return await invoke<GoalFundingRule[]>("save_goal_funding", { goalId, rules });
  } catch (error) {
    logger.error("Error saving goal funding.");
    throw error;
  }
};

export const getGoalPlan = async (goalId: string): Promise<GoalPlan | null> => {
  try {
    return await invoke<GoalPlan | null>("get_goal_plan", { goalId });
  } catch (error) {
    logger.error("Error fetching goal plan.");
    throw error;
  }
};

export const saveGoalPlan = async (plan: SaveGoalPlan): Promise<GoalPlan> => {
  try {
    return await invoke<GoalPlan>("save_goal_plan", { plan });
  } catch (error) {
    logger.error("Error saving goal plan.");
    throw error;
  }
};

export const deleteGoalPlan = async (goalId: string): Promise<void> => {
  try {
    await invoke<void>("delete_goal_plan", { goalId });
  } catch (error) {
    logger.error("Error deleting goal plan.");
    throw error;
  }
};

export const refreshAllGoalSummaries = async (): Promise<Goal[]> => {
  try {
    return await invoke<Goal[]>("refresh_all_goal_summaries");
  } catch (error) {
    logger.error("Error refreshing all goal summaries.");
    throw error;
  }
};

export const refreshGoalSummary = async (goalId: string): Promise<Goal> => {
  try {
    return await invoke<Goal>("refresh_goal_summary", { goalId });
  } catch (error) {
    logger.error("Error refreshing goal summary.");
    throw error;
  }
};

export const getRetirementOverview = async (goalId: string): Promise<RetirementOverview> => {
  try {
    return await invoke<RetirementOverview>("get_retirement_overview", { goalId });
  } catch (error) {
    logger.error("Error fetching retirement overview.");
    throw error;
  }
};

/**
 * The saved retirement plan beside the same plan with `proposal`'s changes, both worked
 * out by the backend from one plan revision and one set of account values. Saves nothing.
 */
export const compareRetirementProposal = async (
  goalId: string,
  proposal: RetirementProposal,
): Promise<RetirementComparison> => {
  try {
    return await invoke<RetirementComparison>("compare_retirement_proposal", {
      goalId,
      proposal,
    });
  } catch (error) {
    logger.error("Error comparing a retirement proposal.");
    throw error;
  }
};

/**
 * Saves a reviewed proposal into the plan. Rejects with `GOAL_PLAN_CHANGED`, with
 * nothing written, when the plan, its funding or the account values are no longer
 * the ones the review was worked out from.
 */
export const applyRetirementProposal = async (
  goalId: string,
  request: ApplyRetirementProposal,
): Promise<GoalPlan> => {
  try {
    return await invoke<GoalPlan>("apply_retirement_proposal", { goalId, request });
  } catch (error) {
    logger.error("Error applying a retirement proposal.");
    throw error;
  }
};

/**
 * The saved plan and a proposal across the same market paths: how each comes out and
 * on how many paths the answer differs. Saves nothing.
 */
export const compareRetirementMarketRisk = async (
  goalId: string,
  proposal: RetirementProposal,
  nSims: number,
): Promise<PairedMarketRisk> => {
  try {
    return await invoke<PairedMarketRisk>("compare_retirement_market_risk", {
      goalId,
      proposal,
      nSims,
    });
  } catch (error) {
    logger.error("Error comparing a retirement proposal on market paths.");
    throw error;
  }
};

/** One of those market paths, year by year, for both plans. */
export const replayRetirementMarketPath = async (
  goalId: string,
  proposal: RetirementProposal,
  path: number,
): Promise<PairedMarketPath> => {
  try {
    return await invoke<PairedMarketPath>("replay_retirement_market_path", {
      goalId,
      proposal,
      path,
    });
  } catch (error) {
    logger.error("Error replaying a retirement market path.");
    throw error;
  }
};

export const getSaveUpOverview = async (goalId: string): Promise<SaveUpOverviewDTO> => {
  try {
    return await invoke<SaveUpOverviewDTO>("get_save_up_overview", { goalId });
  } catch (error) {
    logger.error("Error fetching save-up overview.");
    throw error;
  }
};

export const previewSaveUpOverview = async (
  input: SaveUpPreviewInputDTO,
): Promise<SaveUpOverviewDTO> => {
  try {
    return await invoke<SaveUpOverviewDTO>("preview_save_up_overview", { input });
  } catch (error) {
    logger.error("Error previewing save-up overview.");
    throw error;
  }
};
