-- Payees: who a transaction was with, in both directions. Every reference to
-- a payee (links, merges, rules, subscriptions) is a plain ID with no foreign
-- key: one this device does not have is read as no payee, so replay never has
-- to repair a reference to a payee that was deleted or has not arrived yet.
CREATE TABLE spending_payees (
    id TEXT NOT NULL PRIMARY KEY,
    name TEXT NOT NULL,
    normalized_name TEXT NOT NULL,
    -- Key into the brand catalog bundled with the app; drives the bundled logo.
    brand_key TEXT,
    icon TEXT,
    color TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX idx_spending_payees_normalized_name ON spending_payees(normalized_name);

-- At most one row per activity. imported_name is what the bank or file called
-- the other party: a hint for resolving the payee, written by imports only.
CREATE TABLE spending_activity_payees (
    activity_id TEXT NOT NULL PRIMARY KEY REFERENCES activities(id) ON DELETE CASCADE,
    payee_id TEXT,
    imported_name TEXT,
    source TEXT NOT NULL,                          -- 'manual' | 'rule' | 'import'
    subscription_id TEXT,                          -- the recurring payment it is kept with
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX idx_spending_activity_payees_payee ON spending_activity_payees(payee_id);

-- A merge redirects one payee to another; nothing that names it is rewritten.
CREATE TABLE spending_payee_merges (
    source_id TEXT NOT NULL PRIMARY KEY,
    target_id TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

-- What the user decided about a detected recurring payment.
CREATE TABLE spending_subscriptions (
    id TEXT NOT NULL PRIMARY KEY,
    payee_id TEXT NOT NULL,
    direction TEXT NOT NULL,                       -- 'outflow' | 'inflow'
    currency TEXT NOT NULL,
    cadence TEXT NOT NULL,                         -- 'weekly' | 'biweekly' | 'monthly' | 'quarterly' | 'yearly'
    anchor_date TEXT NOT NULL,
    expected_amount TEXT NOT NULL,
    status TEXT NOT NULL,                          -- 'active' | 'paused' | 'cancelled' | 'dismissed'
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    -- The amount varies, as a utility bill's does: any amount on its due date pays it.
    varies BOOLEAN NOT NULL DEFAULT 0
);

CREATE INDEX idx_spending_subscriptions_payee ON spending_subscriptions(payee_id);

-- A rule can set a payee (payee_id) in place of a category, and can test one
-- instead of text: match type 'payee' with match_payee_id. The check keeps
-- the two together on every write path, so clearing the payee cannot leave a
-- rule that matches every row, such a rule never sets a payee itself, and no
-- rule sets both a payee and a category.
ALTER TABLE spending_categorization_rules ADD COLUMN payee_id TEXT;
ALTER TABLE spending_categorization_rules ADD COLUMN match_payee_id TEXT
    CHECK (
        (match_type = 'payee') = (match_payee_id IS NOT NULL)
        AND (match_type <> 'payee' OR payee_id IS NULL)
        AND (payee_id IS NULL OR category_id IS NULL)
    );

-- A payee's uploaded logo goes with the payee, as for every other owner of an
-- entity image: on a local delete and when a synced one is applied.
CREATE TRIGGER entity_images_payee_delete AFTER DELETE ON spending_payees
BEGIN
    DELETE FROM entity_images WHERE entity_type = 'payee' AND entity_id = OLD.id;
END;
