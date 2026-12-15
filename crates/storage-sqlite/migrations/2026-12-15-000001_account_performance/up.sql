-- Only foreign accounts need additional reporting facts. NULL means there
-- are no matching facts, never a zero flow or a zero-cost disposal.
ALTER TABLE daily_account_valuation ADD COLUMN account_performance TEXT;
ALTER TABLE lots ADD COLUMN account_performance TEXT;
ALTER TABLE lot_disposals ADD COLUMN account_performance TEXT;

-- Keep current portfolio results readable until the normal projection job
-- rewrites the foreign accounts from inception, including closed lots.
INSERT INTO projection_state (scope,dirty_from,version)
SELECT DISTINCT account_id,'0001-01-01',1 FROM daily_account_valuation
WHERE account_currency <> base_currency
ON CONFLICT(scope) DO UPDATE SET dirty_from = excluded.dirty_from,
    version = projection_state.version + 1;
