-- An app before payee logos has no owner for them, but would still export and
-- snapshot their bytes.
DELETE FROM entity_images WHERE entity_type = 'payee';
DROP TRIGGER IF EXISTS entity_images_payee_delete;
