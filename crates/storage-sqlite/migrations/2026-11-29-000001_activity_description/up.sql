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
