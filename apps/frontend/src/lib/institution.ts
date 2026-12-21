import type { Institution } from "@/lib/types";

/** As the backend allows. */
export const MAX_INSTITUTION_NAME_LENGTH = 100;

export const institutionName = (institution: Pick<Institution, "id" | "name">) =>
  institution.name?.trim() || institution.id;

/** Whether the user added the institution. Connect's are set by the broker sync. */
export const isUserInstitution = (institution: Institution) => institution.kind === "INSTITUTION";
