-- A payee's uploaded logo goes with the payee, as for every other owner of an
-- entity image: on a local delete and when a synced one is applied.
CREATE TRIGGER entity_images_payee_delete AFTER DELETE ON spending_payees
BEGIN
    DELETE FROM entity_images WHERE entity_type = 'payee' AND entity_id = OLD.id;
END;
