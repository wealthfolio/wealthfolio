//! Timing spans that a host may export, such as the web server's opt-in
//! OpenTelemetry support (`docs/self-host/tracing.md`).
//!
//! Only spans with [`TRACE_TARGET`] are ever exported, and log lines never are.
//! They describe work, not data: use fixed names, counts and flags. Never add
//! amounts, names, identifiers or error messages.
//!
//! Hosts without a `tracing` subscriber, such as the desktop app, create no
//! child spans.

pub use tracing;

/// The target that marks a span as safe to export.
pub const TRACE_TARGET: &str = "wealthfolio_trace";

/// Whether the innermost span around the caller is an exportable one.
pub fn in_trace() -> bool {
    tracing::Span::current()
        .metadata()
        .is_some_and(|metadata| metadata.target() == TRACE_TARGET)
}

/// A span for one step of a traced operation. Outside a traced operation it is
/// disabled, so work nobody asked to trace doesn't start traces of its own.
#[macro_export]
macro_rules! child_span {
    ($name:literal $($fields:tt)*) => {
        if $crate::trace::in_trace() {
            $crate::trace::tracing::debug_span!(
                target: $crate::trace::TRACE_TARGET,
                $name $($fields)*
            )
        } else {
            $crate::trace::tracing::Span::none()
        }
    };
}
