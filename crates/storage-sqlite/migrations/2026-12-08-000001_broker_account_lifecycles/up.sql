CREATE TABLE broker_account_lifecycles (
    account_id TEXT NOT NULL PRIMARY KEY,
    provider TEXT NOT NULL,
    provider_account_id TEXT NOT NULL,
    epoch BIGINT NOT NULL CHECK (epoch >= 1),
    is_deleted BOOLEAN NOT NULL,
    name TEXT NOT NULL,
    account_type TEXT NOT NULL,
    currency TEXT NOT NULL,
    tracking_mode TEXT NOT NULL,
    UNIQUE (provider, provider_account_id, epoch)
);

-- A detached restored account has a different row ID from a first import.
-- Keep only the opaque, originally derived ID after clearing broker identity.
CREATE TABLE broker_account_detachments (
    account_id TEXT NOT NULL PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
    canonical_id TEXT NOT NULL
);
CREATE INDEX idx_broker_account_detachments_canonical ON broker_account_detachments(canonical_id);
