-- Opt in while the public chart endpoint is undocumented.
-- Once enabled, BYMA precedes global providers unless reordered by the user.
INSERT OR IGNORE INTO market_data_providers (id, name, description, url, priority, enabled, logo_filename, last_synced_at, last_sync_status, last_sync_error)
VALUES ('BYMA', 'Bolsas y Mercados Argentinos (BYMA)', 'End-of-day XBUE prices for equities, CEDEARs and bonds from the public BYMA 24HS chart. No API key required. The endpoint is undocumented.', 'https://www.byma.com.ar/', 0, FALSE, NULL, NULL, NULL, NULL);
