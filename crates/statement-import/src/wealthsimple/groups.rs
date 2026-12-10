//! Decisions that take more than one row: money moved between the user's own
//! accounts, and corporate actions and corrections read with the units around
//! them.

use std::collections::{BTreeMap, HashMap};
use std::sync::LazyLock;

use regex::Regex;

use super::Columns;
use crate::symbols::normalize_label;
use crate::{js, SkipReason};

/// What the rows around a row decide for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Decision {
    /// One side of money moved between two of the user's accounts.
    InternalTransfer,
    /// A split; the ratio as written for review (`4`, `0.5`).
    Split(String),
    Skip(SkipReason),
}

/// The cells the decisions read, per row.
struct Fact<'r> {
    date: &'r str,
    time: &'r str,
    account: &'r str,
    symbol: &'r str,
    currency: &'r str,
    activity_type: String,
    sub_type: String,
    quantity: Option<f64>,
    amount: Option<f64>,
    fx_rate: Option<f64>,
}

impl Fact<'_> {
    /// When the row happened, as text that sorts in time order.
    fn at(&self) -> (&str, &str) {
        (self.date, self.time)
    }

    fn is_money_movement(&self) -> bool {
        self.activity_type == "MONEYMOVEMENT" && self.amount.is_some_and(|a| a != 0.0)
    }

    fn is_corporate_action(&self) -> bool {
        matches!(
            self.activity_type.as_str(),
            "CORPORATEACTION" | "LEGACYCORPORATEACTION"
        )
    }

    /// A correction of units, not of cash.
    fn is_units_correction(&self) -> bool {
        self.activity_type == "CORRECTION" && self.sub_type == "ANOMALY"
    }

    /// Rows whose quantity is units of the security; on the others (income,
    /// tax, cash) the export repeats the amount there.
    fn counts_units(&self) -> bool {
        !self.symbol.is_empty()
            && matches!(
                self.activity_type.as_str(),
                "TRADE"
                    | "BUY"
                    | "SELL"
                    | "INTERNALSECURITYTRANSFER"
                    | "SECURITYTRANSFER"
                    | "CRYPTOSTAKINGREWARD"
                    | "STAKINGREWARD"
                    | "CORRECTION"
                    | "CORPORATEACTION"
                    | "LEGACYCORPORATEACTION"
                    | "OPTIONEXERCISE"
            )
    }
}

static FX_RATE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"FX Rate: ([0-9]+(?:\.[0-9]+)?)").expect("static pattern"));

fn number(text: &str) -> Option<f64> {
    let text = js::trim(text);
    if text.is_empty() || text == "-" {
        return None;
    }
    js::number(text)
}

fn facts<'r>(columns: &Columns, rows: &'r [Vec<String>]) -> Vec<Fact<'r>> {
    rows.iter()
        .map(|row| Fact {
            date: columns.text(row, "effective_date"),
            time: columns.text(row, "effective_time"),
            account: columns.text(row, "account_id"),
            symbol: columns.text(row, "symbol"),
            currency: columns.text(row, "currency"),
            activity_type: normalize_label(columns.text(row, "activity_type")),
            sub_type: normalize_label(columns.text(row, "activity_sub_type")),
            quantity: number(columns.text(row, "quantity")),
            amount: number(columns.text(row, "net_cash_amount")),
            fx_rate: FX_RATE
                .captures(columns.description(row))
                .and_then(|captures| captures.get(1))
                .and_then(|rate| rate.as_str().parse::<f64>().ok())
                .filter(|rate| *rate > 0.0),
        })
        .collect()
}

/// The decisions for the rows that take others to read.
pub(super) fn decide(columns: &Columns, rows: &[Vec<String>]) -> HashMap<usize, Decision> {
    let facts = facts(columns, rows);
    let mut decisions = HashMap::new();
    pair_internal_transfers(&facts, &mut decisions);
    read_unit_groups(&facts, &mut decisions);
    decisions
}

