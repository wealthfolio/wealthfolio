use std::collections::{HashMap, HashSet};

use super::assets_model::{Asset, AssetSpec, InstrumentType};

/// Settlement listings in PPI's sovereign bond table (p. 3):
/// https://cdn1.portfoliopersonal.com/Attachs/24887.pdf#page=3
/// Match published tickers only. A trailing D or C alone is not evidence.
pub(crate) fn xbue_bond_isin(symbol: &str, mic: Option<&str>) -> Option<&'static str> {
    let mic = mic
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(wealthfolio_market_data::canonicalize_exchange_mic);
    let (ticker, suffix) = super::parse_symbol_with_known_exchange(symbol.trim(), mic.as_deref());
    if mic.as_deref().or(suffix) != Some("XBUE") {
        return None;
    }
    match ticker.trim().to_ascii_uppercase().as_str() {
        "AO27" | "AO27D" => Some("AR0676997536"),
        "AO28" | "AO28D" => Some("AR0474258297"),
        "AO29" | "AO29D" => Some("AR0550263393"),
        "AN29" | "AN29D" => Some("AR0963787574"),
        "AL29" | "AL29D" => Some("ARARGE3209Y4"),
        "AL30" | "AL30D" | "AL30C" => Some("ARARGE3209S6"),
        "AL35" | "AL35D" => Some("ARARGE3209T4"),
        "AE38" | "AE38D" => Some("ARARGE3209U2"),
        "AL41" | "AL41D" => Some("ARARGE3209V0"),
        _ => None,
    }
}

/// Require venue and ticker evidence on the asset itself. Conflicting
/// identifiers veto the match even when the ticker is familiar.
pub(crate) fn verified_xbue_bond_isin(asset: &Asset) -> Option<&'static str> {
    if asset.instrument_type != Some(InstrumentType::Bond) {
        return None;
    }
    let symbol = asset.instrument_symbol.as_deref()?;
    let isin = xbue_bond_isin(symbol, asset.instrument_exchange_mic.as_deref())?;
    let claims = BondIdentityClaims::new(Some(symbol), asset.metadata.as_ref());
    (claims.groups.is_empty() || claims.unique_group().map(String::as_str) == Some(isin))
        .then_some(isin)
}

/// Only activity imports can net settlement listings against one bond.
/// Snapshots and broker holdings must keep separately priced rows distinct.
pub(crate) fn unique_xbue_bond<'a>(assets: &'a [Asset], isin: &str) -> Option<&'a Asset> {
    let mut matches = assets
        .iter()
        .filter(|asset| verified_xbue_bond_isin(asset) == Some(isin));
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

/// Validated bond identifiers from both current and legacy metadata locations.
/// Conflicting claims are retained so they can block inferred aliases.
#[derive(Default)]
pub(super) struct BondIdentityClaims {
    pub(super) groups: HashSet<String>,
    pub(super) isins: HashSet<String>,
}

impl BondIdentityClaims {
    pub(super) fn new(symbol: Option<&str>, metadata: Option<&serde_json::Value>) -> Self {
        let mut claims = Self::default();
        let values = [
            symbol,
            metadata
                .and_then(|m| m.pointer("/identifiers/isin"))
                .and_then(|v| v.as_str()),
            metadata
                .and_then(|m| m.pointer("/identifiers/cusip"))
                .and_then(|v| v.as_str()),
            metadata
                .and_then(|m| m.pointer("/bond/isin"))
                .and_then(|v| v.as_str()),
        ];
        for value in values.into_iter().flatten() {
            let value = value.trim().to_ascii_uppercase();
            if let Ok(isin) = crate::utils::isin::parse_isin(&value) {
                let group = if matches!(isin.country_code.as_str(), "US" | "CA" | "BM")
                    && crate::utils::cusip::parse_cusip(&isin.nsin).is_ok()
                {
                    isin.nsin
                } else {
                    value.clone()
                };
                claims.groups.insert(group);
                claims.isins.insert(value);
            } else if crate::utils::cusip::parse_cusip(&value).is_ok() {
                claims.groups.insert(value);
            }
        }
        claims
    }

