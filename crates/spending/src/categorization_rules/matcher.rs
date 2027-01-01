//! Rule-matching algorithm. Ported semantics from PR #494's category_rules matcher.

use regex::{Regex, RegexBuilder};
use rust_decimal::Decimal;

use super::model::{CategorizationRule, RuleAmountOp, RuleMatchType};
use crate::payees::PayeeDirectory;
use wealthfolio_core::activities::Activity;

#[derive(Debug, Clone)]
pub struct RuleMatch<'r> {
    pub rule: &'r CategorizationRule,
}

/// A `CategorizationRule` with its pattern pre-normalized (uppercase and
/// apostrophe-insensitive for the non-regex variants, compiled `Regex` for the
/// regex variant) and its payees resolved. Built once per rerun via
/// [`compile_rules`] so the per-activity loop avoids repeating that on every
/// comparison.
pub struct CompiledRule<'r> {
    pub rule: &'r CategorizationRule,
    pattern_text: String,
    /// The pattern is nothing but apostrophes: it is compared, unchanged,
    /// with the text as written.
    literal: bool,
    regex: Option<Regex>,
    /// The shown payees the rule sets and tests. None also for one that this
    /// device does not have: the rule then sets nothing or matches nothing.
    sets_payee: Option<String>,
    tests_payee: Option<String>,
}

impl CompiledRule<'_> {
    /// Whether the rule takes part in categorizing: not when all it does is
    /// set a payee, also one this device does not have. A rule that does
    /// nothing, such as one whose category was deleted, still takes part.
    fn in_category_pool(&self) -> bool {
        self.rule.category_id.is_some() || self.rule.payee_id.is_none()
    }
}

/// Straight, curly and backtick apostrophes. Banks send them inconsistently:
/// a charge can be pending as "DOMINO S 9996" and post as "DOMINO'S 9996".
const APOSTROPHES: [char; 4] = ['\'', '\u{2019}', '\u{2018}', '`'];

/// Text as the non-regex match types compare it: an apostrophe reads as a
/// space and a run of spaces as one space, so a rule written from the posted
/// description also matches the pending one, and the other way round. All
/// other punctuation stays literal. Returns `None` when there is nothing to
/// change.
fn loosen_apostrophes(text: &str) -> Option<String> {
    if !text.contains(APOSTROPHES.as_slice()) && !text.contains("  ") {
        return None;
    }
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        let c = if APOSTROPHES.contains(&c) { ' ' } else { c };
        if c == ' ' && out.ends_with(' ') {
            continue;
        }
        out.push(c);
    }
    Some(out)
}

/// One text field of an activity that rules test, uppercased once for the
/// non-regex match types, plus its apostrophe-insensitive form
/// ([`loosen_apostrophes`]) when that differs.
pub struct RuleText<'a> {
    raw: &'a str,
    upper: String,
    loose: Option<String>,
}

impl<'a> RuleText<'a> {
    pub fn new(raw: &'a str) -> Self {
        let upper = raw.to_uppercase();
        let loose = loosen_apostrophes(&upper);
        Self { raw, upper, loose }
    }

    /// The text the non-regex match types compare against.
    fn loose(&self) -> &str {
        self.loose.as_deref().unwrap_or(&self.upper)
    }
}

/// The text fields rules test, each matched on its own: the notes, always,
/// with a missing note read as an empty string, as rules have always seen it
/// (so a `^$` regex still matches a row without a note); and the source's
/// description and payee name, each only when the row has one. These two are
/// stored as the source gave them; they are trimmed here, as imports trimmed
/// the text when it was the note, so Exact and StartsWith rules keep
/// matching. A text equal to one before it adds nothing and is left out.
pub fn rule_texts<'a>(
    notes: Option<&'a str>,
    description: Option<&'a str>,
    imported_payee: Option<&'a str>,
) -> Vec<RuleText<'a>> {
    let mut texts = vec![RuleText::new(notes.unwrap_or(""))];
    for text in [description, imported_payee].into_iter().flatten() {
        let text = text.trim();
        if !text.is_empty() && texts.iter().all(|other| other.raw != text) {
            texts.push(RuleText::new(text));
        }
    }
    texts
}

/// What rules read of a transaction.
pub struct RuleSubject<'a> {
    pub texts: Vec<RuleText<'a>>,
    /// The payee shown for it.
    pub payee_id: Option<&'a str>,
    pub activity_type: &'a str,
    pub account_id: &'a str,
    /// Unsigned. A transaction without an amount never matches a rule that has
    /// an amount condition.
    pub amount: Option<Decimal>,
}

