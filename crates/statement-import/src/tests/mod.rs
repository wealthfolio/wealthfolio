//! Ports of the frontend's unit tests for the code this crate replaces. Each
//! test keeps the name of the TypeScript test it ports, with a comment naming
//! the file and the `it` title, and asserts only on the fields this crate
//! produces (account resolution, validation, currency defaulting and the
//! payload conversion stay in TypeScript).

use chrono::{NaiveDate, NaiveDateTime};

use crate::generic::{GenericMapper, GenericMapperConfig};
use crate::{Interpretation, StatementDate, StatementImporter, StatementInput, StatementTable};

mod dates;
mod generic;
mod numbers;
mod ofx;
mod symbols;

/// Stands in for `new Date()` in the TypeScript tests: two-digit years and
/// fields a pattern leaves out are read from it.
pub(super) fn reference() -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2026, 12, 4)
        .unwrap()
        .and_hms_opt(12, 0, 0)
        .unwrap()
}

/// A wall-clock date, as the TypeScript tests built with `new Date(y, m, d)`.
pub(super) fn local(y: i32, m: u32, d: u32, h: u32, mi: u32, s: u32) -> Option<StatementDate> {
    Some(StatementDate::Local(
        NaiveDate::from_ymd_opt(y, m, d)
            .unwrap()
            .and_hms_opt(h, mi, s)
            .unwrap(),
    ))
}

/// An instant, from RFC 3339 text.
pub(super) fn instant(text: &str) -> Option<StatementDate> {
    Some(StatementDate::Instant(text.parse().unwrap()))
}

/// Runs the generic mapper over a table. `config` is the template JSON as the
/// frontend sends it; it is read from text so activity mappings keep their
/// document order.
pub(super) fn interpret(headers: &[&str], rows: &[&[&str]], config: &str) -> Interpretation {
    let config: GenericMapperConfig = serde_json::from_str(config).unwrap();
    let headers: Vec<String> = headers.iter().map(|h| h.to_string()).collect();
    let rows: Vec<Vec<String>> = rows
        .iter()
        .map(|row| row.iter().map(|cell| cell.to_string()).collect())
        .collect();
    GenericMapper::new(config, reference()).interpret(&StatementInput::Table(StatementTable {
        headers: &headers,
        rows: &rows,
    }))
}
