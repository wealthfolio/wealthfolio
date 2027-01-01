-- The older application cannot resolve a BYMA preferred provider.
UPDATE assets
SET provider_config = json_remove(provider_config, '$.preferred_provider')
WHERE json_extract(provider_config, '$.preferred_provider') = 'BYMA';

DELETE FROM market_data_providers WHERE id = 'BYMA';
