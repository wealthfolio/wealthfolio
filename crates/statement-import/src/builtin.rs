//! The built-in importers: Rust code for one source each. Unlike the generic
//! mapper, they need no configuration, so they can be offered when their
//! `detect` matches.

use crate::wealthsimple::WealthsimpleImporter;
use crate::{StatementImporter, StatementInput};

static WEALTHSIMPLE: WealthsimpleImporter = WealthsimpleImporter;

static IMPORTERS: [&(dyn StatementImporter + Sync); 1] = [&WEALTHSIMPLE];

/// The built-in importer with this id.
pub fn importer(id: &str) -> Option<&'static (dyn StatementImporter + Sync)> {
    IMPORTERS
        .iter()
        .copied()
        .find(|importer| importer.id() == id)
}

/// The ids of the built-in importers whose signature the input carries.
/// Detection only proposes; the caller decides which one runs.
pub fn detect(input: &StatementInput<'_>) -> Vec<&'static str> {
    IMPORTERS
        .iter()
        .filter(|importer| importer.detect(input))
        .map(|importer| importer.id())
        .collect()
}