    pub(super) fn unique_group(&self) -> Option<&String> {
        (self.groups.len() == 1 && self.isins.len() <= 1)
            .then(|| self.groups.iter().next())
            .flatten()
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct BondAliasResolution {
    /// Explicit or matched asset ID; absent when the input needs a new asset.
    pub asset_id: Option<String>,
    /// Canonicalize a new asset or retain this identifier on a matched asset.
    pub validated_isin: Option<String>,
}

impl BondAliasResolution {
    pub(crate) fn apply_to_spec(&self, spec: &mut AssetSpec) {
        if let Some(id) = &self.asset_id {
            spec.id = Some(id.clone());
        } else if spec.id.is_none() {
            if let Some(isin) = &self.validated_isin {
                spec.instrument_symbol = Some(isin.clone());
                spec.display_code = Some(isin.clone());
            }
        }
    }

    pub(super) fn matched_isin(&self) -> Option<(&str, &str)> {
        Some((self.asset_id.as_deref()?, self.validated_isin.as_deref()?))
    }
}

/// Resolve only unambiguous bond aliases, considering the whole batch before
/// assigning any asset IDs. Exact identities and explicit IDs retain precedence.
/// Return one decision per input; callers choose whether to apply or persist it.
pub(crate) fn resolve_bond_aliases(
    specs: &[AssetSpec],
    existing_assets: &[Asset],
) -> Vec<BondAliasResolution> {
    let stored: Vec<_> = existing_assets
        .iter()
        .filter(|a| a.instrument_type == Some(InstrumentType::Bond))
        .map(|a| {
            (
                a,
                BondIdentityClaims::new(a.instrument_symbol.as_deref(), a.metadata.as_ref()),
            )
        })
        .collect();
    let incoming: Vec<_> = specs
        .iter()
        .map(|spec| {
            if spec.instrument_type == Some(InstrumentType::Bond) {
                BondIdentityClaims::new(spec.instrument_symbol.as_deref(), spec.metadata.as_ref())
            } else {
                BondIdentityClaims::default()
            }
        })
        .collect();
    let mut isins_by_group: HashMap<String, HashSet<String>> = HashMap::new();
    let mut conflicting_groups = HashSet::new();
    for claims in stored.iter().map(|(_, c)| c).chain(&incoming) {
        for group in &claims.groups {
            isins_by_group
                .entry(group.clone())
                .or_default()
                .extend(claims.isins.iter().cloned());
            if claims.unique_group().is_none() {
                conflicting_groups.insert(group.clone());
            }
        }
    }
    specs
        .iter()
        .zip(&incoming)
        .map(|(spec, claims)| {
            if spec.instrument_type != Some(InstrumentType::Bond) {
                return BondAliasResolution::default();
            }
            let mut result = BondAliasResolution {
                asset_id: spec.id.clone(),
                ..Default::default()
            };
            if result.asset_id.is_none() {
                if let Some(key) = spec.instrument_key() {
                    result.asset_id = stored
                        .iter()
                        .find(|(asset, _)| asset.instrument_key.as_deref() == Some(&key))
                        .map(|(asset, _)| asset.id.clone());
                }
            }
            let Some(group) = claims.unique_group() else {
                return result;
            };
            let Some(isins) = isins_by_group.get(group) else {
                return result;
            };
            if conflicting_groups.contains(group) || isins.len() > 1 {
                return result;
            }
            if let Some(id) = &result.asset_id {
                if isins.len() == 1
                    && stored.iter().any(|(asset, stored_claims)| {
                        &asset.id == id && stored_claims.unique_group() == Some(group)
                    })
                {
                    result.validated_isin = isins.iter().next().cloned();
                }
                return result;
            }
            let candidates: Vec<_> = stored
                .iter()
                .filter(|(_, stored_claims)| stored_claims.unique_group() == Some(group))
                .collect();
            match candidates.as_slice() {
                [(asset, _)] => {
                    result.asset_id = Some(asset.id.clone());
                    result.validated_isin = isins.iter().next().cloned();
                }
                [] if isins.len() == 1 => {
                    result.validated_isin = isins.iter().next().cloned();
                }
                _ => {}
            }
            result
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::resolve_bond_aliases;
    use crate::assets::{Asset, AssetSpec, InstrumentType};

    fn bond_spec_for(symbol: &str) -> AssetSpec {
        AssetSpec::market_instrument(
            symbol.into(),
            symbol.into(),
            None,
            InstrumentType::Bond,
            "USD".into(),
        )
    }

    fn apply_bond_aliases(specs: &mut [AssetSpec], assets: &[Asset]) {
        let resolutions = resolve_bond_aliases(specs, assets);
        for (spec, resolution) in specs.iter_mut().zip(resolutions) {
            resolution.apply_to_spec(spec);
        }
    }

    #[test]
    fn xbue_tickers_do_not_inherit_another_new_rows_isin() {
        let mut pesos = bond_spec_for("AL30");
        pesos.instrument_exchange_mic = Some("XBUE".into());
        pesos.quote_ccy = "ARS".into();
        let mut dollars = bond_spec_for("AL30D");
        dollars.instrument_exchange_mic = Some("XBUE".into());
        let isin = bond_spec_for("ARARGE3209S6");
        for mut specs in [
            [pesos.clone(), dollars.clone(), isin.clone()],
            [isin, dollars, pesos],
        ] {
            let identities = |specs: &[AssetSpec; 3]| {
                specs
                    .each_ref()
                    .map(|s| (s.instrument_key(), s.quote_ccy.clone()))
            };
            let original = identities(&specs);
            apply_bond_aliases(&mut specs, &[]);
            assert_eq!(identities(&specs), original);
        }
    }

    #[test]
    fn xbue_bond_aliases_require_one_compatible_holding() {
        assert!(super::xbue_bond_isin("AL30.BA", Some("XTSE")).is_none());
        let isin = super::xbue_bond_isin("AO28D", Some("XBUE")).unwrap();
        let stored = Asset {
            id: "peso-listing".into(),
            instrument_type: Some(InstrumentType::Bond),
            instrument_symbol: Some("AO28".into()),
            instrument_exchange_mic: Some("XBUE".into()),
            quote_ccy: "ARS".into(),
            ..Default::default()
        };
        let resolve =
            |assets: &[Asset]| super::unique_xbue_bond(assets, isin).map(|a| a.id.clone());
        assert_eq!(
            resolve(std::slice::from_ref(&stored)).as_deref(),
            Some("peso-listing")
        );
        assert!(resolve(&[]).is_none());

        let identified = Asset {
            metadata: Some(serde_json::json!({"identifiers":{"isin":isin}})),
            ..stored.clone()
        };
        for mic in [None, Some("XTSE".into())] {
            assert!(resolve(&[Asset {
                instrument_exchange_mic: mic,
                ..identified.clone()
            }])
            .is_none());
        }
        assert_eq!(
            resolve(&[Asset {
                instrument_symbol: Some("AO28.BA".into()),
                instrument_exchange_mic: None,
                ..identified
            }])
            .as_deref(),
            Some("peso-listing")
        );

        for other in [
            Asset {
                instrument_exchange_mic: None,
                ..stored.clone()
            },
            Asset {
                instrument_exchange_mic: Some("XTSE".into()),
                ..stored.clone()
            },
            Asset {
                instrument_symbol: Some("AO29".into()),
                ..stored.clone()
            },
            Asset {
                instrument_type: Some(InstrumentType::Equity),
                ..stored.clone()
            },
            Asset {
                metadata: Some(serde_json::json!({"identifiers":{"isin":"AR0550263393"}})),
                ..stored.clone()
            },
        ] {
            assert!(resolve(&[other]).is_none());
        }
        let duplicate = Asset {
            id: "other".into(),
            ..stored.clone()
        };
        assert!(resolve(&[stored, duplicate]).is_none());
    }

    #[test]
    fn bond_conflicting_isins_cannot_bridge_through_stored_cusip() {
        let cusip = "135087D27";
        let ca = crate::utils::cusip::cusip_to_isin(cusip, "CA");
        let us = crate::utils::cusip::cusip_to_isin(cusip, "US");
        let stored = Asset {
            id: "stored".into(),
            instrument_type: Some(InstrumentType::Bond),
            instrument_symbol: Some(cusip.into()),
            instrument_key: Some(format!("BOND:{cusip}")),
            ..Default::default()
        };
        for symbols in [[&ca, &us], [&us, &ca]] {
            let mut specs = symbols.map(|symbol| bond_spec_for(symbol));
            apply_bond_aliases(&mut specs, std::slice::from_ref(&stored));
            assert!(specs.iter().all(|spec| spec.id.is_none()));
        }
        let mut exact = vec![bond_spec_for(cusip), bond_spec_for(&ca), bond_spec_for(&us)];
        exact[1].id = Some("explicit".into());
        apply_bond_aliases(&mut exact, &[stored]);
        assert_eq!(exact[0].id.as_deref(), Some("stored"));
        assert_eq!(exact[1].id.as_deref(), Some("explicit"));
        assert!(exact[2].id.is_none());
    }

    #[test]
    fn bond_aliases_use_metadata_and_reject_conflicting_or_duplicate_candidates() {
        let cusip = "135087D27";
        let isin = crate::utils::cusip::cusip_to_isin(cusip, "CA");
        for metadata in [
            serde_json::json!({"bond": {"isin": isin}}),
            serde_json::json!({"identifiers": {"isin": isin}}),
        ] {
            let stored = Asset {
                id: "stored".into(),
                instrument_type: Some(InstrumentType::Bond),
                instrument_symbol: Some("BROKER-ID".into()),
                metadata: Some(metadata),
                ..Default::default()
            };
            let mut specs = vec![bond_spec_for(cusip)];
            apply_bond_aliases(&mut specs, std::slice::from_ref(&stored));
            assert_eq!(specs[0].id.as_deref(), Some("stored"));
            let mut conflict = stored.clone();
            conflict.metadata.as_mut().unwrap()["identifiers"] =
                serde_json::json!({"isin": "US912810TH14"});
            // Keep both contradictory claims even for the identifiers-only fixture.
            conflict.metadata.as_mut().unwrap()["bond"] = serde_json::json!({"isin": isin});
            let mut specs = vec![bond_spec_for(cusip)];
            apply_bond_aliases(&mut specs, &[conflict]);
            assert!(specs[0].id.is_none());
            let duplicate = Asset {
                id: "duplicate".into(),
                ..stored.clone()
            };
            apply_bond_aliases(&mut specs, &[stored, duplicate]);
            assert!(specs[0].id.is_none());
        }
        for symbols in [[cusip, isin.as_str()], [isin.as_str(), cusip]] {
            let mut specs = symbols.map(bond_spec_for);
            apply_bond_aliases(&mut specs, &[]);
            assert_eq!(specs[0].instrument_key(), specs[1].instrument_key());
        }
    }

    #[test]
    fn conflicting_batch_isins_are_not_retained_on_an_existing_cusip() {
        let cusip = "135087D27";
        let stored = Asset {
            id: "stored".into(),
            instrument_type: Some(InstrumentType::Bond),
            instrument_symbol: Some(cusip.into()),
            instrument_key: Some(format!("BOND:{cusip}")),
            ..Default::default()
        };
        let specs = ["US", "CA"].map(|country| {
            let mut spec = bond_spec_for(&crate::utils::cusip::cusip_to_isin(cusip, country));
            spec.id = Some("stored".into());
            spec
        });
        let resolutions = resolve_bond_aliases(&specs, &[stored]);
        assert!(resolutions
            .iter()
            .all(|result| result.validated_isin.is_none()));
    }

    #[test]
    fn bond_aliases_resolve_unique_existing_and_incoming_isins() {
        let cusip = "135087D27";
        let isin = crate::utils::cusip::cusip_to_isin(cusip, "CA");
        let bond = Asset {
            id: "stored-bond".into(),
            instrument_type: Some(InstrumentType::Bond),
            instrument_symbol: Some(isin.clone()),
            instrument_key: Some(format!("BOND:{isin}")),
            quote_ccy: "CAD".into(),
            ..Default::default()
        };
        let make_spec = |symbol: &str| {
            AssetSpec::market_instrument(
                symbol.into(),
                symbol.into(),
                None,
                InstrumentType::Bond,
                "USD".into(),
            )
        };

        let mut existing = vec![make_spec(cusip)];
        apply_bond_aliases(&mut existing, std::slice::from_ref(&bond));
        assert_eq!(existing[0].id.as_deref(), Some("stored-bond"));
        assert_eq!(existing[0].quote_ccy, "USD");

        let mut incoming = vec![make_spec(cusip), make_spec(&isin), make_spec(&isin)];
        apply_bond_aliases(&mut incoming, &[]);
        assert_eq!(incoming[0].instrument_key(), incoming[1].instrument_key());
        assert_eq!(
            incoming[0].instrument_key().as_deref(),
            Some(format!("BOND:{isin}").as_str())
        );

        let other_isin = crate::utils::cusip::cusip_to_isin(cusip, "US");
        let mut ambiguous = vec![make_spec(cusip), make_spec(&isin), make_spec(&other_isin)];
        apply_bond_aliases(&mut ambiguous, &[]);
        assert_eq!(ambiguous[0].instrument_symbol.as_deref(), Some(cusip));

        let conflicting = Asset {
            id: "other-bond".into(),
            instrument_symbol: Some(other_isin),
            instrument_key: None,
            ..bond.clone()
        };
        let mut ambiguous_existing = vec![make_spec(cusip)];
        apply_bond_aliases(&mut ambiguous_existing, &[bond, conflicting]);
        assert_eq!(ambiguous_existing[0].id, None);

        let exact_asset = Asset {
            id: "stored-cusip".into(),
            instrument_type: Some(InstrumentType::Bond),
            instrument_symbol: Some(cusip.into()),
            instrument_key: Some(format!("BOND:{cusip}")),
            ..Default::default()
        };
        let mut exact = vec![make_spec(cusip), make_spec(&isin)];
        apply_bond_aliases(&mut exact, &[exact_asset]);
        assert_eq!(exact[0].id.as_deref(), Some("stored-cusip"));
    }
}
