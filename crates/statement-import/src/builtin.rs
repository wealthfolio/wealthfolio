//! The built-in importers: Rust code for one source each. Unlike the generic
//! mapper, they need no configuration, so they can be offered when their
//! `detect` matches.

use crate::schwab::SchwabImporter;
use crate::wealthsimple::WealthsimpleImporter;
use crate::{StatementImporter, StatementInput};

static WEALTHSIMPLE: WealthsimpleImporter = WealthsimpleImporter;
static SCHWAB: SchwabImporter = SchwabImporter;

static IMPORTERS: [&(dyn StatementImporter + Sync); 2] = [&WEALTHSIMPLE, &SCHWAB];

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

/// How many title lines a built-in importer's source writes above the header
/// of the file these records start; `0` when none recognizes them.
pub fn title_rows(records: &[Vec<String>]) -> usize {
    IMPORTERS
        .iter()
        .map(|importer| importer.title_rows(records))
        .find(|rows| *rows > 0)
        .unwrap_or(0)
}

/// A file from a built-in importer's source that the importer doesn't read:
/// the importer's id and the code naming what the file is.
pub fn unsupported(input: &StatementInput<'_>) -> Option<(&'static str, &'static str)> {
    IMPORTERS.iter().find_map(|importer| {
        importer
            .unsupported(input)
            .map(|kind| (importer.id(), kind))
    })
}
