-- Uploaded images owned by app records: asset, platform and account logos,
-- goal covers. One row per (owner type, owner id, role); the id is
-- 'type:owner_id:role', so every device builds the same id for a slot.
-- No CHECK on entity_type and no foreign key on entity_id: a newer app can add
-- owner types, and reads skip rows whose type is unknown or whose owner is
-- missing. Delete triggers on the owner tables remove a deleted owner's images.
CREATE TABLE entity_images (
    id          TEXT NOT NULL PRIMARY KEY,
    entity_type TEXT NOT NULL,
    entity_id   TEXT NOT NULL,
    role        TEXT NOT NULL,
    mime_type   TEXT NOT NULL,
    data        TEXT NOT NULL,
    sha256      TEXT NOT NULL,
    width       INTEGER NOT NULL,
    height      INTEGER NOT NULL,
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL,
    UNIQUE (entity_type, entity_id, role)
);

-- Asset logos move here byte for byte and the old table goes.
INSERT INTO entity_images
    (id, entity_type, entity_id, role, mime_type, data, sha256, width, height, created_at, updated_at)
SELECT 'asset:' || asset_id || ':logo', 'asset', asset_id, 'logo',
       mime_type, data, sha256, width, height, created_at, updated_at
FROM asset_logos;

DROP TABLE asset_logos;

-- Their sync clocks follow them, so a stale asset_logo event still waiting in
-- the cloud loses to a newer logo once replay translates it.
UPDATE sync_entity_metadata
SET entity = 'entity_image', entity_id = 'asset:' || entity_id || ':logo'
WHERE entity = 'asset_logo';

UPDATE sync_table_state SET table_name = 'entity_images' WHERE table_name = 'asset_logos';

CREATE TRIGGER entity_images_asset_delete AFTER DELETE ON assets
BEGIN
    DELETE FROM entity_images WHERE entity_type = 'asset' AND entity_id = OLD.id;
END;

CREATE TRIGGER entity_images_platform_delete AFTER DELETE ON platforms
BEGIN
    DELETE FROM entity_images WHERE entity_type = 'platform' AND entity_id = OLD.id;
END;

CREATE TRIGGER entity_images_account_delete AFTER DELETE ON accounts
BEGIN
    DELETE FROM entity_images WHERE entity_type = 'account' AND entity_id = OLD.id;
END;

CREATE TRIGGER entity_images_goal_delete AFTER DELETE ON goals
BEGIN
    DELETE FROM entity_images WHERE entity_type = 'goal' AND entity_id = OLD.id;
END;
