-- Same-timestamp activities now fold in deterministic type rank order
-- (splits, inflows/openings, adjustments, outflows/closings) before
-- created_at and id. Stored projections keep the old ordering until their
-- accounts are refolded, and a rule change is not a changed fact. Mark each
-- active account from one day before its earliest shared-timestamp posted
-- activity (minus 1 day covers timezone-shifted local dates) so the next
-- portfolio update rewrites lots, disposals, snapshots, and valuations.
INSERT INTO projection_state (scope, dirty_from, version)
SELECT account_id, min(date(activity_date, '-1 day')), 1
FROM (
    SELECT account_id, activity_date
    FROM activities
    WHERE UPPER(TRIM(COALESCE(status, 'POSTED'))) = 'POSTED'
      AND date(activity_date, '-1 day') IS NOT NULL
      AND account_id IN (SELECT id FROM accounts WHERE is_archived = 0)
    GROUP BY account_id, datetime(activity_date)
    HAVING COUNT(*) > 1
)
GROUP BY account_id
ON CONFLICT (scope) DO UPDATE SET
    dirty_from = min(coalesce(projection_state.dirty_from, excluded.dirty_from), excluded.dirty_from),
    version = projection_state.version + 1;
