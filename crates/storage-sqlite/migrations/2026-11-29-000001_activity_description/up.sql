-- The source's statement text, kept apart from the user's note. Set when the
-- activity is created and never edited afterwards.
ALTER TABLE activities ADD COLUMN description TEXT;

-- Imports used to put that text in notes. Copy it for imported rows; notes stay
-- as they are, since nothing tells which ones the user has rewritten. Only CSV
-- rows: that source covers CSV, add-on and assistant imports. Manual rows
-- (MANUAL), rows from before source tracking (NULL, imported and manual alike)
-- and broker rows, whose text each sync rewrites in notes, are skipped.
UPDATE activities
SET description = notes
WHERE description IS NULL
  AND source_system = 'CSV'
  AND notes IS NOT NULL
  AND TRIM(notes) <> '';

-- Activity events still waiting to be sent were written before this column
-- existed. Give them the copied text, so a peer that has already upgraded
-- stores it too instead of a row with notes only.
UPDATE sync_outbox
SET payload = json_set(
    payload,
    '$.description',
    (SELECT a.description FROM activities a WHERE a.id = sync_outbox.entity_id)
)
WHERE entity = 'activity'
  AND op IN ('create', 'update')
  AND status = 'pending'
  AND json_valid(payload)
  AND json_type(payload, '$.description') IS NULL
  AND EXISTS (
    SELECT 1 FROM activities a
    WHERE a.id = sync_outbox.entity_id AND a.description IS NOT NULL
  );
