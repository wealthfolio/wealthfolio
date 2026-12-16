ALTER TABLE daily_account_valuation DROP COLUMN performance_net_contribution;
ALTER TABLE daily_account_valuation DROP COLUMN basis_status;
ALTER TABLE daily_account_valuation DROP COLUMN value_status;
ALTER TABLE daily_account_valuation DROP COLUMN external_flow_source;
ALTER TABLE daily_account_valuation DROP COLUMN external_outflow;
ALTER TABLE daily_account_valuation DROP COLUMN external_inflow;
ALTER TABLE daily_account_valuation RENAME COLUMN external_flow_source_base TO external_flow_source;
ALTER TABLE daily_account_valuation RENAME COLUMN value_status_base TO value_status;
ALTER TABLE daily_account_valuation RENAME COLUMN basis_status_base TO basis_status;
