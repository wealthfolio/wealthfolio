import type { TFunction } from "i18next";
import { z } from "zod";
import type { ContributionLimit } from "./types";

export const contributionTypeSchema = z.enum(["employee", "employer"]).nullish();

const METADATA_CONTRIBUTION_TYPE = "contribution_type";

export function depositContributionType(metadata?: Record<string, unknown>) {
  return contributionTypeSchema.safeParse(metadata?.[METADATA_CONTRIBUTION_TYPE]).data ?? undefined;
}

export function contributionMetadata(contributionType: z.infer<typeof contributionTypeSchema>) {
  return contributionType === undefined
    ? undefined
    : { [METADATA_CONTRIBUTION_TYPE]: contributionType };
}

export function contributionLimitName(t: TFunction, limit: ContributionLimit) {
  return limit.contributionType
    ? `${limit.groupName} · ${t(`common:contribution_source.limit_${limit.contributionType}`)}`
    : limit.groupName;
}
