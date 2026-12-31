//! Spans for SQL statements, without the values they carry.

use std::fmt::{self, Write};
use std::sync::Arc;

use diesel::connection::{Instrumentation, InstrumentationEvent};
use wealthfolio_core::trace::{
    in_trace,
    tracing::{field, span_enabled, trace_span, Level, Span},
    TRACE_TARGET,
};

use super::DatabaseOwner;

/// Longer statements, usually long `IN (?, ?, …)` lists, are cut here.
const MAX_SQL_BYTES: usize = 2048;

/// What diesel's `DebugQuery` prints between a statement and its bind values.
const BINDS_MARKER: &str = " -- binds: ";

/// The instrumentation of one pooled connection: traces its statements, and
/// holds database ownership until the connection is closed.
///
/// r2d2 drops the customizer, and its ownership, before the pool's idle
/// connections, and can do so on one of its own workers. diesel drops a
/// connection's instrumentation only after closing its SQLite handle, so this
/// releases ownership after the close, on whichever thread performs it.
/// Without it, deletion, maintenance or process exit could proceed while a
/// connection is still closing; at exit that races SQLCipher's cleanup.
pub(super) struct PooledInstrumentation {
    _owner: Option<Arc<DatabaseOwner>>,
    /// Off until the connection is set up, so its key statement is never seen.
    trace_statements: bool,
    statement: Option<Span>,
}

impl PooledInstrumentation {
    pub(super) fn during_setup(owner: Option<Arc<DatabaseOwner>>) -> Self {
        Self {
            _owner: owner,
            trace_statements: false,
            statement: None,
        }
    }

    pub(super) fn ready(owner: Option<Arc<DatabaseOwner>>) -> Self {
        Self {
            trace_statements: true,
            ..Self::during_setup(owner)
        }
    }
}

impl Instrumentation for PooledInstrumentation {
    fn on_connection_event(&mut self, event: InstrumentationEvent<'_>) {
        match event {
            InstrumentationEvent::StartQuery { query, .. } => {
                self.statement = (self.trace_statements
                    && span_enabled!(target: TRACE_TARGET, Level::TRACE)
                    && in_trace())
                .then(|| statement_span(query))
                .flatten();
            }
            InstrumentationEvent::FinishQuery { error, .. } => {
                if let Some(span) = self.statement.take() {
                    // Not the error's text: SQLite can quote values in it.
                    if error.is_some() {
                        span.record("otel.status_code", "ERROR");
                    }
                }
            }
            _ => {}
        }
    }
}

fn statement_span(query: &dyn fmt::Display) -> Option<Span> {
    let sql = statement_text(query);
    // r2d2 checks every connection it hands out with this.
    if sql == "SELECT ?" {
        return None;
    }
    let summary = summary(&sql);
    Some(trace_span!(
        target: TRACE_TARGET,
        "db.query",
        otel.name = summary,
        otel.kind = "client",
        otel.status_code = field::Empty,
        db.system.name = "sqlite",
        db.query.text = sql,
    ))
}

/// The statement with every literal replaced by `?` and no bind values.
fn statement_text(query: &dyn fmt::Display) -> String {
    let mut text = StatementText(String::new());
    // An error only means that the writer has all it wants.
    let _ = write!(text, "{query}");
    mask_literals(&text.0)
}

/// Stops a `DebugQuery` before it formats any bind value.
struct StatementText(String);

impl Write for StatementText {
    fn write_str(&mut self, part: &str) -> fmt::Result {
        // The marker can start in an earlier part, but only just before this one.
        let mut from = self.0.len().saturating_sub(BINDS_MARKER.len());
        while !self.0.is_char_boundary(from) {
            from -= 1;
        }
        self.0.push_str(part);
        if let Some(marker) = self.0[from..].find(BINDS_MARKER) {
            self.0.truncate(from + marker);
            return Err(fmt::Error);
        }
        if self.0.len() > MAX_SQL_BYTES {
            let mut end = MAX_SQL_BYTES;
            while !self.0.is_char_boundary(end) {
                end -= 1;
            }
            self.0.truncate(end);
            return Err(fmt::Error);
        }
        Ok(())
    }
}

/// Replaces string and number literals with `?`, drops comments and collapses
/// white space. Double-quoted text is masked too: SQLite reads it as a string
/// when no such column exists.
fn mask_literals(sql: &str) -> String {
    let mut masked = String::with_capacity(sql.len());
    let mut chars = sql.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' | '"' => {
                while let Some(inner) = chars.next() {
                    // A doubled quote is an escaped one.
                    if inner == c && chars.next_if_eq(&c).is_none() {
                        break;
                    }
                }
                masked.push('?');
            }
            '-' if chars.peek() == Some(&'-') => while chars.next_if(|c| *c != '\n').is_some() {},
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut previous = ' ';
                for inner in chars.by_ref() {
                    if previous == '*' && inner == '/' {
                        break;
                    }
                    previous = inner;
                }
            }
            c if c.is_whitespace() => {
                if !masked.is_empty() && !masked.ends_with(' ') {
                    masked.push(' ');
                }
            }
            c if c.is_ascii_digit() && !masked.ends_with(is_identifier) => {
                while chars
                    .next_if(|c| c.is_ascii_alphanumeric() || *c == '.')
                    .is_some()
                {}
                // `?1` is a numbered parameter.
                if !masked.ends_with('?') {
                    masked.push('?');
                }
            }
            c => masked.push(c),
        }
    }
    masked.truncate(masked.trim_end().len());
    masked
}

