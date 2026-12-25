-- Whether an account counts in Spending moves from the spending.account_ids
-- list to the account itself. A missing value means included, so only the cash
-- accounts and cards that were not in the list are written.
-- With Spending off and nothing listed, turning it on includes every active
-- account, so only hidden and archived ones are written.
UPDATE accounts
SET meta = json_set(
    CASE
        WHEN NOT json_valid(coalesce(meta, '')) THEN '{}'
        WHEN json_type(meta) <> 'object' THEN '{}'
        ELSE meta
    END,
    '$.includeIn', json('{"spending":false}')
)
WHERE account_type IN ('CASH', 'CREDIT_CARD')
  AND NOT EXISTS (
      SELECT 1
      FROM app_settings AS setting,
           json_each(CASE WHEN json_valid(setting.setting_value) THEN setting.setting_value ELSE '[]' END) AS listed
      WHERE setting.setting_key = 'spending.account_ids'
        AND listed.value = accounts.id
  )
  AND (
      is_active = 0
      OR is_archived = 1
      OR EXISTS (
          SELECT 1 FROM app_settings
          WHERE setting_key = 'spending.enabled' AND setting_value = 'true'
      )
      OR EXISTS (
          SELECT 1
          FROM app_settings AS setting,
               json_each(CASE WHEN json_valid(setting.setting_value) THEN setting.setting_value ELSE '[]' END)
          WHERE setting.setting_key = 'spending.account_ids'
      )
  );

DELETE FROM app_settings WHERE setting_key = 'spending.account_ids';
