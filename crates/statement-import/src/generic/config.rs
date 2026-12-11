//! The template configuration the generic mapper reads. Field names follow the
//! stored template format (`fieldMappings`, `activityMappings`, ...), which
//! this lot does not change.

use std::collections::HashMap;
use std::fmt;
use std::marker::PhantomData;

use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer};

/// A column mapping: one header, or fallback headers where the first
/// non-blank cell wins.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum FieldMapping {
    Single(String),
    Fallback(Vec<String>),
}

/// The listing a template remembers for a symbol.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SymbolMappingMeta {
    #[serde(default)]
    pub exchange_mic: Option<String>,
    #[serde(default)]
    pub symbol_name: Option<String>,
    #[serde(default)]
    pub quote_ccy: Option<String>,
    #[serde(default)]
    pub instrument_type: Option<String>,
    #[serde(default)]
    pub quote_mode: Option<String>,
    #[serde(default)]
    pub provider_id: Option<String>,
    #[serde(default)]
    pub provider_symbol: Option<String>,
}

/// A JSON object read in document order. Activity mappings are searched in
/// order: when two types list the same label, the first one wins, as it did
/// with JavaScript's `Object.entries`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrderedMap<T>(Vec<(String, T)>);

impl<T> Default for OrderedMap<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T> OrderedMap<T> {
    pub fn iter(&self) -> impl Iterator<Item = (&str, &T)> {
        self.0.iter().map(|(key, value)| (key.as_str(), value))
    }
}

impl<T> FromIterator<(String, T)> for OrderedMap<T> {
    fn from_iter<I: IntoIterator<Item = (String, T)>>(iter: I) -> Self {
        let mut map = Self::default();
        for (key, value) in iter {
            map.insert(key, value);
        }
        map
    }
}

impl<T> OrderedMap<T> {
    /// A repeated key keeps its first position and takes the later value.
    fn insert(&mut self, key: String, value: T) {
        match self.0.iter_mut().find(|(existing, _)| *existing == key) {
            Some(entry) => entry.1 = value,
            None => self.0.push((key, value)),
        }
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for OrderedMap<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct OrderedVisitor<T>(PhantomData<T>);

        impl<'de, T: Deserialize<'de>> Visitor<'de> for OrderedVisitor<T> {
            type Value = OrderedMap<T>;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("an object")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<Self::Value, A::Error> {
                let mut map = OrderedMap::default();
                while let Some((key, value)) = access.next_entry::<String, T>()? {
                    map.insert(key, value);
                }
                Ok(map)
            }
        }

        deserializer.deserialize_map(OrderedVisitor(PhantomData))
    }
}

fn auto() -> String {
    "auto".to_string()
}

/// The parse settings the mapper reads. A missing value means "auto", as in
/// the import wizard's defaults.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParseSettings {
    #[serde(default = "auto")]
    pub date_format: String,
    #[serde(default = "auto")]
    pub decimal_separator: String,
    #[serde(default = "auto")]
    pub thousands_separator: String,
}

impl Default for ParseSettings {
    fn default() -> Self {
        Self {
            date_format: auto(),
            decimal_separator: auto(),
            thousands_separator: auto(),
        }
    }
}

/// Everything the generic mapper needs from a template and the mapping step.
/// Null values are accepted wherever the frontend may send them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenericMapperConfig {
    #[serde(default)]
    pub field_mappings: HashMap<String, Option<FieldMapping>>,
    #[serde(default)]
    pub activity_mappings: OrderedMap<Option<Vec<String>>>,
    #[serde(default)]
    pub symbol_mappings: HashMap<String, Option<String>>,
    #[serde(default)]
    pub symbol_mapping_meta: HashMap<String, Option<SymbolMappingMeta>>,
    #[serde(default)]
    pub parse_config: ParseSettings,
    /// Row indexes the user left out in the mapping step.
    #[serde(default)]
    pub skipped_row_indexes: Vec<usize>,
    /// Transaction-only import profiles leave symbol, ISIN, quantity, unit
    /// price and instrument type unread.
    #[serde(default)]
    pub ignore_asset_fields: bool,
}
