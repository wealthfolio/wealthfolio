//! The brand catalog: one data file bundled with the app. Only the resulting
//! brand key is stored, on the payee; the catalog itself is never in the
//! database and the frontend has no copy.

use std::collections::HashMap;
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

use super::normalize_payee_name;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Brand {
    pub key: String,
    pub name: String,
    /// Other names that match, beside `name`.
    #[serde(default, skip_serializing)]
    pub names: Vec<String>,
    /// A ticker symbol whose bundled logo is used, or the path of an image
    /// bundled for the brand. None until it has one.
    #[serde(default)]
    pub logo: Option<String>,
}

static CATALOG: LazyLock<Vec<Brand>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../seeds/brands.json")).unwrap_or_else(|e| {
        log::warn!("Failed to parse the brand catalog: {e}");
        Vec::new()
    })
});

/// Each brand by its names, as names are compared. Built once: bank text is
/// matched against it for every transaction without a payee.
static BY_NAME: LazyLock<HashMap<String, &'static Brand>> = LazyLock::new(|| {
    let mut by_name = HashMap::new();
    for brand in CATALOG.iter() {
        for name in std::iter::once(&brand.name).chain(&brand.names) {
            by_name.entry(normalize_payee_name(name)).or_insert(brand);
        }
    }
    by_name
});

pub fn all() -> &'static [Brand] {
    &CATALOG
}

pub fn find(key: &str) -> Option<&'static Brand> {
    CATALOG.iter().find(|brand| brand.key == key)
}

/// The brand whose name this is. Whole names only: raw bank text such as
/// `NETFLIX.COM 866-579` is not a brand's name.
pub fn match_name(name: &str) -> Option<&'static Brand> {
    BY_NAME.get(&normalize_payee_name(name)).copied()
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::path::Path;

    use super::*;

    #[test]
    fn keys_and_names_belong_to_one_brand() {
        assert!(!all().is_empty(), "the catalog parses");
        let mut keys = HashSet::new();
        let mut names = HashSet::new();
        for brand in all() {
            assert!(keys.insert(&brand.key), "{}", brand.key);
            let own: HashSet<String> = std::iter::once(&brand.name)
                .chain(&brand.names)
                .map(|name| normalize_payee_name(name))
                .collect();
            for name in own {
                assert!(!name.is_empty());
                assert!(names.insert(name.clone()), "{name} is in two brands");
            }
        }
    }

    #[test]
    fn every_logo_names_a_bundled_image() {
        let logos =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/frontend/public/ticker-logos");
        let files: HashSet<String> = std::fs::read_dir(&logos)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        for brand in all() {
            if let Some(logo) = &brand.logo {
                assert!(files.contains(&format!("{logo}.png")), "{logo}");
            }
        }
    }

    #[test]
    fn only_whole_names_match() {
        assert_eq!(match_name(" NETFLIX ").unwrap().key, "netflix");
        assert_eq!(match_name("netflix.com").unwrap().key, "netflix");
        assert!(match_name("NETFLIX.COM 866-579").is_none());
        assert!(match_name("").is_none());
        assert!(find("not-a-brand").is_none());
    }
}
