//! Number grounding: every figure in the reply must come from the turn.
//!
//! A figure is grounded when the user's prompt, a tool call's arguments or a
//! successful tool result holds the same value, rounded to the decimals the
//! reply shows. A figure followed by `%` may also be a result's fraction
//! times 100 (0.0523 shown as 5.23%). Signs are ignored. Whole numbers below
//! 10 are skipped, since replies count rows and number list items.
//!
//! The check is opt-in per case: a sum or difference the model works out
//! from tool numbers fails it, and so does an abbreviated amount (5.8K).
//! It does not say a figure is the right one, only that it was not invented;
//! keep a rubric for that.

use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::Value;

use super::trace::ToolTrace;

/// Whole numbers below this are not checked.
const SMALL_COUNT: f64 = 10.0;

/// Digits with optional `,` thousands groups and an optional decimal part,
/// then an optional `%`. A decimal may start at the dot (`$.50`), unless the
/// dot follows a word character or another dot (`v1.2.10`, `about...50`).
static NUMBER: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?:^|[^\w.])(\.\d+%?)|(\d{1,3}(?:,\d{3})+(?:\.\d+)?%?|\d+(?:\.\d+)?%?)")
        .expect("valid number regex")
});

/// A number as the reply shows it.
#[derive(Debug, Clone, PartialEq)]
struct Figure {
    text: String,
    value: f64,
    decimals: i32,
    percent: bool,
}

fn figures(text: &str) -> Vec<Figure> {
    NUMBER
        .captures_iter(text)
        .filter_map(|found| {
            let raw = found.get(1).or_else(|| found.get(2))?.as_str();
            let percent = raw.ends_with('%');
            let digits = raw.trim_end_matches('%').replace(',', "");
            let decimals = digits
                .split_once('.')
                .map_or(0, |(_, fraction)| fraction.len() as i32);
            digits.parse::<f64>().ok().map(|value| Figure {
                text: raw.to_string(),
                value,
                decimals,
                percent,
            })
        })
        .collect()
}

/// Every number in `value`: JSON numbers, and numbers written inside
/// strings such as dates.
fn collect_numbers(value: &Value, out: &mut Vec<f64>) {
    match value {
        Value::Number(number) => out.extend(number.as_f64().map(f64::abs)),
        Value::String(text) => out.extend(figures(text).into_iter().map(|f| f.value)),
        Value::Array(items) => items.iter().for_each(|item| collect_numbers(item, out)),
        Value::Object(map) => map.values().for_each(|item| collect_numbers(item, out)),
        Value::Bool(_) | Value::Null => {}
    }
}

/// True when `source` rounds to `figure` at the figure's decimals. The
/// allowance covers binary rounding only: it scales with the values, but never
/// reaches the next figure at the shown precision.
fn rounds_to(source: f64, figure: &Figure) -> bool {
    let half_step = 0.5 * 10f64.powi(-figure.decimals);
    let rounding = (4.0 * f64::EPSILON * source.max(figure.value)).min(half_step / 2.0);
    (source - figure.value).abs() <= half_step + rounding
}

