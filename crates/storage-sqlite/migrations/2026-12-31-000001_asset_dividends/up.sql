-- Dividends per share of each held investment, as market data providers report
-- them: those of the last year and those announced. Kept so that the income page
-- needs no provider call; fetched again from refresh_at on.
CREATE TABLE asset_dividends (
    asset_id TEXT PRIMARY KEY NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
    dividends TEXT NOT NULL,  -- JSON array, by ex-date
    fetched_at TEXT NOT NULL,
    refresh_at TEXT NOT NULL
);
