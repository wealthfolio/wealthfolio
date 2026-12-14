-- An app before payees has no owner for their logos, but would still export
-- and snapshot their bytes.
DELETE FROM entity_images WHERE entity_type = 'payee';
DROP TRIGGER IF EXISTS entity_images_payee_delete;
ALTER TABLE spending_categorization_rules DROP COLUMN match_payee_id;
ALTER TABLE spending_categorization_rules DROP COLUMN payee_id;
DROP TABLE spending_subscriptions;
DROP TABLE spending_payee_merges;
DROP TABLE spending_activity_payees;
DROP TABLE spending_payees;