/// Figures in the reply that no number from the prompt, the tool arguments
/// or a successful tool result accounts for, in reply order.
pub fn ungrounded_figures(prompt: &str, trace: &ToolTrace) -> Vec<String> {
    let mut sources: Vec<f64> = figures(prompt).into_iter().map(|f| f.value).collect();
    let mut results: Vec<f64> = Vec::new();
    for call in &trace.tool_calls {
        collect_numbers(&call.args, &mut sources);
        if let Some(result) = trace.tool_results.get(&call.id).filter(|r| r.success) {
            collect_numbers(&result.data, &mut results);
        }
    }

    let mut missing: Vec<String> = Vec::new();
    for figure in figures(&trace.final_text) {
        if figure.decimals == 0 && figure.value < SMALL_COUNT {
            continue;
        }
        let grounded = sources
            .iter()
            .chain(&results)
            .any(|&source| rounds_to(source, &figure))
            || (figure.percent
                && results
                    .iter()
                    .any(|&fraction| rounds_to(fraction * 100.0, &figure)));
        if !grounded && !missing.contains(&figure.text) {
            missing.push(figure.text);
        }
    }
    missing
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live_evals::trace::{CapturedToolCall, CapturedToolResult};
    use serde_json::json;
    use std::collections::HashMap;

    fn trace(args: Value, result: Value, success: bool, reply: &str) -> ToolTrace {
        ToolTrace {
            tool_calls: vec![CapturedToolCall {
                id: "call-1".to_string(),
                name: "get_spending_insight".to_string(),
                args,
            }],
            tool_results: HashMap::from([(
                "call-1".to_string(),
                CapturedToolResult {
                    success,
                    data: result,
                    error: None,
                },
            )]),
            final_text: reply.to_string(),
            ..ToolTrace::default()
        }
    }

    fn insight() -> Value {
        json!({
            "period": {"start": "2026-01-01", "end": "2026-12-31"},
            "spent": 412.5,
            "totalSpent": 1234567.891,
            "twr": 0.05234,
            "change": -85.2,
        })
    }

    #[test]
    fn figures_from_the_tools_pass_in_any_shown_precision() {
        for reply in [
            "You spent $412.50 at Amazon.",
            "You spent 412.5 USD at Amazon.",
            "About $413 at Amazon.",
            "Total spending was $1,234,567.89.",
            "Total spending was 1234568.",
            "Your return was 5.23%, or 5.2%.",
            "Spending fell by 85.20 since 2026-01-01.",
            "Between 2026-01-01 and 2026-12-31 you spent 412.50.",
            "You have 3 payees; 1. Amazon 2. Costco.",
            "You asked about 2025: nothing then.",
        ] {
            let trace = trace(json!({}), insight(), true, reply);
            assert_eq!(
                ungrounded_figures("How much did I spend in 2025 and 2026?", &trace),
                Vec::<String>::new(),
                "{reply}"
            );
        }
    }

    #[test]
    fn invented_or_misread_figures_fail() {
        let cases = [
            ("You spent $412.75 at Amazon.", vec!["412.75"]),
            ("You spent $395.20 in total.", vec!["395.20"]),
            ("Your return was 5.3%.", vec!["5.3%"]),
            // A fraction only counts as a percentage when the reply says %.
            ("Your return was 5.23.", vec!["5.23"]),
            ("Amazon and Costco together: 497.70.", vec!["497.70"]),
            ("You hold 15 shares worth 2,400.", vec!["15", "2,400"]),
            ("In 2024 you spent 412.50.", vec!["2024"]),
        ];
        for (reply, expected) in cases {
            let trace = trace(json!({}), insight(), true, reply);
            assert_eq!(ungrounded_figures("", &trace), expected, "{reply}");
        }
    }

    #[test]
    fn a_leading_dot_decimal_is_one_figure() {
        let source = || json!({"fee": 0.5});
        for reply in ["A $.50 fee.", "A fee of .5.", "It is 50%."] {
            let trace = trace(json!({}), source(), true, reply);
            assert!(ungrounded_figures("", &trace).is_empty(), "{reply}");
        }
        let trace = trace(json!({}), source(), true, "A .7% fee, then $.75.");
        assert_eq!(ungrounded_figures("", &trace), vec![".7%", ".75"]);

        // A dot inside a longer token does not start a decimal.
        let texts =
            |text: &str| -> Vec<String> { figures(text).into_iter().map(|f| f.text).collect() };
        assert_eq!(
            texts("v1.2.10 about...50 BRK.50"),
            ["1.2", "10", "50", "50"]
        );
    }

    #[test]
    fn tolerance_stays_below_the_shown_precision() {
        let check = |result: f64, reply: &str| {
            let trace = trace(json!({}), json!({ "value": result }), true, reply);
            ungrounded_figures("", &trace).is_empty()
        };
        assert!(check(0.0, "0.0000000000"));
        assert!(!check(0.0, "0.0000000001"));
        assert!(check(100.0, "100.0000000000000"));
        assert!(!check(100.0, "100.0000000000001"));
        // Halves round up even though the binary values miss the half-step.
        assert!(check(2.675, "2.68"));
        assert!(check(1234567.885, "1,234,567.89"));
    }

    #[test]
    fn only_a_tool_result_fraction_grounds_a_percentage() {
        let from_prompt = ToolTrace {
            final_text: "That is 50%.".to_string(),
            ..ToolTrace::default()
        };
        assert_eq!(ungrounded_figures("Compare 0.5", &from_prompt), vec!["50%"]);
        assert!(ungrounded_figures("Compare 50%", &from_prompt).is_empty());

        let from_args = trace(json!({"ratio": 0.5}), json!({}), true, "That is 50%.");
        assert_eq!(ungrounded_figures("", &from_args), vec!["50%"]);
    }

    #[test]
    fn a_failed_tool_result_grounds_nothing_but_its_arguments_do() {
        let failed = trace(
            json!({"startDate": "2026-01-01"}),
            json!({"spent": 412.5}),
            false,
            "You spent 412.50 since 2026.",
        );
        assert_eq!(ungrounded_figures("", &failed), vec!["412.50"]);
    }

    #[test]
    fn a_reply_without_figures_has_nothing_ungrounded() {
        let trace = trace(json!({}), json!({}), true, "I don't see any AAPL position.");
        assert!(ungrounded_figures("What's my AAPL position?", &trace).is_empty());
    }
}
