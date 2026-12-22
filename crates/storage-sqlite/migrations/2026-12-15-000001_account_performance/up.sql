-- The original statuses describe the portfolio view. Preserve their values
-- and defaults before adding the independent account-currency facts.
ALTER TABLE daily_account_valuation RENAME COLUMN external_flow_source TO external_flow_source_base;
ALTER TABLE daily_account_valuation RENAME COLUMN value_status TO value_status_base;
ALTER TABLE daily_account_valuation RENAME COLUMN basis_status TO basis_status_base;

-- NULL means no foreign reporting data. Never treat it as a zero flow.
ALTER TABLE daily_account_valuation ADD COLUMN external_inflow TEXT;
ALTER TABLE daily_account_valuation ADD COLUMN external_outflow TEXT;
ALTER TABLE daily_account_valuation ADD COLUMN external_flow_source TEXT;
ALTER TABLE daily_account_valuation ADD COLUMN value_status TEXT;
ALTER TABLE daily_account_valuation ADD COLUMN basis_status TEXT;
ALTER TABLE daily_account_valuation ADD COLUMN performance_net_contribution TEXT;
ALTER TABLE daily_account_valuation ADD COLUMN performance_cost_basis TEXT;

-- Match the coordinator's scope, including non-archived holdings accounts.
INSERT INTO projection_state (scope, dirty_from, version)
SELECT DISTINCT v.account_id, '0001-01-01', 1
FROM daily_account_valuation v JOIN accounts a ON a.id = v.account_id
WHERE a.is_archived = 0 AND v.account_currency <> v.base_currency
ON CONFLICT(scope) DO UPDATE SET dirty_from = excluded.dirty_from,
    version = projection_state.version + 1;