impl<'a> RuleSubject<'a> {
    pub fn new(
        activity: &'a Activity,
        imported_payee: Option<&'a str>,
        payee_id: Option<&'a str>,
    ) -> Self {
        Self {
            texts: rule_texts(
                activity.notes.as_deref(),
                activity.description.as_deref(),
                imported_payee,
            ),
            payee_id,
            activity_type: activity.effective_type(),
            account_id: &activity.account_id,
            amount: activity.amount.map(|amount| amount.abs()),
        }
    }
}

pub const MAX_REGEX_PATTERN_LEN: usize = 512;
const REGEX_SIZE_LIMIT_BYTES: usize = 64 * 1024;

pub fn compile_regex_pattern(pattern: &str) -> Result<Regex, regex::Error> {
    RegexBuilder::new(pattern)
        .size_limit(REGEX_SIZE_LIMIT_BYTES)
        .build()
}

/// Precompile a slice of rules: uppercase their patterns, compile regex
/// patterns and resolve their payees. Rules whose regex fails to compile are kept with `regex = None`
/// so they will simply never match (matches the previous
/// `Regex::new(...).ok()` fall-through).
pub fn compile_rules<'r>(
    rules: &'r [CategorizationRule],
    payees: &PayeeDirectory,
) -> Vec<CompiledRule<'r>> {
    let shown = |id: &Option<String>| payees.canonical_id(id.as_deref()?).map(str::to_string);
    rules
        .iter()
        .map(|rule| {
            let regex = if matches!(rule.match_type, RuleMatchType::Regex) {
                match compile_regex_pattern(&rule.pattern) {
                    Ok(re) => Some(re),
                    Err(err) => {
                        log::debug!("Categorization rule {} has invalid regex: {}", rule.id, err);
                        None
                    }
                }
            } else {
                None
            };
            let pattern_upper = rule.pattern.to_uppercase();
            // A pattern of nothing but apostrophes stays literal: loosened, it
            // would be a bare space and match almost every description. It
            // keeps matching what it matched before, an apostrophe in the text.
            let (pattern_text, literal) = match loosen_apostrophes(&pattern_upper) {
                Some(loosened) if loosened.trim().is_empty() => (pattern_upper, true),
                Some(loosened) => (loosened, false),
                None => (pattern_upper, false),
            };
            CompiledRule {
                rule,
                pattern_text,
                literal,
                regex,
                sets_payee: shown(&rule.payee_id),
                tests_payee: shown(&rule.match_payee_id),
            }
        })
        .collect()
}

/// Highest-priority match against a precompiled rule set. A rule's text
/// condition holds when it holds for any of the subject's texts
/// ([`rule_texts`]); each field is tested on its own, so Exact and StartsWith
/// keep their meaning. Regex matches against the original casing.
fn best_match<'c, 'r: 'c>(
    compiled: impl IntoIterator<Item = &'c CompiledRule<'r>>,
    subject: &RuleSubject<'_>,
) -> Option<&'c CompiledRule<'r>> {
    let RuleSubject {
        texts,
        payee_id,
        activity_type,
        account_id,
        amount,
    } = subject;
    let mut best: Option<&CompiledRule> = None;

    for c in compiled {
        let rule = c.rule;

        if !rule.is_global {
            match &rule.account_id {
                Some(rule_acc) if rule_acc == *account_id => {}
                _ => continue,
            }
        }

        if let Some(rt) = &rule.activity_type {
            if rt != *activity_type {
                continue;
            }
        }

        if let Some(op) = rule.amount_op {
            let (Some(amt), Some(value)) = (*amount, rule.amount_value) else {
                continue;
            };
            let amount_matched = match op {
                RuleAmountOp::Eq => amt == value,
                RuleAmountOp::Gt => amt > value,
                RuleAmountOp::Gte => amt >= value,
                RuleAmountOp::Lt => amt < value,
                RuleAmountOp::Lte => amt <= value,
                RuleAmountOp::Between => rule
                    .amount_value2
                    .is_some_and(|upper| amt >= value && amt <= upper),
            };
            if !amount_matched {
                continue;
            }
        }

        let any_text = |test: &dyn Fn(&RuleText) -> bool| texts.iter().any(test);
        let matched = match rule.match_type {
            RuleMatchType::Contains => any_text(&|text| {
                let s = if c.literal {
                    text.upper.as_str()
                } else {
                    text.loose()
                };
                s.contains(&c.pattern_text)
            }),
            RuleMatchType::StartsWith => any_text(&|text| {
                let s = if c.literal {
                    text.upper.as_str()
                } else {
                    text.loose()
                };
                s.starts_with(&c.pattern_text)
            }),
            RuleMatchType::Exact => any_text(&|text| {
                let s = if c.literal {
                    text.upper.as_str()
                } else {
                    text.loose()
                };
                s == c.pattern_text
            }),
            RuleMatchType::Regex => c
                .regex
                .as_ref()
                .is_some_and(|re| any_text(&|text| re.is_match(text.raw))),
            RuleMatchType::Payee => {
                c.tests_payee.is_some() && c.tests_payee.as_deref() == *payee_id
            }
        };

        if !matched {
            continue;
        }

        match best {
            None => best = Some(c),
            Some(current) if rule.priority > current.rule.priority => best = Some(c),
            _ => {}
        }
    }

    best
}

