import type { TFunction } from "i18next";

/** Display-only provenance for local validation; never sent to the import API. */
export type LocalDraftErrorMessages = Record<
  string,
  { key: string; params?: Record<string, string>; originalMessage: string }[]
>;

export function formatDraftErrors(
  t: TFunction,
  messages: string[],
  localMessages?: LocalDraftErrorMessages[string],
): string[] {
  return messages.map((message, index) => {
    const local = localMessages?.[index];
    if (local?.originalMessage !== message) return message;
    // A file's own text is shown as written; React escapes it.
    return local.params
      ? t(local.key, { ...local.params, interpolation: { escapeValue: false } })
      : t(local.key);
  });
}

/** The import check's key for a row stored with other text (see core's import check). */
export const POSSIBLE_DUPLICATE_WARNING = "_possible_duplicate";

/** A field's warnings as shown: the check's own text, except where a key names a translation. */
export function formatDraftWarnings(t: TFunction, field: string, messages: string[]): string[] {
  return field === POSSIBLE_DUPLICATE_WARNING
    ? [t("activity:import.status.possibleDuplicate")]
    : messages;
}

/** Backend replacements own their text, even when it equals a local English message. */
export function omitLocalDraftErrors(
  messages: LocalDraftErrorMessages | undefined,
  fields: string[],
): LocalDraftErrorMessages | undefined {
  if (!messages) return undefined;
  return Object.fromEntries(Object.entries(messages).filter(([field]) => !fields.includes(field)));
}
