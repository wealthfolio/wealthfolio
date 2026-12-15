-- Persist deferred broker activity user patches across restarts/mobile kills.

CREATE TABLE IF NOT EXISTS sync_pending_broker_patches (
    entity_id TEXT PRIMARY KEY NOT NULL,
    event_id TEXT NOT NULL,
    payload TEXT NOT NULL,
    client_timestamp TEXT NOT NULL,
    seq BIGINT NOT NULL,
    op TEXT NOT NULL,
    created_at TEXT NOT NULL
);