fn is_identifier(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '`'
}

/// A short name such as `SELECT quotes`: the operation and its first table,
/// unless that name was masked.
fn summary(sql: &str) -> String {
    let mut words = sql
        .split(|c: char| !is_identifier(c) && !matches!(c, '?' | '.'))
        .filter(|word| !word.is_empty());
    let operation = words.next().unwrap_or("SQL").to_ascii_uppercase();
    let before_table = match operation.as_str() {
        "SELECT" | "DELETE" | "WITH" => "FROM",
        "INSERT" | "REPLACE" => "INTO",
        "UPDATE" => {
            return with_table(operation, words.next());
        }
        _ => return operation,
    };
    let table = words
        .skip_while(|word| !word.eq_ignore_ascii_case(before_table))
        .nth(1);
    with_table(operation, table)
}

fn with_table(operation: String, table: Option<&str>) -> String {
    // The last part of `schema`.`table`.
    match table.and_then(|name| name.rsplit('.').next()) {
        Some("?") | None => operation,
        Some(table) => format!("{operation} {}", table.trim_matches('`')),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use diesel::prelude::*;

    #[test]
    fn bind_values_are_never_formatted() {
        use crate::schema::accounts::dsl::*;
        let query = accounts
            .filter(name.eq("Secret Savings"))
            .filter(id.eq_any(vec!["acct-1", "acct-2"]))
            .select(id);
        let text = statement_text(&diesel::debug_query::<diesel::sqlite::Sqlite, _>(&query));
        assert!(text.starts_with("SELECT `accounts`.`id` FROM `accounts` WHERE"));
        for value in ["Secret", "acct", "binds"] {
            assert!(!text.contains(value), "{text}");
        }
        assert_eq!(summary(&text), "SELECT accounts");
    }

    #[test]
    fn a_marker_split_across_writes_still_ends_the_statement() {
        let mut text = StatementText(String::new());
        assert!(text.write_str("SELECT 'é' -- bi").is_ok());
        assert!(text.write_str("nds: [\"secret\"]").is_err());
        assert_eq!(text.0, "SELECT 'é'");
    }

    #[test]
    fn literals_and_comments_are_masked() {
        for (sql, expected) in [
            ("SELECT 1", "SELECT ?"),
            ("SELECT  a1,\n t.b2 FROM t", "SELECT a1, t.b2 FROM t"),
            (
                "UPDATE t SET n = 'it''s 12' WHERE x > -1234.56e7",
                "UPDATE t SET n = ? WHERE x > -?",
            ),
            ("PRAGMA key = \"x'00ff'\"", "PRAGMA key = ?"),
            ("ATTACH '/a b' AS s KEY 'k", "ATTACH ? AS s KEY ?"),
            ("SELECT a -- it's 5\nFROM t /* 'x' 9 */", "SELECT a FROM t"),
            ("SELECT ?1, ?23", "SELECT ?, ?"),
        ] {
            assert_eq!(mask_literals(sql), expected);
        }
    }

    #[test]
    fn a_long_statement_cut_inside_a_literal_stays_masked() {
        let sql = format!("SELECT * FROM t WHERE n = '{}'", "7é".repeat(MAX_SQL_BYTES));
        assert_eq!(statement_text(&sql), "SELECT * FROM t WHERE n = ?");
    }

    #[test]
    fn summaries_name_the_operation_and_table() {
        for (sql, expected) in [
            ("BEGIN IMMEDIATE", "BEGIN"),
            (
                "INSERT OR IGNORE INTO `lots` (`id`) VALUES (?)",
                "INSERT lots",
            ),
            ("UPDATE `quotes` SET a = ?", "UPDATE quotes"),
            ("DELETE FROM quotes", "DELETE quotes"),
            ("DELETE FROM ? WHERE ? = ?", "DELETE"),
            ("UPDATE ? SET a = ?", "UPDATE"),
            ("SELECT a FROM `main`.`quotes`", "SELECT quotes"),
            ("UPDATE main.quotes SET a = ?", "UPDATE quotes"),
            ("SELECT a FROM main.?", "SELECT"),
            ("SELECT ?", "SELECT"),
            ("", "SQL"),
        ] {
            assert_eq!(summary(sql), expected);
        }
    }
}
