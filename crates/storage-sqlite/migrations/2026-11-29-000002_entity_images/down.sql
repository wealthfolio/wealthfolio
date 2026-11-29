DROP TRIGGER IF EXISTS entity_images_asset_delete;
DROP TRIGGER IF EXISTS entity_images_platform_delete;
DROP TRIGGER IF EXISTS entity_images_account_delete;
DROP TRIGGER IF EXISTS entity_images_goal_delete;

CREATE TABLE asset_logos (
    asset_id   TEXT NOT NULL PRIMARY KEY REFERENCES assets(id) ON DELETE CASCADE,
    mime_type  TEXT NOT NULL,
    data       TEXT NOT NULL,
    sha256     TEXT NOT NULL,
    width      INTEGER NOT NULL,
    height     INTEGER NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

INSERT INTO asset_logos (asset_id, mime_type, data, sha256, width, height, created_at, updated_at)
SELECT entity_id, mime_type, data, sha256, width, height, created_at, updated_at
FROM entity_images
WHERE entity_type = 'asset' AND role = 'logo' AND entity_id IN (SELECT id FROM assets);

UPDATE sync_entity_metadata
SET entity = 'asset_logo', entity_id = substr(entity_id, 7, length(entity_id) - 11)
WHERE entity = 'entity_image' AND entity_id LIKE 'asset:%:logo';
DELETE FROM sync_entity_metadata WHERE entity = 'entity_image';

UPDATE sync_table_state SET table_name = 'asset_logos' WHERE table_name = 'entity_images';

DROP TABLE entity_images;