/// Whether the rule's conditions hold for the subject, whatever the other
/// rules say.
pub fn matches_rule(compiled: &CompiledRule<'_>, subject: &RuleSubject<'_>) -> bool {
    best_match(std::iter::once(compiled), subject).is_some()
}

/// The rule that wins among those that take part in categorizing, whatever
/// taxonomy its category is in.
pub fn match_compiled<'r>(
    compiled: &[CompiledRule<'r>],
    subject: &RuleSubject<'_>,
) -> Option<RuleMatch<'r>> {
    best_match(compiled.iter().filter(|c| c.in_category_pool()), subject)
        .map(|c| RuleMatch { rule: c.rule })
}

/// Select priority within the activity's cash-flow taxonomy. A rule that cannot
/// apply must not hide a compatible rule. Targetless rules retain their existing
/// priority so callers can continue reporting matches without a category target.
pub fn match_compiled_for_taxonomy<'r>(
    compiled: &[CompiledRule<'r>],
    taxonomy_id: Option<&str>,
    subject: &RuleSubject<'_>,
) -> Option<RuleMatch<'r>> {
    match_among_for_taxonomy(compiled, taxonomy_id, subject, |_| true)
}

/// [`match_compiled_for_taxonomy`] among the rules `among` keeps.
pub fn match_among_for_taxonomy<'r>(
    compiled: &[CompiledRule<'r>],
    taxonomy_id: Option<&str>,
    subject: &RuleSubject<'_>,
    among: impl Fn(&CategorizationRule) -> bool,
) -> Option<RuleMatch<'r>> {
    best_match(
        compiled.iter().filter(|candidate| {
            candidate.in_category_pool()
                && among(candidate.rule)
                && (candidate.rule.category_id.is_none()
                    || candidate.rule.taxonomy_id.is_none()
                    || candidate.rule.taxonomy_id.as_deref() == taxonomy_id)
        }),
        subject,
    )
    .map(|c| RuleMatch { rule: c.rule })
}

/// The payee set by the rule that wins among those that set one this device
/// has, whatever their category. A rule that tests the payee never sets it, so
/// this does not depend on its own result.
pub fn match_payee<'c>(
    compiled: &'c [CompiledRule<'_>],
    subject: &RuleSubject<'_>,
) -> Option<&'c str> {
    best_match(
        compiled
            .iter()
            .filter(|c| c.sets_payee.is_some() && c.rule.match_type != RuleMatchType::Payee),
        subject,
    )?
    .sets_payee
    .as_deref()
}