/// The export writes money moved between two of the user's accounts as a
/// withdrawal from one and a deposit into another at the same second: the
/// same amount, or across currencies the amount at the stated FX rate. When
/// the withdrawals and deposits that match each other are as many on each
/// side, every one is one side of such a move, whichever pairs with which.
/// Core's linker pairs those in one currency; a move across currencies stays
/// internal but unlinked. More of one side means one of them came from or
/// went elsewhere, so none is read as internal.
fn pair_internal_transfers(facts: &[Fact<'_>], decisions: &mut HashMap<usize, Decision>) {
    let movements: Vec<usize> = (0..facts.len())
        .filter(|&index| facts[index].is_money_movement() && !facts[index].account.is_empty())
        .collect();
    let sides = |out: usize, into: usize| {
        let (out_fact, in_fact) = (&facts[out], &facts[into]);
        out_fact.at() == in_fact.at()
            && out_fact.account != in_fact.account
            && out_fact.amount.is_some_and(|a| a < 0.0)
            && in_fact.amount.is_some_and(|a| a > 0.0)
            && amounts_match(out_fact, in_fact)
    };
    for &start in &movements {
        if decisions.contains_key(&start) || facts[start].amount.is_some_and(|a| a > 0.0) {
            continue;
        }
        // The withdrawals and deposits that match each other, from this one.
        let (mut outs, mut ins) = (vec![start], Vec::new());
        let mut grew = true;
        while grew {
            grew = false;
            for &other in &movements {
                let joins_ins = !ins.contains(&other) && outs.iter().any(|&out| sides(out, other));
                let joins_outs =
                    !outs.contains(&other) && ins.iter().any(|&into| sides(other, into));
                if joins_ins {
                    ins.push(other);
                    grew = true;
                } else if joins_outs {
                    outs.push(other);
                    grew = true;
                }
            }
        }
        if !ins.is_empty() && ins.len() == outs.len() {
            for index in outs.into_iter().chain(ins) {
                decisions.insert(index, Decision::InternalTransfer);
            }
        }
    }
}

fn amounts_match(out: &Fact<'_>, into: &Fact<'_>) -> bool {
    let (Some(sent), Some(received)) = (out.amount.map(f64::abs), into.amount) else {
        return false;
    };
    if out.currency.eq_ignore_ascii_case(into.currency) {
        return (sent - received).abs() < 0.005;
    }
    let Some(rate) = out.fx_rate.or(into.fx_rate) else {
        return false;
    };
    let close = |value: f64| (value - received).abs() <= received * 0.01;
    close(sent * rate) || close(sent / rate)
}

/// Corporate actions and unit corrections state the units they add or take
/// away, per security, account and day. Rows that cancel out change nothing
/// and are left out. A corporate action that changes the units is a split
/// when the units held before it, from the file's own rows, give a ratio a
/// split states (4, 1/2) within the rounding of fractional shares. The split
/// keeps the exact ratio the units give, so the units after it are the ones
/// the broker wrote.
fn read_unit_groups(facts: &[Fact<'_>], decisions: &mut HashMap<usize, Decision>) {
    let mut groups: BTreeMap<(bool, &str, &str, &str), Vec<usize>> = BTreeMap::new();
    for (index, fact) in facts.iter().enumerate() {
        let corporate = fact.is_corporate_action();
        if (corporate || fact.is_units_correction())
            && !fact.symbol.is_empty()
            && fact.quantity.is_some()
            && !decisions.contains_key(&index)
        {
            groups
                .entry((corporate, fact.date, fact.account, fact.symbol))
                .or_default()
                .push(index);
        }
    }

    for ((corporate, _, account, symbol), indexes) in groups {
        let change: f64 = indexes.iter().filter_map(|&i| facts[i].quantity).sum();
        let scale = indexes
            .iter()
            .filter_map(|&i| facts[i].quantity)
            .fold(0.0_f64, |max, q| max.max(q.abs()));
        if change.abs() <= scale * 1e-9 {
            for index in indexes {
                decisions.insert(index, Decision::Skip(SkipReason::CancelsOut));
            }
            continue;
        }
        if !corporate {
            continue;
        }
        let first = indexes
            .iter()
            .map(|&i| facts[i].at())
            .min()
            .expect("a group has rows");
        let held: f64 = facts
            .iter()
            .filter(|fact| {
                fact.account == account
                    && fact.symbol == symbol
                    && fact.counts_units()
                    && fact.at() < first
            })
            .filter_map(|fact| fact.quantity)
            .sum();
        if held <= 0.0 {
            continue;
        }
        let ratio = (held + change) / held;
        if !is_split_ratio(ratio) {
            continue;
        }
        let ratio = decimal_text(ratio);
        let split_row = indexes
            .iter()
            .copied()
            .find(|&i| facts[i].quantity.is_some_and(|q| q > 0.0))
            .unwrap_or(indexes[0]);
        for index in indexes {
            let decision = if index == split_row {
                Decision::Split(ratio.clone())
            } else {
                Decision::Skip(SkipReason::CombinedIntoSplit)
            };
            decisions.insert(index, decision);
        }
    }
}

/// Whether a split states the ratio, within rounding of fractional shares:
/// n for 1 or 1 for n up to 100, or n for d up to 10 (3 for 2).
fn is_split_ratio(ratio: f64) -> bool {
    ratio.is_finite()
        && ratio > 0.0
        && (1..=100_u32).any(|denominator| {
            let numerator = (ratio * f64::from(denominator)).round();
            let stated = (denominator == 1 && numerator <= 100.0)
                || numerator == 1.0
                || (numerator <= 10.0 && denominator <= 10);
            let exact = numerator / f64::from(denominator);
            stated && numerator >= 1.0 && ((ratio - exact) / ratio).abs() <= 1e-4
        })
}

/// A number as review shows it: up to 10 decimals, without trailing zeros.
fn decimal_text(value: f64) -> String {
    let text = format!("{value:.10}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

#[cfg(test)]
mod tests {
    use super::{decimal_text, is_split_ratio};

    #[test]
    fn a_split_states_its_ratio_within_fractional_share_rounding() {
        for ratio in [4.0, 0.5, 0.500_001_5, 1.5, 20.0, 0.04] {
            assert!(is_split_ratio(ratio), "{ratio}");
        }
        for ratio in [3.7, 1.234_567, 0.0, f64::NAN] {
            assert!(!is_split_ratio(ratio), "{ratio}");
        }
        assert_eq!(decimal_text(4.0), "4");
        assert_eq!(decimal_text(0.500_001_541_283_272_4), "0.5000015413");
    }
}
