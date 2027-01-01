-- Dividends per share of each held investment, as market data providers report
-- them: those of the last year and those announced. Kept so that the income page
-- needs no provider call; fetched again from refresh_at on.
CREATE TABLE asset_dividend_cache (
    asset_id TEXT PRIMARY KEY NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
    dividends_json TEXT NOT NULL,  -- JSON array, by ex-date
    fetched_at TEXT NOT NULL,
    refresh_at TEXT NOT NULL
);

-- Those of another instrument, whether changed here or by a synced device.
CREATE TRIGGER asset_dividend_cache_instrument_changed
AFTER UPDATE OF instrument_type, instrument_symbol, instrument_exchange_mic, quote_ccy,
    provider_config ON assets
WHEN OLD.instrument_type IS NOT NEW.instrument_type
    OR OLD.instrument_symbol IS NOT NEW.instrument_symbol
    OR OLD.instrument_exchange_mic IS NOT NEW.instrument_exchange_mic
    OR OLD.quote_ccy IS NOT NEW.quote_ccy
    OR OLD.provider_config IS NOT NEW.provider_config
BEGIN
    DELETE FROM asset_dividend_cache WHERE asset_id = NEW.id;
END;