/// Single-shot match against an un-compiled rule slice. Convenience for the
/// rule-tester / single-activity paths where the per-call compile cost is
/// negligible. Bulk paths should use [`compile_rules`] + [`match_compiled`].
pub fn match_rules<'r>(
    rules: &'r [CategorizationRule],
    notes: &str,
    activity_type: &str,
    account_id: &str,
    amount: Option<Decimal>,
) -> Option<RuleMatch<'r>> {
    let compiled = compile_rules(rules, &PayeeDirectory::default());
    match_compiled(
        &compiled,
        &RuleSubject {
            texts: vec![RuleText::new(notes)],
            payee_id: None,
            activity_type,
            account_id,
            amount: amount.map(|d| d.abs()),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    fn rule(name: &str, pattern: &str, mt: RuleMatchType, prio: i32) -> CategorizationRule {
        CategorizationRule {
            id: name.to_string(),
            name: name.to_string(),
            pattern: pattern.to_string(),
            match_type: mt,
            taxonomy_id: Some("spending_categories".to_string()),
            category_id: Some("cat_food".to_string()),
            activity_type: None,
            amount_op: None,
            amount_value: None,
            amount_value2: None,
            priority: prio,
            is_global: true,
            account_id: None,
            payee_id: None,
            match_payee_id: None,
            preset_id: None,
            preset_rule_key: None,
            preset_version: None,
            preset_modified: false,
            created_at: Utc::now().naive_utc(),
            updated_at: Utc::now().naive_utc(),
        }
    }

    fn amount_rule(
        name: &str,
        op: RuleAmountOp,
        value: &str,
        value2: Option<&str>,
        prio: i32,
    ) -> CategorizationRule {
        let mut r = rule(name, "FOO", RuleMatchType::Contains, prio);
        r.amount_op = Some(op);
        r.amount_value = Some(value.parse().unwrap());
        r.amount_value2 = value2.map(|v| v.parse().unwrap());
        r
    }

    fn dec(s: &str) -> Option<Decimal> {
        Some(s.parse().unwrap())
    }

    #[test]
    fn contains_matches_case_insensitive() {
        let rules = vec![rule("amazon", "AMAZON", RuleMatchType::Contains, 0)];
        let m = match_rules(&rules, "amazon order #123", "WITHDRAWAL", "acct1", None).unwrap();
        assert_eq!(m.rule.id, "amazon");
    }

    #[test]
    fn higher_priority_wins() {
        let rules = vec![
            rule("a", "FOO", RuleMatchType::Contains, 1),
            rule("b", "FOO", RuleMatchType::Contains, 5),
        ];
        let m = match_rules(&rules, "FOO BAR", "WITHDRAWAL", "acct1", None).unwrap();
        assert_eq!(m.rule.id, "b");
    }

    #[test]
    fn account_scoped_rule_skipped_for_other_account() {
        let mut r = rule("scoped", "FOO", RuleMatchType::Contains, 10);
        r.is_global = false;
        r.account_id = Some("acct-other".to_string());
        let rules = vec![r];
        let m = match_rules(&rules, "FOO BAR", "WITHDRAWAL", "acct1", None);
        assert!(m.is_none());
    }

    #[test]
    fn compiled_matches_same_as_uncompiled() {
        let rules = vec![
            rule("a", "FOO", RuleMatchType::Contains, 1),
            rule("re", r"^bar.*", RuleMatchType::Regex, 2),
        ];
        let compiled = compile_rules(&rules, &PayeeDirectory::default());

        let m = match_compiled(&compiled, &subject(vec![RuleText::new("FOO X")], None)).unwrap();
        assert_eq!(m.rule.id, "a");
        let m = match_compiled(&compiled, &subject(vec![RuleText::new("barabc")], None)).unwrap();
        assert_eq!(m.rule.id, "re");
    }

    fn subject<'a>(texts: Vec<RuleText<'a>>, payee_id: Option<&'a str>) -> RuleSubject<'a> {
        RuleSubject {
            texts,
            payee_id,
            activity_type: "WITHDRAWAL",
            account_id: "acct1",
            amount: None,
        }
    }

    fn match_fields<'r>(
        rules: &'r [CategorizationRule],
        notes: Option<&str>,
        description: Option<&str>,
    ) -> Option<&'r str> {
        let compiled = compile_rules(rules, &PayeeDirectory::default());
        match_compiled(
            &compiled,
            &subject(rule_texts(notes, description, None), None),
        )
        .map(|m| m.rule.id.as_str())
    }

    #[test]
    fn a_rule_on_the_statement_text_matches_the_description_after_the_note_changes() {
        let rules = vec![rule("tesco", "TESCO", RuleMatchType::Contains, 1)];

        // Before the change the text was the note; now it is the description.
        assert_eq!(
            match_fields(&rules, Some("CARD TESCO 3021"), None),
            Some("tesco")
        );
        assert_eq!(
            match_fields(&rules, None, Some("CARD TESCO 3021")),
            Some("tesco")
        );
        assert_eq!(
            match_fields(&rules, Some("Weekly shop"), Some("CARD TESCO 3021")),
            Some("tesco")
        );
    }

    #[test]
    fn a_padded_description_matches_as_the_trimmed_note_did() {
        let exact = vec![rule("exact", "CARD TESCO", RuleMatchType::Exact, 1)];
        assert_eq!(
            match_fields(&exact, None, Some("  CARD TESCO \t")),
            Some("exact")
        );
        let anchored = vec![rule("re", r"^CARD TESCO$", RuleMatchType::Regex, 1)];
        assert_eq!(
            match_fields(&anchored, None, Some(" CARD TESCO ")),
            Some("re")
        );
    }

    #[test]
    fn each_field_is_matched_on_its_own() {
        let exact = vec![rule(
            "exact",
            "WEEKLY SHOP CARD TESCO",
            RuleMatchType::Exact,
            1,
        )];
        assert_eq!(
            match_fields(&exact, Some("Weekly shop"), Some("CARD TESCO")),
            None,
            "fields are never joined"
        );
        let starts = vec![rule("starts", "CARD", RuleMatchType::StartsWith, 1)];
        assert_eq!(
            match_fields(&starts, Some("Weekly shop"), Some("CARD TESCO")),
            Some("starts")
        );
    }

    #[test]
    fn a_row_without_a_note_still_matches_an_empty_note_rule() {
        let empty = vec![rule("empty", "^$", RuleMatchType::Regex, 1)];
        assert_eq!(match_fields(&empty, None, None), Some("empty"));
        assert_eq!(
            match_fields(&empty, None, Some("CARD TESCO")),
            Some("empty")
        );

        // A missing description is not tested as an empty string.
        let exact_empty = vec![rule("exact-empty", "", RuleMatchType::Exact, 1)];
        assert_eq!(match_fields(&exact_empty, Some("note"), None), None);
    }

    #[test]
    fn the_best_priority_wins_across_fields() {
        let rules = vec![
            rule("note-rule", "SHOP", RuleMatchType::Contains, 1),
            rule("description-rule", "TESCO", RuleMatchType::Contains, 5),
        ];
        assert_eq!(
            match_fields(&rules, Some("Weekly shop"), Some("CARD TESCO")),
            Some("description-rule")
        );
    }

    #[test]
    fn regex_matches_remain_case_sensitive_by_default() {
        let rules = vec![rule("re", r"^Coffee$", RuleMatchType::Regex, 1)];

        assert!(match_rules(&rules, "Coffee", "WITHDRAWAL", "acct1", None).is_some());
        assert!(match_rules(&rules, "COFFEE", "WITHDRAWAL", "acct1", None).is_none());
    }

    #[test]
    fn invalid_regex_never_matches_but_doesnt_crash() {
        let rules = vec![rule("bad", "(unclosed", RuleMatchType::Regex, 5)];
        let compiled = compile_rules(&rules, &PayeeDirectory::default());
        let m = match_compiled(&compiled, &subject(vec![RuleText::new("anything")], None));
        assert!(m.is_none());
    }

    fn matches_notes(pattern: &str, mt: RuleMatchType, notes: &str) -> bool {
        let rules = vec![rule("r", pattern, mt, 0)];
        match_rules(&rules, notes, "WITHDRAWAL", "acct1", None).is_some()
    }

    #[test]
    fn apostrophe_rule_matches_pending_charge_without_it() {
        // Posted: "DOMINO'S 9996". Pending: the bank sends a space instead.
        assert!(matches_notes(
            "DOMINO'S",
            RuleMatchType::Contains,
            "DOMINO'S 9996"
        ));
        assert!(matches_notes(
            "DOMINO'S",
            RuleMatchType::Contains,
            "DOMINO S 9996"
        ));
        assert!(matches_notes(
            "DOMINO'S",
            RuleMatchType::Contains,
            "Domino\u{2019}s 9996"
        ));
    }

    #[test]
    fn rule_written_without_apostrophe_matches_posted_charge() {
        assert!(matches_notes(
            "DOMINO S",
            RuleMatchType::Contains,
            "DOMINO'S 9996"
        ));
    }

    #[test]
    fn apostrophe_next_to_a_space_does_not_leave_a_double_space() {
        assert!(matches_notes(
            "O' REILLY AUTO",
            RuleMatchType::Contains,
            "O REILLY AUTO 123"
        ));
        assert!(matches_notes(
            "O REILLY AUTO",
            RuleMatchType::Contains,
            "O' REILLY  AUTO 123"
        ));
    }

    #[test]
    fn starts_with_and_exact_ignore_apostrophes_too() {
        assert!(matches_notes(
            "WENDY'S",
            RuleMatchType::StartsWith,
            "WENDY S 1234"
        ));
        assert!(!matches_notes(
            "WENDY'S",
            RuleMatchType::StartsWith,
            "TST* WENDY S"
        ));
        assert!(matches_notes("WENDY'S", RuleMatchType::Exact, "WENDY S"));
        assert!(!matches_notes(
            "WENDY'S",
            RuleMatchType::Exact,
            "WENDY S 1234"
        ));
    }

    #[test]
    fn other_punctuation_stays_literal() {
        assert!(!matches_notes(
            "AT&T",
            RuleMatchType::Contains,
            "AT T WIRELESS"
        ));
        assert!(!matches_notes(
            "AMAZON.COM",
            RuleMatchType::Contains,
            "AMAZON COM"
        ));
    }

    #[test]
    fn regex_rules_keep_apostrophes_literal() {
        assert!(matches_notes(
            "DOMINO'S",
            RuleMatchType::Regex,
            "DOMINO'S 9996"
        ));
        assert!(!matches_notes(
            "DOMINO'S",
            RuleMatchType::Regex,
            "DOMINO S 9996"
        ));
    }

    #[test]
    fn apostrophe_only_pattern_does_not_match_every_description() {
        assert!(!matches_notes(
            "'",
            RuleMatchType::Contains,
            "COFFEE SHOP 12"
        ));
        assert!(!matches_notes(
            "''",
            RuleMatchType::Contains,
            "DOMINO'S 9996"
        ));
    }

    #[test]
    fn apostrophe_only_pattern_still_matches_a_literal_apostrophe() {
        assert!(matches_notes("'", RuleMatchType::Contains, "DOMINO'S 9996"));
        assert!(matches_notes(
            "'",
            RuleMatchType::StartsWith,
            "'TIS THE SEASON"
        ));
        assert!(!matches_notes(
            "'",
            RuleMatchType::StartsWith,
            "DOMINO'S 9996"
        ));
        assert!(matches_notes("'", RuleMatchType::Exact, "'"));
        // A different apostrophe character is a different literal.
        assert!(!matches_notes(
            "'",
            RuleMatchType::Contains,
            "DOMINO\u{2019}S 9996"
        ));
    }

    #[test]
    fn empty_pattern_still_matches_everything() {
        // Amount-only rules rely on this.
        assert!(matches_notes("", RuleMatchType::Contains, "ANY TEXT"));
    }

    #[test]
    fn apostrophe_rule_matches_a_description_without_it() {
        // The note was edited; the bank's description still says the pending form.
        let rules = vec![rule("dominos", "DOMINO'S", RuleMatchType::Contains, 1)];
        assert_eq!(
            match_fields(&rules, Some("pizza night"), Some("DOMINO S 9996")),
            Some("dominos")
        );
        let rules = vec![rule("dominos", "DOMINO S", RuleMatchType::StartsWith, 1)];
        assert_eq!(
            match_fields(&rules, Some("pizza night"), Some("Domino\u{2019}s 9996")),
            Some("dominos")
        );
    }

    fn matches_amount(r: &CategorizationRule, amount: Option<Decimal>) -> bool {
        let rules = std::slice::from_ref(r);
        match_rules(rules, "FOO BAR", "WITHDRAWAL", "acct1", amount).is_some()
    }

    #[test]
    fn amount_eq_matches_exact_value_only() {
        let r = amount_rule("eq", RuleAmountOp::Eq, "10.50", None, 0);
        assert!(matches_amount(&r, dec("10.50")));
        assert!(matches_amount(&r, dec("10.5")));
        assert!(!matches_amount(&r, dec("10.49")));
        assert!(!matches_amount(&r, dec("10.51")));
    }

    #[test]
    fn amount_gt_is_strict_gte_is_inclusive() {
        let gt = amount_rule("gt", RuleAmountOp::Gt, "100", None, 0);
        assert!(matches_amount(&gt, dec("100.01")));
        assert!(!matches_amount(&gt, dec("100")));
        assert!(!matches_amount(&gt, dec("99.99")));

        let gte = amount_rule("gte", RuleAmountOp::Gte, "100", None, 0);
        assert!(matches_amount(&gte, dec("100")));
        assert!(matches_amount(&gte, dec("100.01")));
        assert!(!matches_amount(&gte, dec("99.99")));
    }

    #[test]
    fn amount_lt_is_strict_lte_is_inclusive() {
        let lt = amount_rule("lt", RuleAmountOp::Lt, "100", None, 0);
        assert!(matches_amount(&lt, dec("99.99")));
        assert!(!matches_amount(&lt, dec("100")));
        assert!(!matches_amount(&lt, dec("100.01")));

        let lte = amount_rule("lte", RuleAmountOp::Lte, "100", None, 0);
        assert!(matches_amount(&lte, dec("100")));
        assert!(matches_amount(&lte, dec("99.99")));
        assert!(!matches_amount(&lte, dec("100.01")));
    }

    #[test]
    fn amount_between_is_inclusive_both_ends() {
        let r = amount_rule("between", RuleAmountOp::Between, "45", Some("55"), 0);
        assert!(matches_amount(&r, dec("45")));
        assert!(matches_amount(&r, dec("50")));
        assert!(matches_amount(&r, dec("55")));
        assert!(!matches_amount(&r, dec("44.99")));
        assert!(!matches_amount(&r, dec("55.01")));
    }

    #[test]
    fn amount_zero_compares_normally() {
        let eq = amount_rule("eq0", RuleAmountOp::Eq, "0", None, 0);
        assert!(matches_amount(&eq, dec("0")));
        let lte = amount_rule("lte0", RuleAmountOp::Lte, "0", None, 0);
        assert!(matches_amount(&lte, dec("0")));
    }

    #[test]
    fn missing_activity_amount_never_matches_amount_rule() {
        let r = amount_rule("gt", RuleAmountOp::Gt, "0", None, 0);
        assert!(!matches_amount(&r, None));
        // ...but a rule without an amount condition still matches.
        let plain = rule("plain", "FOO", RuleMatchType::Contains, 0);
        assert!(matches_amount(&plain, None));
    }

    #[test]
    fn amount_rule_missing_value_never_matches() {
        let mut r = amount_rule("broken", RuleAmountOp::Gt, "1", None, 0);
        r.amount_value = None;
        assert!(!matches_amount(&r, dec("100")));
    }

    #[test]
    fn between_missing_upper_bound_never_matches() {
        let r = amount_rule("half", RuleAmountOp::Between, "10", None, 0);
        assert!(!matches_amount(&r, dec("10")));
    }

    #[test]
    fn negative_amount_is_compared_unsigned() {
        let r = amount_rule("between", RuleAmountOp::Between, "40", Some("60"), 0);
        assert!(matches_amount(&r, dec("-50")));
    }

    #[test]
    fn amount_gate_is_anded_with_text_and_type_gates() {
        let r = amount_rule("combo", RuleAmountOp::Gte, "100", None, 0);
        // Amount matches, text doesn't.
        assert!(match_rules(
            std::slice::from_ref(&r),
            "NO MATCH HERE",
            "WITHDRAWAL",
            "acct1",
            dec("150")
        )
        .is_none());
        // Text matches, amount doesn't (covered by matches_amount negatives too).
        assert!(!matches_amount(&r, dec("50")));

        let mut typed = amount_rule("typed", RuleAmountOp::Gte, "100", None, 0);
        typed.activity_type = Some("DEPOSIT".to_string());
        // Amount + text match, activity type doesn't.
        assert!(!matches_amount(&typed, dec("150")));
    }

    #[test]
    fn amount_gate_filters_before_priority_selection() {
        let high = amount_rule("high", RuleAmountOp::Gte, "1000", None, 10);
        let low = rule("low", "FOO", RuleMatchType::Contains, 1);
        let rules = vec![high, low];
        // Below the high-priority rule's threshold, the low-priority rule wins.
        let m = match_rules(&rules, "FOO BAR", "WITHDRAWAL", "acct1", dec("50")).unwrap();
        assert_eq!(m.rule.id, "low");
        // At the threshold, the high-priority rule wins.
        let m = match_rules(&rules, "FOO BAR", "WITHDRAWAL", "acct1", dec("1000")).unwrap();
        assert_eq!(m.rule.id, "high");
    }

    // ----- payees ----------------------------------------------------------

    /// Payees "a", "b" and "old", which is merged into "a".
    fn payees() -> PayeeDirectory {
        let payee = |id: &str| crate::payees::Payee {
            id: id.into(),
            name: id.into(),
            normalized_name: id.into(),
            brand_key: None,
            icon: None,
            color: None,
            created_at: Default::default(),
            updated_at: Default::default(),
        };
        PayeeDirectory::new(
            ["a", "b", "old"].map(payee).to_vec(),
            &[crate::payees::PayeeMerge {
                source_id: "old".into(),
                target_id: "a".into(),
            }],
        )
    }

    fn setting(mut rule: CategorizationRule, payee: &str) -> CategorizationRule {
        rule.payee_id = Some(payee.into());
        rule
    }

    fn without_category(mut rule: CategorizationRule) -> CategorizationRule {
        rule.category_id = None;
        rule
    }

    fn payee_is(id: &str, payee: &str, priority: i32) -> CategorizationRule {
        let mut rule = rule(id, "", RuleMatchType::Payee, priority);
        rule.match_payee_id = Some(payee.into());
        rule
    }

    /// The categories of rules without payees, as they were chosen before
    /// rules had them.
    #[test]
    fn rules_without_payees_choose_as_before() {
        fn before<'r>(
            rules: &'r [CategorizationRule],
            taxonomy: Option<&str>,
            text: &str,
        ) -> Option<&'r str> {
            let mut best: Option<&CategorizationRule> = None;
            for rule in rules {
                let fits = taxonomy == Some("*")
                    || rule.category_id.is_none()
                    || rule.taxonomy_id.is_none()
                    || rule.taxonomy_id.as_deref() == taxonomy;
                if fits
                    && text.to_uppercase().contains(&rule.pattern)
                    && best.is_none_or(|best| rule.priority > best.priority)
                {
                    best = Some(rule);
                }
            }
            best.map(|rule| rule.id.as_str())
        }
        let in_taxonomy = |id: &str, pattern: &str, taxonomy: &str, priority| {
            let mut rule = rule(id, pattern, RuleMatchType::Contains, priority);
            rule.taxonomy_id = Some(taxonomy.into());
            rule
        };
        let mut no_taxonomy = rule("no_taxonomy", "SHOP", RuleMatchType::Contains, 3);
        no_taxonomy.taxonomy_id = None;
        let mut no_target = without_category(in_taxonomy("no_target", "CAFE", "gone", 7));
        no_target.taxonomy_id = None;
        let rules = vec![
            in_taxonomy("income", "CAFE", "income_sources", 9),
            no_target,
            without_category(in_taxonomy(
                "category_deleted",
                "BAKERY",
                "income_sources",
                8,
            )),
            in_taxonomy("spending", "CAFE", "spending_categories", 5),
            in_taxonomy("tie_first", "BAKERY", "spending_categories", 2),
            in_taxonomy("tie_second", "BAKERY", "spending_categories", 2),
            no_taxonomy,
        ];
        let compiled = compile_rules(&rules, &payees());
        for text in ["cafe", "cafe shop", "bakery", "bakery shop", "shop", "bank"] {
            let row = subject(vec![RuleText::new(text)], Some("a"));
            for taxonomy in [
                None,
                Some("spending_categories"),
                Some("income_sources"),
                Some("savings_categories"),
            ] {
                let now = match_compiled_for_taxonomy(&compiled, taxonomy, &row);
                assert_eq!(
                    now.map(|m| m.rule.id.as_str()),
                    before(&rules, taxonomy, text),
                    "{text} {taxonomy:?}"
                );
            }
            let any = match_compiled(&compiled, &row).map(|m| m.rule.id.as_str());
            assert_eq!(any, before(&rules, Some("*"), text), "{text}");
        }
    }

    /// A rule that only sets a payee never hides a category rule, also when
    /// the payee is gone. A rule with both acts in each pass, whatever the
    /// taxonomy of its category. One without any action keeps its place.
    #[test]
    fn each_pass_picks_its_own_rule() {
        let contains = |id: &str, priority| rule(id, "CAFE", RuleMatchType::Contains, priority);
        let found = |rules: &[CategorizationRule]| {
            let compiled = compile_rules(rules, &payees());
            let row = subject(vec![RuleText::new("Cafe")], None);
            let spending = Some("spending_categories");
            (
                match_compiled_for_taxonomy(&compiled, spending, &row)
                    .map(|m| m.rule.id.to_string()),
                match_payee(&compiled, &row).map(str::to_string),
            )
        };
        let some = |text: &str| Some(text.to_string());

        for payee in ["a", "gone"] {
            let payee_only = setting(without_category(contains("payee_only", 9)), payee);
            let shown = (payee == "a").then(|| "a".to_string());
            assert_eq!(
                found(&[payee_only.clone(), contains("category", 1)]),
                (some("category"), shown.clone())
            );
            let compiled_only = [payee_only];
            let compiled = compile_rules(&compiled_only, &payees());
            let row = subject(vec![RuleText::new("Cafe")], None);
            assert!(match_compiled(&compiled, &row).is_none());
            assert_eq!(match_payee(&compiled, &row), shown.as_deref());
        }

        let mut both = setting(contains("both", 5), "b");
        assert_eq!(
            found(&[both.clone(), contains("category", 1)]),
            (some("both"), some("b"))
        );
        both.taxonomy_id = Some("income_sources".into());
        assert_eq!(
            found(&[both, contains("category", 1)]),
            (some("category"), some("b"))
        );

        // A missing payee is skipped, a merged one is the one shown.
        assert_eq!(
            found(&[
                setting(contains("gone", 9), "gone"),
                setting(contains("old", 1), "old"),
            ]),
            (some("gone"), some("a"))
        );
        assert_eq!(
            found(&[
                without_category(contains("no_action", 9)),
                contains("category", 1),
            ]),
            (some("no_action"), None)
        );
    }

    /// Both the rule's payee and the row's are compared as they are shown. A
    /// rule whose payee is gone matches nothing, also not a row without one,
    /// and its unused pattern matches no text.
    #[test]
    fn a_payee_rule_matches_the_payee_shown() {
        let matches = |tested: &str, shown: Option<&str>| {
            let rules = [payee_is("r", tested, 1)];
            let compiled = compile_rules(&rules, &payees());
            let row = subject(vec![RuleText::new("")], shown);
            assert_eq!(match_payee(&compiled, &row), None);
            match_compiled(&compiled, &row).is_some()
        };
        assert!(matches("a", Some("a")));
        assert!(matches("old", Some("a")), "a rule of a merged payee");
        assert!(!matches("b", Some("a")));
        assert!(!matches("a", None));
        assert!(!matches("gone", None));
        assert!(!matches("gone", Some("gone")));

        let mut narrowed = payee_is("r", "a", 1);
        narrowed.activity_type = Some("DEPOSIT".into());
        let rules = [narrowed];
        let compiled = compile_rules(&rules, &payees());
        assert!(match_compiled(&compiled, &subject(vec![], Some("a"))).is_none());
        let rules = [payee_is("r", "a", 1)];
        let unread = compile_rules(&rules, &PayeeDirectory::default());
        assert!(match_compiled(&unread, &subject(vec![], Some("a"))).is_none());
    }
}
