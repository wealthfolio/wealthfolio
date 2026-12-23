INSERT OR REPLACE INTO app_settings (setting_key, setting_value)
SELECT 'spending.account_ids', json_group_array(id)
FROM accounts
WHERE account_type IN ('CASH', 'CREDIT_CARD')
  AND coalesce(json_extract(CASE WHEN json_valid(meta) THEN meta END, '$.includeIn.spending'), 1) <> 0;
