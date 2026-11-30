ALTER TABLE spending_categorization_rules DROP COLUMN match_payee_id;
ALTER TABLE spending_categorization_rules DROP COLUMN payee_id;
DROP TABLE spending_subscriptions;
DROP TABLE spending_payee_merges;
DROP TABLE spending_activity_payees;
DROP TABLE spending_payees;
