-- Leave custom income categories and deleted parents alone. No activity backfill.
INSERT INTO taxonomy_categories (id, taxonomy_id, parent_id, name, key, color, icon, sort_order)
SELECT 'cat_income_cashback', taxonomy_id, id, 'Cashback & Rewards', 'income_cashback', color, 'Gift', 5
FROM taxonomy_categories
WHERE taxonomy_id = 'income_sources' AND id = 'cat_income_other'
  AND NOT EXISTS (
    SELECT 1 FROM taxonomy_categories
    WHERE taxonomy_id = 'income_sources'
      AND (id = 'cat_income_cashback' OR key = 'income_cashback'
           OR name = 'Cashback & Rewards' COLLATE NOCASE)
  );
