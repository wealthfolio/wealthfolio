import type { ActivityDetails } from "@/lib/types";

/**
 * Whether deleting this row is remembered, so that a broker sync does not bring
 * it back and it can be restored. Follows `suppression_keys_tx` in the storage
 * crate: a broker source, and a key the next sync can be matched on.
 *
 * A row that names no source but has an import run is a broker's too: every row
 * the app writes itself names one, CSV imports included.
 */
export function isDeletionRemembered(activity?: Partial<ActivityDetails> | null): boolean {
  const source = activity?.sourceSystem?.trim().toUpperCase();
  if (source === "MANUAL" || source === "CSV") return false;
  if (!source && !activity?.importRunId?.trim()) return false;

  const idempotencyKey = activity?.idempotencyKey?.trim();
  return (
    !!activity?.sourceRecordId?.trim() ||
    (!!idempotencyKey && !idempotencyKey.startsWith("manual:"))
  );
}
