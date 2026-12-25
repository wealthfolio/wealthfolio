use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::PoisonError;

use crate::cash_activities::model::{CashFlowBucket, TransferLinkStatus};
use crate::cash_activities::{CashActivity, CashActivityServiceTrait};
use anyhow::Result;
use tokio::sync::Mutex;
use wealthfolio_core::activities::ActivityType;

use rust_decimal::Decimal;

use super::learning::{mostly_chosen, CategoryVotes};
use super::matcher::{
    compile_regex_pattern, compile_rules, match_among_for_taxonomy, match_compiled,
    match_compiled_for_taxonomy, match_payee, matches_rule, CompiledRule, RuleSubject,
    MAX_REGEX_PATTERN_LEN,
};
use super::model::{
    CategorizationRule, NewCategorizationRule, RuleAmountOp, RuleMatchType, RuleOffer,
    RuleOfferText, RulePreview, RulePreviewRow, UpdateCategorizationRule,
};
use super::presets::{self, ImportPresetResult, RemovePresetResult, RulePresetSummary};
use super::traits::CategorizationRulesRepositoryTrait;
use crate::activity_assignments::{
    ActivityTaxonomyAssignmentService, NewActivityTaxonomyAssignment,
};
use crate::error::SpendingError;
use crate::payees::{
    accepts_automatic_payee, bank_text, is_transfer_text, merchant_pattern, normalize_payee_name,
    suggested_payee, ActivityPayee, ActivityPayees, AutomaticPayee, AutomaticPayeeAssignment,
    PayeeDirectory, PayeeHistory, PayeeRepositoryTrait, SuggestedPayee, PAYEE_SOURCE_IMPORT,
    PAYEE_SOURCE_RULE,
};

pub struct CategorizationRulesService {
    repo: Arc<dyn CategorizationRulesRepositoryTrait>,
    cash_service: Arc<dyn CashActivityServiceTrait>,
    assignment_service: Arc<ActivityTaxonomyAssignmentService>,
    payees: Arc<dyn PayeeRepositoryTrait>,
    /// Serializes reruns against each other. Current manual/split protection
    /// is enforced independently inside the shared assignment writer.
    rerun_lock: Arc<Mutex<()>>,
    /// The accounts of the run after a rule change that is waiting for
    /// `rerun_lock`, if one is. It reads the rules once it has the lock, so it
    /// covers the changes made while it waits, over all their accounts.
    rule_change_run_waiting: std::sync::Mutex<Option<Vec<String>>>,
}

/// What a payee pass writes.
#[derive(Default)]
struct PayeePlan {
    /// The payees found for the rows that accept one in the run's mode.
    assignments: Vec<AutomaticPayeeAssignment>,
    /// The payees found for rows whose payee a rule set and no rule sets any
    /// more, in its place, in either mode.
    replacements: Vec<AutomaticPayeeAssignment>,
    /// The other such rows: they are left without a payee.
    cleared: Vec<String>,
}

impl PayeePlan {
    fn is_empty(&self) -> bool {
        self.assignments.is_empty() && self.replacements.is_empty() && self.cleared.is_empty()
    }
}

/// What a run reads: the rows in scope, the rules, and the rows' payees. No
/// payees when they cannot be read; the rows are then categorized without.
struct RuleRun {
    activities: Vec<CashActivity>,
    /// The rows of the other opted-in accounts. They only vote for a payee's
    /// usual category; a run writes to its own accounts.
    history: Vec<CashActivity>,
    rules: Vec<CategorizationRule>,
    payees: Option<ActivityPayees>,
}

impl RuleRun {
    fn compiled_rules(&self) -> Vec<CompiledRule<'_>> {
        let no_payees = PayeeDirectory::default();
        let payees = self.payees.as_ref().map(|payees| &payees.directory);
        compile_rules(&self.rules, payees.unwrap_or(&no_payees))
    }

    fn subject<'a>(&'a self, row: &'a CashActivity) -> RuleSubject<'a> {
        let id = &row.activity.id;
        let payees = self.payees.as_ref();
        RuleSubject::new(
            &row.activity,
            payees.and_then(|payees| payees.imported_name(id)),
            payees
                .and_then(|payees| payees.payee(id))
                .map(|payee| payee.id.as_str()),
        )
    }

    /// The payees as the plan would leave them, and how many rows that
    /// changes. One that would be created is none here: no rule can name it
    /// yet.
    fn project_payees(&mut self, plan: PayeePlan) -> usize {
        let Some(payees) = &mut self.payees else {
            return 0;
        };
        let mut changed = 0;
        for activity_id in plan.cleared {
            if let Some(link) = payees.links.get_mut(&activity_id) {
                link.payee_id = None;
                link.source = PAYEE_SOURCE_IMPORT.to_string();
                changed += 1;
            }
        }
        for AutomaticPayeeAssignment { activity_id, payee } in
            plan.assignments.into_iter().chain(plan.replacements)
        {
            let source = payee.source().to_string();
            let payee_id = match payee {
                AutomaticPayee::Rule(id) | AutomaticPayee::History(id) => Some(id),
                AutomaticPayee::Named(name) => payees
                    .directory
                    .find_by_name(&name)
                    .map(|payee| payee.id.clone()),
            };
            let shown = payees.payee(&activity_id).map(|payee| payee.id.as_str());
            let new = payee_id
                .as_deref()
                .map(|id| payees.directory.canonical_id(id));
            if new != Some(shown) {
                changed += 1;
            }
            let link = payees.links.entry(activity_id.clone());
            let link = link.or_insert_with(|| ActivityPayee {
                activity_id,
                payee_id: None,
                imported_name: None,
                source: String::new(),
                subscription_id: None,
            });
            link.payee_id = payee_id;
            link.source = source;
        }
        changed
    }
}

impl CategorizationRulesService {
    pub fn new(
        repo: Arc<dyn CategorizationRulesRepositoryTrait>,
        cash_service: Arc<dyn CashActivityServiceTrait>,
        assignment_service: Arc<ActivityTaxonomyAssignmentService>,
        payees: Arc<dyn PayeeRepositoryTrait>,
    ) -> Self {
        Self {
            repo,
            cash_service,
            assignment_service,
            payees,
            rerun_lock: Arc::new(Mutex::new(())),
            rule_change_run_waiting: std::sync::Mutex::new(None),
        }
    }

    pub async fn list(&self) -> Result<Vec<CategorizationRule>> {
        self.repo.list().await
    }
    pub async fn get(&self, id: &str) -> Result<Option<CategorizationRule>> {
        self.repo.get(id).await
    }
    pub async fn create(&self, mut new_rule: NewCategorizationRule) -> Result<CategorizationRule> {
        validate_rule_scope(new_rule.is_global, new_rule.account_id.as_deref())?;
        validate_new_rule_condition(&new_rule)?;
        // Normalize before validating: values without an operator are dropped,
        // and only `between` keeps an upper value.
        if new_rule.amount_op.is_none() {
            new_rule.amount_value = None;
            new_rule.amount_value2 = None;
        } else if new_rule.amount_op != Some(RuleAmountOp::Between) {
            new_rule.amount_value2 = None;
        }
        validate_rule_amount(
            new_rule.amount_op,
            new_rule.amount_value,
            new_rule.amount_value2,
        )?;
        self.repo.create(new_rule).await
    }
    pub async fn update(
        &self,
        id: &str,
        mut patch: UpdateCategorizationRule,
    ) -> Result<CategorizationRule> {
        // Resolve the post-patch (is_global, account_id) and reject contradictions.
        let existing = self
            .repo
            .get(id)
            .await?
            .ok_or_else(|| SpendingError::NotFound {
                entity: "Rule",
                id: id.to_string(),
            })?;
        let new_global = patch.is_global.unwrap_or(existing.is_global);
        let new_account = match &patch.account_id {
            Some(opt) => opt.clone(),
            None => existing.account_id.clone(),
        };
        validate_rule_scope(new_global, new_account.as_deref())?;
        let new_match_type = patch.match_type.unwrap_or(existing.match_type);
        let new_pattern = patch
            .pattern
            .as_deref()
            .unwrap_or(existing.pattern.as_str());
        validate_rule_pattern(&new_match_type, new_pattern)?;
        if let Some(activity_type) = &patch.activity_type {
            validate_rule_activity_type(activity_type.as_deref())?;
        }

        // Resolve the post-patch amount condition, normalize it (clearing the
        // operator clears both values; only `between` keeps an upper value),
        // then validate the result.
        let eff_op = patch.amount_op.unwrap_or(existing.amount_op);
        let mut eff_value = patch.amount_value.unwrap_or(existing.amount_value);
        let mut eff_value2 = patch.amount_value2.unwrap_or(existing.amount_value2);
        if eff_op.is_none() {
            if eff_value.is_some() {
                patch.amount_value = Some(None);
                eff_value = None;
            }
            if eff_value2.is_some() {
                patch.amount_value2 = Some(None);
                eff_value2 = None;
            }
        } else if eff_op != Some(RuleAmountOp::Between) && eff_value2.is_some() {
            patch.amount_value2 = Some(None);
            eff_value2 = None;
        }
        validate_rule_amount(eff_op, eff_value, eff_value2)?;
        self.repo.update(id, patch).await
    }
    pub async fn delete(&self, id: &str) -> Result<()> {
        self.repo.delete(id).await
    }

    pub async fn update_reviewed(
        &self,
        expected: CategorizationRule,
        proposed: NewCategorizationRule,
    ) -> Result<CategorizationRule> {
        if proposed.id.as_deref() != Some(expected.id.as_str())
            || proposed.preset_id != expected.preset_id
            || proposed.preset_rule_key != expected.preset_rule_key
            || proposed.preset_version != expected.preset_version
        {
            return Err(SpendingError::InvalidInput {
                message: "Rule identity and provenance must be preserved".into(),
            }
            .into());
        }
        validate_rule_input(&proposed)?;
        let patch = UpdateCategorizationRule {
            name: Some(proposed.name),
            pattern: Some(proposed.pattern),
            match_type: Some(proposed.match_type),
            taxonomy_id: Some(proposed.taxonomy_id),
            category_id: Some(proposed.category_id),
            activity_type: Some(proposed.activity_type),
            amount_op: Some(proposed.amount_op),
            amount_value: Some(proposed.amount_value),
            amount_value2: Some(proposed.amount_value2),
            priority: Some(proposed.priority),
            is_global: Some(proposed.is_global),
            account_id: Some(proposed.account_id),
            payee_id: Some(proposed.payee_id),
            match_payee_id: Some(proposed.match_payee_id),
        };
        self.repo.update_reviewed(expected, patch).await
    }
    pub async fn delete_reviewed(&self, expected: CategorizationRule) -> Result<()> {
        self.repo.delete_reviewed(expected).await
    }

    /// Atomically create-or-update the rule identified by `new_rule.id`.
    /// Unlike `create`/`update`, callers must supply an explicit id — this is
    /// meant for callers (e.g. the addon bridge) that derive a stable id up
    /// front and need create-or-update to be race-free against itself,
    /// including when the same id is submitted twice in quick succession.
    ///
    /// These callers do not know payees: they can set neither payee field, the
    /// payee an existing rule sets is kept, and an existing rule that matches
    /// a payee is not theirs to replace.
    pub async fn upsert(&self, mut new_rule: NewCategorizationRule) -> Result<CategorizationRule> {
        if new_rule.match_type == RuleMatchType::Payee
            || new_rule.payee_id.is_some()
            || new_rule.match_payee_id.is_some()
        {
            return Err(SpendingError::InvalidInput {
                message: "A rule's payees can only be edited in Wealthfolio".into(),
            }
            .into());
        }
        validate_rule_scope(new_rule.is_global, new_rule.account_id.as_deref())?;
        validate_new_rule_condition(&new_rule)?;
        if new_rule.amount_op.is_none() {
            new_rule.amount_value = None;
            new_rule.amount_value2 = None;
        } else if new_rule.amount_op != Some(RuleAmountOp::Between) {
            new_rule.amount_value2 = None;
        }
        validate_rule_amount(
            new_rule.amount_op,
            new_rule.amount_value,
            new_rule.amount_value2,
        )?;
        self.repo.upsert(new_rule).await
    }

    /// Re-run all rules against existing activities. Returns count of activities
    /// matched by a rule (a rule that fires counts toward the total even when it
    /// has no category target to write — matches the prior count semantics).
    /// Filters to the provided account ids when non-empty (typically the spending accounts).
    ///
    /// `only_uncategorized=true` skips activities that already have any activity-scope
    /// assignment (spending_categories or income_sources). Default safe behavior.
    /// `only_uncategorized=false` overwrites existing rule/ai/history/import-sourced
    /// assignments with the new rule target.
    ///
    /// **Manual categorizations (`source = "manual"`) are always preserved**, in
    /// both modes. A user's explicit choice should never be wiped by a rule re-run.
    ///
    /// Payees are set first, in the same mode: only on rows without one, or
    /// also over those a rule or an import set. A failure there is logged and
    /// does not keep the rows from being categorized.
    ///
    /// In both modes, an uncategorized row no rule matched then gets the
    /// category the user keeps choosing for its payee in any opted-in account
    /// ([`super::learning::CategoryVotes`]), unless the payees failed.
    pub async fn rerun_all(
        &self,
        account_ids: &[String],
        only_uncategorized: bool,
    ) -> Result<usize> {
        Ok(self
            .rerun_detailed(account_ids, only_uncategorized)
            .await?
            .matched)
    }
    pub async fn rerun_detailed(
        &self,
        account_ids: &[String],
        only_uncategorized: bool,
    ) -> Result<super::model::CategorizationRunSummary> {
        if account_ids.is_empty() {
            return Ok(Default::default());
        }
        let _guard = self.rerun_lock.lock().await;
        self.rerun_locked(account_ids, only_uncategorized).await
    }

    /// The run after rules were created, edited or deleted, over these
    /// accounts, as [`Self::rerun_detailed`] with only uncategorized rows. None
    /// when such a run is already waiting: that one sees this change too, and
    /// takes these accounts, so creating many rules at once runs the rules once
    /// more, not once each.
    pub async fn rerun_after_rule_change(
        &self,
        account_ids: &[String],
    ) -> Result<Option<super::model::CategorizationRunSummary>> {
        if account_ids.is_empty() {
            return Ok(None);
        }
        {
            let mut waiting = self.waiting_rule_change_run();
            if let Some(waiting) = waiting.as_mut() {
                for id in account_ids {
                    if !waiting.contains(id) {
                        waiting.push(id.clone());
                    }
                }
                return Ok(None);
            }
            *waiting = Some(account_ids.to_vec());
        }
        let _guard = self.rerun_lock.lock().await;
        // Changes from here on wait for a run of their own.
        let account_ids = self.waiting_rule_change_run().take().unwrap_or_default();
        self.rerun_locked(&account_ids, true).await.map(Some)
    }

    fn waiting_rule_change_run(&self) -> std::sync::MutexGuard<'_, Option<Vec<String>>> {
        // Nothing panics while it is held.
        self.rule_change_run_waiting
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    async fn rerun_locked(
        &self,
        account_ids: &[String],
        only_uncategorized: bool,
    ) -> Result<super::model::CategorizationRunSummary> {
        let mut run = self.load_run(account_ids, true).await?;
        let mut learn = true;
        let mut payees_changed = 0;
        match self.assign_payees(&run, !only_uncategorized).await {
            Ok(Some(changed)) => {
                payees_changed = changed;
                run.payees = self.load_payees(&run).await;
            }
            Ok(None) => {}
            Err(err) => {
                log::error!("Could not set payees, categorizing by the stored ones: {err}");
                learn = false;
            }
        }
        let plan = plan_rerun(&run, learn);
        let mut decisions = self
            .assignment_service
            .apply_rules_detailed(plan.by_rule, only_uncategorized)
            .await?;
        decisions.add(
            self.assignment_service
                .apply_rules_detailed(plan.learned, true)
                .await?,
        );
        decisions.incompatible = plan.incompatible;
        decisions.without_target = plan.without_target;
        Ok(super::model::CategorizationRunSummary {
            matched: plan.matched,
            payees_changed,
            decisions,
        })
    }
    pub async fn preview_rerun(
        &self,
        account_ids: &[String],
        only_uncategorized: bool,
    ) -> Result<super::model::CategorizationRunSummary> {
        if account_ids.is_empty() {
            return Ok(Default::default());
        }
        let mut run = self.load_run(account_ids, true).await?;
        let mut learn = true;
        let mut payees_changed = 0;
        match self.plan_payees(&run, !only_uncategorized).await {
            Ok(plan) => payees_changed = run.project_payees(plan),
            Err(err) => {
                log::error!("Could not find payees, previewing the stored ones: {err}");
                learn = false;
            }
        }
        let plan = plan_rerun(&run, learn);
        let mut decisions = self
            .assignment_service
            .preview_rules(plan.by_rule, only_uncategorized)
            .await?;
        decisions.add(
            self.assignment_service
                .preview_rules(plan.learned, true)
                .await?,
        );
        decisions.incompatible = plan.incompatible;
        decisions.without_target = plan.without_target;
        Ok(super::model::CategorizationRunSummary {
            matched: plan.matched,
            payees_changed,
            decisions,
        })
    }

    /// What a rule not yet saved would match among the accounts'
    /// transactions, read as a re-run reads them. Writes nothing. The payees
    /// it names need not exist yet: one typed as a new name is sent as none.
    pub async fn preview_rule(
        &self,
        account_ids: &[String],
        draft: NewCategorizationRule,
    ) -> Result<RulePreview> {
        validate_rule_draft(&draft)?;
        if account_ids.is_empty() {
            return Ok(RulePreview::default());
        }
        let run = self
            .load_preview_run(account_ids, names_payee(&draft))
            .await?;
        let rule = [draft_rule(draft)];
        let no_payees = PayeeDirectory::default();
        let directory = run
            .payees
            .as_ref()
            .map_or(&no_payees, |payees| &payees.directory);
        let compiled = compile_rules(&rule, directory);
        let sets = rule[0]
            .payee_id
            .as_deref()
            .and_then(|id| directory.canonical_id(id));

        let mut preview = RulePreview::default();
        let mut matched: Vec<(&CashActivity, Option<&str>)> = Vec::new();
        for row in &run.activities {
            let subject = run.subject(row);
            if !matches_rule(&compiled[0], &subject) {
                continue;
            }
            preview.count_match(&run, row, &rule[0], subject.payee_id, sets);
            matched.push((row, subject.payee_id));
        }
        matched.sort_by_key(|(row, _)| std::cmp::Reverse(row.activity.activity_date));
        preview.examples = matched
            .into_iter()
            .take(RULE_PREVIEW_EXAMPLES)
            .map(|(row, payee_id)| {
                let activity = &row.activity;
                let imported = run
                    .payees
                    .as_ref()
                    .and_then(|payees| payees.imported_name(&activity.id));
                RulePreviewRow {
                    activity_id: activity.id.clone(),
                    date: activity.activity_date,
                    text: bank_text(
                        imported,
                        activity.description.as_deref(),
                        activity.notes.as_deref(),
                    )
                    .map(|text| text.trim().to_string()),
                    amount: activity.amount,
                    currency: activity.currency.clone(),
                    payee_id: payee_id.map(str::to_string),
                }
            })
            .collect();
        Ok(preview)
    }

    /// What each of these rules not yet saved would match, as
    /// [`Self::preview_rule`] counts it, from one read of the transactions.
    /// Lists no example rows. Fails as a whole when any rule is invalid.
    pub async fn preview_rule_counts(
        &self,
        account_ids: &[String],
        drafts: Vec<NewCategorizationRule>,
    ) -> Result<Vec<RulePreview>> {
        if drafts.len() > MAX_RULE_PREVIEW_BATCH {
            return Err(SpendingError::InvalidInput {
                message: format!("At most {MAX_RULE_PREVIEW_BATCH} rules can be previewed at once"),
            }
            .into());
        }
        for draft in &drafts {
            validate_rule_draft(draft)?;
        }
        let mut previews = vec![RulePreview::default(); drafts.len()];
        if account_ids.is_empty() || drafts.is_empty() {
            return Ok(previews);
        }
        let run = self
            .load_preview_run(account_ids, drafts.iter().any(names_payee))
            .await?;
        let rules: Vec<CategorizationRule> = drafts.into_iter().map(draft_rule).collect();
        let no_payees = PayeeDirectory::default();
        let directory = run
            .payees
            .as_ref()
            .map_or(&no_payees, |payees| &payees.directory);
        let compiled = compile_rules(&rules, directory);
        let sets: Vec<Option<&str>> = rules
            .iter()
            .map(|rule| {
                rule.payee_id
                    .as_deref()
                    .and_then(|id| directory.canonical_id(id))
            })
            .collect();
        for row in &run.activities {
            let subject = run.subject(row);
            for (index, rule) in compiled.iter().enumerate() {
                if matches_rule(rule, &subject) {
                    previews[index].count_match(
                        &run,
                        row,
                        rule.rule,
                        subject.payee_id,
                        sets[index],
                    );
                }
            }
        }
        Ok(previews)
    }

    /// The rule to offer after the user chose this transaction's category, so
    /// the next one like it gets it too. None when a rule or the payee's usual
    /// category already does that, when the user's choices for the merchant
    /// disagree, and for a transaction without one category of its own, or
    /// with neither a payee nor a bank text that names a merchant. Writes
    /// nothing.
    pub async fn rule_offer(
        &self,
        account_ids: &[String],
        activity_id: &str,
    ) -> Result<Option<RuleOffer>> {
        if account_ids.is_empty() {
            return Ok(None);
        }
        let run = self.load_run(account_ids, false).await?;
        Ok(find_rule_offer(&run, activity_id))
    }

    /// The transactions a preview reads. Without the payees, a rule that
    /// names one would seem to change nothing it should warn about: the
    /// preview fails instead.
    async fn load_preview_run(&self, account_ids: &[String], names_payee: bool) -> Result<RuleRun> {
        let mut run = self.load_run(account_ids, false).await?;
        if names_payee && run.payees.is_none() {
            run.payees = Some(self.read_payees(&run).await?);
        }
        Ok(run)
    }

    /// With `history`, also the rows of the other opted-in accounts.
    async fn load_run(&self, account_ids: &[String], history: bool) -> Result<RuleRun> {
        let activities = self.cash_service.list_for_rules(account_ids).await?;
        let history = if history {
            self.load_history(account_ids).await
        } else {
            Vec::new()
        };
        let rules = self.repo.list().await?;
        let mut run = RuleRun {
            activities,
            history,
            rules,
            payees: None,
        };
        run.payees = self.load_payees(&run).await;
        Ok(run)
    }

    /// The rows of the opted-in accounts outside the run. When they cannot be
    /// read, the run learns from its own rows.
    async fn load_history(&self, account_ids: &[String]) -> Vec<CashActivity> {
        let others = match self.cash_service.spending_account_ids().await {
            Ok(ids) => ids
                .into_iter()
                .filter(|id| !account_ids.contains(id))
                .collect::<Vec<_>>(),
            Err(err) => {
                log::error!("Could not read the Spending accounts to learn from: {err}");
                return Vec::new();
            }
        };
        if others.is_empty() {
            return Vec::new();
        }
        self.cash_service
            .list_for_rules(&others)
            .await
            .map_err(|err| log::error!("Could not read the other accounts to learn from: {err}"))
            .unwrap_or_default()
    }

    async fn load_payees(&self, run: &RuleRun) -> Option<ActivityPayees> {
        self.read_payees(run)
            .await
            .map_err(|err| log::error!("Could not read payees, running rules without them: {err}"))
            .ok()
    }

    async fn read_payees(&self, run: &RuleRun) -> Result<ActivityPayees> {
        let ids: Vec<String> = run
            .activities
            .iter()
            .chain(&run.history)
            .map(|a| a.activity.id.clone())
            .collect();
        ActivityPayees::load(self.payees.as_ref(), &ids).await
    }

    /// Finds the payees of the rows that accept one. Rows that are neither
    /// spending, income nor saving have none, and neither does a transfer
    /// linked between the user's accounts, also one to savings: linking
    /// dropped its payee.
    ///
    /// A payee a rule set goes in either mode once no rule sets it on its row
    /// any more, as the rule was deleted, no longer matches, or another rule
    /// now wins. The row then gets the payee any row without one would, else
    /// none.
    async fn plan_payees(&self, run: &RuleRun, overwrite: bool) -> Result<PayeePlan> {
        let Some(payees) = &run.payees else {
            return Ok(PayeePlan::default());
        };
        let compiled = run.compiled_rules();
        let mut plan = PayeePlan::default();
        // Each row to resolve, and whether a rule set its payee before.
        let mut open: Vec<(&CashActivity, bool)> = Vec::new();
        for row in &run.activities {
            let link = payees.links.get(&row.activity.id);
            let no_payee = takes_no_payee(row);
            // The payee a rule set, while no other rule now wins.
            let by_rule = link
                .filter(|link| link.source == PAYEE_SOURCE_RULE)
                .and_then(|link| payees.directory.payee_of(link));
            let stale = by_rule.is_some_and(|payee| {
                match_payee(&compiled, &run.subject(row)) != Some(payee.id.as_str())
            });
            if no_payee {
                // It keeps no payee a rule set, even one the rule still gives.
                if by_rule.is_some() {
                    plan.cleared.push(row.activity.id.clone());
                }
            } else if stale {
                open.push((row, true));
            } else if accepts_automatic_payee(link, &payees.directory, overwrite) {
                open.push((row, false));
            }
        }
        if open.is_empty() {
            return Ok(plan);
        }
        let history = PayeeHistory::new(&self.payees.history().await?, &payees.directory);
        for (row, by_rule) in open {
            let id = &row.activity.id;
            let payee = AutomaticPayee::find(
                match_payee(&compiled, &run.subject(row)),
                payees.imported_name(id),
                row.activity.description.as_deref(),
                row.activity.notes.as_deref(),
                &history,
            );
            match (payee, by_rule) {
                (Some(payee), by_rule) => {
                    let assignment = AutomaticPayeeAssignment {
                        activity_id: id.clone(),
                        payee,
                    };
                    if by_rule {
                        plan.replacements.push(assignment);
                    } else {
                        plan.assignments.push(assignment);
                    }
                }
                (None, true) => plan.cleared.push(id.clone()),
                (None, false) => {}
            }
        }
        Ok(plan)
    }

    /// Drops what the user chose for these transactions, or that they have no
    /// payee, and finds their payees again. Nothing else changes: their
    /// categories and every other row wait for the next run. If no payee can
    /// be found now, the next run looks again.
    pub async fn resume_payees(&self, activity_ids: &[String]) -> Result<()> {
        let _guard = self.rerun_lock.lock().await;
        let account_ids = self.cash_service.resume_payees(activity_ids).await?;
        let mut run = self.load_run(&account_ids, false).await?;
        run.activities
            .retain(|row| activity_ids.contains(&row.activity.id));
        if let Err(err) = self.assign_payees(&run, false).await {
            log::error!("Could not find payees again: {err}");
        }
        Ok(())
    }

    /// Gives these transactions the category a rule gives now, also in place
    /// of one a rule, an import or the assistant set, as their old payee's
    /// "payee is" rule may have. One the user chose stays. Those still
    /// uncategorized then get their payee's usual category, as a run would.
    /// Called once the user changed their payee. A failure is logged: the
    /// payee change stands, and the next run categorizes them.
    pub async fn categorize_by_payee(&self, activity_ids: &[String]) {
        if let Err(err) = self.try_categorize_by_payee(activity_ids).await {
            log::error!("Could not categorize transactions after a payee change: {err}");
        }
    }

    async fn try_categorize_by_payee(&self, activity_ids: &[String]) -> Result<()> {
        let _guard = self.rerun_lock.lock().await;
        let account_ids = self.cash_service.payee_accounts(activity_ids).await?;
        let mut run = self.load_run(&account_ids, true).await?;
        // Without the payees, their rules cannot be read: text rules alone
        // would replace categories the payee's rule may not.
        if run.payees.is_none() {
            return Ok(());
        }
        let wanted: HashSet<&str> = activity_ids.iter().map(String::as_str).collect();
        // The other rows of these accounts only vote for a payee's category.
        let (rows, others): (Vec<_>, Vec<_>) = std::mem::take(&mut run.activities)
            .into_iter()
            .partition(|row| wanted.contains(row.activity.id.as_str()));
        run.activities = rows;
        run.history.extend(others);
        let plan = plan_rerun(&run, run.payees.is_some());
        self.assignment_service
            .apply_rules_detailed(plan.by_rule, /* only_uncategorized */ false)
            .await?;
        self.assignment_service
            .apply_rules_detailed(plan.learned, true)
            .await?;
        Ok(())
    }

    /// How many rows changed. None when nothing was sent to be written.
    async fn assign_payees(&self, run: &RuleRun, overwrite: bool) -> Result<Option<usize>> {
        let plan = self.plan_payees(run, overwrite).await?;
        if plan.is_empty() {
            return Ok(None);
        }
        let mut changed = 0;
        if !plan.cleared.is_empty() {
            changed += self.payees.clear_rule_payees(&plan.cleared).await?;
        }
        if !plan.replacements.is_empty() {
            // A payee a rule set is replaced in either mode.
            changed += self
                .payees
                .assign_automatic(plan.replacements, true)
                .await?;
        }
        if !plan.assignments.is_empty() {
            changed += self
                .payees
                .assign_automatic(plan.assignments, overwrite)
                .await?;
        }
        Ok(Some(changed))
    }

    /// List the bundled presets, marking which ones the user already has installed
    /// and at what version. Used by the picker UI on the rules page.
    pub async fn list_presets(&self) -> Result<Vec<RulePresetSummary>> {
        let installed_rules = self.repo.list().await?;
        let installed_versions = presets::installed_versions(
            installed_rules
                .iter()
                .map(|r| (&r.preset_id, &r.preset_version)),
        );
        Ok(presets::load_all_presets()
            .into_iter()
            .map(|p| {
                let installed_version = installed_versions.get(&p.preset_id).cloned();
                RulePresetSummary {
                    installed: installed_version.is_some(),
                    installed_version,
                    rule_count: p.rules.len(),
                    preset_id: p.preset_id,
                    preset_version: p.preset_version,
                    name: p.name,
                    description: p.description,
                    language: p.language,
                }
            })
            .collect())
    }

    /// Import a preset's rules into the user's DB. Skips rules already installed
    /// (by `(preset_id, preset_rule_key)`) and rules whose `categoryKey` doesn't
    /// resolve to a seeded category. Idempotent — safe to call repeatedly.
    ///
    /// `category_resolver` maps a category `key` (e.g. "food_groceries") to the
    /// pair `(taxonomy_id, category_id)`. Caller (typically the IPC layer)
    /// builds it from the taxonomy service.
    pub async fn import_preset(
        &self,
        preset_id: &str,
        category_resolver: &HashMap<String, (String, String)>,
    ) -> Result<ImportPresetResult> {
        let preset =
            presets::load_preset(preset_id).ok_or_else(|| SpendingError::InvalidInput {
                message: format!("Unknown preset: {preset_id}"),
            })?;

        let mut result = ImportPresetResult {
            preset_id: preset.preset_id.clone(),
            preset_version: preset.preset_version.clone(),
            total: preset.rules.len(),
            ..Default::default()
        };
        let mut rules_to_import = Vec::new();

        for rule in preset.rules {
            let Some((tax_id, cat_id)) = category_resolver.get(&rule.category_key).cloned() else {
                log::warn!(
                    "Preset '{}' rule '{}' references unknown categoryKey '{}' — skipped",
                    preset.preset_id,
                    rule.key,
                    rule.category_key,
                );
                result.skipped_unknown_category += 1;
                continue;
            };
            let match_type = RuleMatchType::try_parse(&rule.match_type).ok_or_else(|| {
                SpendingError::InvalidInput {
                    message: format!(
                        "Unknown matchType '{}' in preset '{}' rule '{}'",
                        rule.match_type, preset.preset_id, rule.key
                    ),
                }
            })?;

            let new_rule = NewCategorizationRule {
                id: None,
                name: rule.name,
                pattern: rule.pattern,
                match_type,
                taxonomy_id: Some(tax_id),
                category_id: Some(cat_id),
                activity_type: rule.activity_type,
                amount_op: None,
                amount_value: None,
                amount_value2: None,
                priority: rule.priority,
                is_global: true,
                account_id: None,
                payee_id: None,
                match_payee_id: None,
                preset_id: Some(preset.preset_id.clone()),
                preset_rule_key: Some(rule.key.clone()),
                preset_version: Some(preset.preset_version.clone()),
            };
            validate_new_rule_condition(&new_rule)?;
            rules_to_import.push(new_rule);
        }

        let counts = self
            .repo
            .import_preset_rules(&preset.preset_id, &preset.preset_version, rules_to_import)
            .await?;
        result.added = counts.added;
        result.updated = counts.updated;
        result.skipped_existing = counts.skipped_existing;
        Ok(result)
    }

    /// Uninstall a preset. Unmodified rules are deleted; user-modified rules
    /// are detached (preset metadata cleared) so the user's edits survive as
    /// standalone rules.
    pub async fn remove_preset(&self, preset_id: &str) -> Result<RemovePresetResult> {
        let (removed, kept_modified) = self.repo.remove_preset(preset_id).await?;
        Ok(RemovePresetResult {
            preset_id: preset_id.to_string(),
            removed,
            kept_modified,
        })
    }
}

/// What a run writes and reports.
#[derive(Default)]
struct RerunPlan {
    /// The rows a rule matched.
    matched: usize,
    by_rule: Vec<NewActivityTaxonomyAssignment>,
    /// For uncategorized rows, whatever the run's mode.
    learned: Vec<NewActivityTaxonomyAssignment>,
    /// The rows left uncategorized that only a rule of another taxonomy matched.
    incompatible: usize,
    /// The rows whose rule has no category.
    without_target: usize,
}

/// Whether a row has no payee to find: it is neither spending, income nor
/// saving, or it is a transfer linked between the user's accounts, also one to
/// savings, as linking dropped its payee.
fn takes_no_payee(row: &CashActivity) -> bool {
    row.cash_flow_bucket == CashFlowBucket::Neutral
        || row.transfer_link_status == Some(TransferLinkStatus::Linked)
}

/// Whether the row, or a split of it, has a category in its own taxonomy.
fn has_category(row: &CashActivity) -> bool {
    row.assignments
        .iter()
        .map(|assignment| assignment.taxonomy_id.as_str())
        .chain(row.splits.iter().map(|split| split.taxonomy_id.as_str()))
        .any(|id| Some(id) == row.cash_flow_bucket.taxonomy_id())
}

fn plan_rerun(run: &RuleRun, learn: bool) -> RerunPlan {
    let compiled = run.compiled_rules();
    let votes = match &run.payees {
        Some(payees) if learn => {
            CategoryVotes::new(run.activities.iter().chain(&run.history), payees)
        }
        _ => CategoryVotes::default(),
    };

    let mut plan = RerunPlan::default();
    for row in &run.activities {
        let id = &row.activity.id;
        let subject = run.subject(row);
        let taxonomy_id = row.cash_flow_bucket.taxonomy_id();
        let Some(m) = match_compiled_for_taxonomy(&compiled, taxonomy_id, &subject) else {
            // Once the row has a category in its own taxonomy, it is settled.
            let categorized = has_category(row);
            let learned = match subject.payee_id.zip(taxonomy_id) {
                Some((payee_id, taxonomy_id)) if !categorized && row.splits.is_empty() => votes
                    .category_for(payee_id, taxonomy_id)
                    .map(|category_id| (taxonomy_id, category_id)),
                _ => None,
            };
            if match_compiled(&compiled, &subject).is_some() {
                plan.matched += 1;
                // A mismatch only explains the rows it leaves uncategorized.
                if !categorized && learned.is_none() {
                    plan.incompatible += 1;
                }
            }
            if let Some((taxonomy_id, category_id)) = learned {
                plan.learned
                    .push(assignment(id, taxonomy_id, category_id, "history"));
            }
            continue;
        };
        plan.matched += 1;
        match (&m.rule.taxonomy_id, &m.rule.category_id) {
            (Some(taxonomy_id), Some(category_id)) => {
                plan.by_rule
                    .push(assignment(id, taxonomy_id, category_id, "rule"));
            }
            _ => plan.without_target += 1,
        }
    }
    plan
}

fn assignment(
    activity_id: &str,
    taxonomy_id: &str,
    category_id: &str,
    source: &str,
) -> NewActivityTaxonomyAssignment {
    NewActivityTaxonomyAssignment {
        id: None,
        activity_id: activity_id.to_string(),
        taxonomy_id: taxonomy_id.to_string(),
        category_id: category_id.to_string(),
        weight: 10_000,
        source: source.to_string(),
    }
}

/// [`CategorizationRulesService::rule_offer`] from what a run reads.
fn find_rule_offer(run: &RuleRun, activity_id: &str) -> Option<RuleOffer> {
    let row = run
        .activities
        .iter()
        .find(|row| row.activity.id == activity_id)?;
    if !row.splits.is_empty() || takes_no_payee(row) {
        return None;
    }
    let taxonomy_id = row.cash_flow_bucket.taxonomy_id()?;
    let chosen = row
        .assignments
        .iter()
        .find(|a| a.taxonomy_id == taxonomy_id && a.source.eq_ignore_ascii_case("manual"))?
        .category_id
        .as_str();
    let payees = run.payees.as_ref()?;
    let payee = payees.payee(activity_id);
    let merchant = match payee {
        Some(_) => None,
        None => Some(merchant_of_text(row, payees)?),
    };
    let text = match &merchant {
        Some((text, merchant)) => Some(RuleOfferText {
            pattern: merchant_pattern(text, merchant)?,
            name: merchant.name.clone(),
        }),
        None => None,
    };

    let compiled = run.compiled_rules();
    let subject = run.subject(row);
    let winning = match_compiled_for_taxonomy(&compiled, Some(taxonomy_id), &subject)
        .map(|matched| matched.rule);
    let given = winning.and_then(|rule| rule.category_id.as_deref());
    if given == Some(chosen) {
        return None;
    }
    if let (None, Some(payee)) = (winning, payee) {
        let votes = CategoryVotes::new(&run.activities, payees);
        if votes.category_for(&payee.id, taxonomy_id).is_some() {
            return None;
        }
    }
    let same_merchant = |other: &CashActivity| match (payee, &merchant) {
        (Some(payee), _) => payees
            .payee(&other.activity.id)
            .is_some_and(|other| other.id == payee.id),
        (None, Some((_, merchant))) => {
            merchant_of_text(other, payees).is_some_and(|(_, other)| other.key == merchant.key)
        }
        (None, None) => false,
    };
    if !mostly_chosen(&run.activities, same_merchant, taxonomy_id, chosen, given) {
        return None;
    }

    let name = match &text {
        Some(text) => &text.pattern,
        None => &payee?.name,
    };
    let own = match_among_for_taxonomy(&compiled, Some(taxonomy_id), &subject, |rule| {
        is_rule_of_merchant(rule, name)
    })
    .map(|matched| matched.rule);
    let priority = match (winning, own) {
        (Some(winning), Some(own)) if winning.id == own.id => own.priority,
        // On a tie the older rule wins.
        (Some(winning), _) => winning.priority.saturating_add(1),
        (None, _) => 0,
    };
    Some(RuleOffer {
        winning_rule: winning.cloned(),
        own_rule: own.cloned(),
        priority,
        text,
    })
}

/// A transaction's bank text and the merchant it names. None for a transaction
/// the user typed, whose words are not the bank's, and for a transfer.
fn merchant_of_text<'a>(
    row: &'a CashActivity,
    payees: &'a ActivityPayees,
) -> Option<(&'a str, SuggestedPayee)> {
    let activity = &row.activity;
    if activity
        .source_system
        .as_deref()
        .is_some_and(|source| source.trim().eq_ignore_ascii_case("MANUAL"))
    {
        return None;
    }
    let text = bank_text(
        payees.imported_name(&activity.id),
        activity.description.as_deref(),
        activity.notes.as_deref(),
    )?;
    if is_transfer_text(text) {
        return None;
    }
    Some((text, suggested_payee(text)?))
}

/// Whether a rule that matches a transaction of this merchant is about the
/// merchant alone, so changing it changes no one else: it matches the payee, or
/// a text with the merchant's whole name. A regex may name many merchants, as
/// the presets' do.
fn is_rule_of_merchant(rule: &CategorizationRule, name: &str) -> bool {
    match rule.match_type {
        RuleMatchType::Payee => true,
        RuleMatchType::Regex => false,
        RuleMatchType::Contains | RuleMatchType::StartsWith | RuleMatchType::Exact => {
            let name = normalize_payee_name(name);
            !name.is_empty() && normalize_payee_name(&rule.pattern).contains(&name)
        }
    }
}

/// Pure native validation for previews and reviewed rule edits.
/// Transactions a rule preview lists.
const RULE_PREVIEW_EXAMPLES: usize = 5;

/// Rules one batch preview reads at most.
const MAX_RULE_PREVIEW_BATCH: usize = 1_000;

/// The checks a rule not yet saved passes before it is previewed.
fn validate_rule_draft(draft: &NewCategorizationRule) -> Result<()> {
    validate_rule_scope(draft.is_global, draft.account_id.as_deref())?;
    validate_rule_activity_type(draft.activity_type.as_deref())?;
    validate_rule_pattern(&draft.match_type, &draft.pattern)?;
    validate_rule_amount(draft.amount_op, draft.amount_value, draft.amount_value2)
}

fn names_payee(draft: &NewCategorizationRule) -> bool {
    draft.payee_id.is_some() || draft.match_payee_id.is_some()
}

impl RulePreview {
    /// Counts a row the rule matches. `shown` is the payee it shows now and
    /// `sets` the one the rule sets.
    fn count_match(
        &mut self,
        run: &RuleRun,
        row: &CashActivity,
        rule: &CategorizationRule,
        shown: Option<&str>,
        sets: Option<&str>,
    ) {
        self.match_count += 1;
        if sets.is_some() && shown.is_some_and(|shown| Some(shown) != sets) {
            self.other_payee_count += 1;
        }
        let unresolved = run
            .payees
            .as_ref()
            .is_some_and(|payees| payees.is_unresolved(&row.activity.id));
        if sets.is_some() && unresolved && !takes_no_payee(row) {
            self.without_payee_count += 1;
        }
        let taxonomy_id = row.cash_flow_bucket.taxonomy_id();
        if rule.category_id.is_some()
            && taxonomy_id.is_some()
            && rule.taxonomy_id.as_deref() == taxonomy_id
            && !has_category(row)
        {
            self.uncategorized_count += 1;
        }
    }
}

/// A rule not yet saved, as the matcher reads one.
fn draft_rule(draft: NewCategorizationRule) -> CategorizationRule {
    CategorizationRule {
        id: draft.id.unwrap_or_default(),
        name: draft.name,
        pattern: draft.pattern,
        match_type: draft.match_type,
        taxonomy_id: draft.taxonomy_id,
        category_id: draft.category_id,
        activity_type: draft.activity_type,
        amount_op: draft.amount_op,
        amount_value: draft.amount_value,
        amount_value2: draft.amount_value2,
        priority: draft.priority,
        is_global: draft.is_global,
        account_id: draft.account_id,
        preset_id: draft.preset_id,
        preset_rule_key: draft.preset_rule_key,
        preset_version: draft.preset_version,
        preset_modified: false,
        created_at: Default::default(),
        updated_at: Default::default(),
        payee_id: draft.payee_id,
        match_payee_id: draft.match_payee_id,
    }
}

pub fn validate_rule_input(rule: &NewCategorizationRule) -> Result<()> {
    validate_rule_scope(rule.is_global, rule.account_id.as_deref())?;
    validate_new_rule_condition(rule)?;
    validate_rule_amount(rule.amount_op, rule.amount_value, rule.amount_value2)
}

fn validate_new_rule_condition(rule: &NewCategorizationRule) -> Result<()> {
    validate_rule_activity_type(rule.activity_type.as_deref())?;
    validate_rule_payees(
        rule.match_type,
        rule.payee_id.as_deref(),
        rule.match_payee_id.as_deref(),
        rule.category_id.as_deref(),
    )?;
    validate_rule_pattern(&rule.match_type, &rule.pattern)
}

/// A rule does one job: it sets a payee or a category, never both. It names
/// the payee it matches exactly when that is what it matches on, and then it
/// sets none, so setting payees never depends on its own result. Every write
/// checks the rule as it will be stored.
pub fn validate_rule_payees(
    match_type: RuleMatchType,
    payee_id: Option<&str>,
    match_payee_id: Option<&str>,
    category_id: Option<&str>,
) -> Result<(), SpendingError> {
    let message = match (match_type, match_payee_id) {
        _ if [payee_id, match_payee_id]
            .iter()
            .flatten()
            .any(|id| id.trim().is_empty()) =>
        {
            "A rule's payee ID cannot be blank"
        }
        _ if payee_id.is_some() && category_id.is_some() => {
            "A rule sets a payee or a category, not both"
        }
        (RuleMatchType::Payee, None) => "Choose the payee this rule matches",
        (RuleMatchType::Payee, Some(_)) if payee_id.is_some() => {
            "A rule that matches a payee cannot also set one"
        }
        (RuleMatchType::Payee, Some(_)) | (_, None) => return Ok(()),
        (_, Some(_)) => "Only a rule that matches a payee can name the payee it matches",
    };
    Err(SpendingError::InvalidInput {
        message: message.into(),
    })
}

fn validate_rule_pattern(match_type: &RuleMatchType, pattern: &str) -> Result<()> {
    if !matches!(match_type, RuleMatchType::Regex) {
        return Ok(());
    }
    if pattern.len() > MAX_REGEX_PATTERN_LEN {
        return Err(SpendingError::InvalidInput {
            message: format!("Regex pattern must be {MAX_REGEX_PATTERN_LEN} characters or fewer"),
        }
        .into());
    }
    compile_regex_pattern(pattern).map_err(|err| SpendingError::InvalidInput {
        message: format!("Invalid regex pattern: {err}"),
    })?;
    Ok(())
}

/// A rule can only test an activity type an activity can have; any other one
/// would never match.
fn validate_rule_activity_type(activity_type: Option<&str>) -> Result<()> {
    if activity_type.is_some_and(|value| value.parse::<ActivityType>().is_err()) {
        return Err(SpendingError::InvalidInput {
            message: "Unknown activity type".into(),
        }
        .into());
    }
    Ok(())
}

/// Validate a normalized amount condition. Callers normalize first (no
/// operator ⇒ no values, non-`between` ⇒ no upper value), so this only has to
/// check what the user could still get wrong.
fn validate_rule_amount(
    op: Option<RuleAmountOp>,
    value: Option<Decimal>,
    value2: Option<Decimal>,
) -> Result<()> {
    let Some(op) = op else {
        return Ok(());
    };
    let Some(value) = value else {
        return Err(SpendingError::InvalidInput {
            message: "Amount condition requires a value".to_string(),
        }
        .into());
    };
    if value < Decimal::ZERO || value2.is_some_and(|v| v < Decimal::ZERO) {
        return Err(SpendingError::InvalidInput {
            message: "Amount values cannot be negative".to_string(),
        }
        .into());
    }
    if op == RuleAmountOp::Between {
        let Some(value2) = value2 else {
            return Err(SpendingError::InvalidInput {
                message: "Between amount condition requires an upper value".to_string(),
            }
            .into());
        };
        if value > value2 {
            return Err(SpendingError::InvalidInput {
                message: "Amount range lower value must be less than or equal to the upper value"
                    .to_string(),
            }
            .into());
        }
    }
    Ok(())
}

fn validate_rule_scope(is_global: bool, account_id: Option<&str>) -> Result<()> {
    if is_global && account_id.is_some() {
        return Err(SpendingError::GlobalRuleHasAccount.into());
    }
    if !is_global && account_id.unwrap_or_default().is_empty() {
        return Err(SpendingError::InvalidInput {
            message: "Account-scoped rules require accountId".to_string(),
        }
        .into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::activity_assignments::{
        ActivityTaxonomyAssignment, ActivityTaxonomyAssignmentRepositoryTrait,
    };
    use crate::payees::testing::MemoryPayees;
    use async_trait::async_trait;
    use chrono::{DateTime, NaiveDate, Utc};
    use std::sync::Mutex;
    use wealthfolio_core::activities::ActivityRepositoryTrait;
    use wealthfolio_core::activities::{
        Activity, ActivityBulkMutationResult, ActivitySearchResponse, ActivityStatus,
        ActivityUpdate, ActivityUpsert, BulkUpsertResult, ImportMapping, ImportTemplate,
        IncomeData, NewActivity, Sort,
    };
    use wealthfolio_core::limits::ContributionActivity;

    struct MockRulesRepo {
        rules: Mutex<Vec<CategorizationRule>>,
    }

    #[async_trait]
    impl CategorizationRulesRepositoryTrait for MockRulesRepo {
        async fn update_reviewed(
            &self,
            _: CategorizationRule,
            _: UpdateCategorizationRule,
        ) -> Result<CategorizationRule> {
            unimplemented!("reviewed rule")
        }
        async fn delete_reviewed(&self, _: CategorizationRule) -> Result<()> {
            unimplemented!("reviewed rule")
        }

        async fn list(&self) -> Result<Vec<CategorizationRule>> {
            Ok(self.rules.lock().unwrap().clone())
        }
        async fn get(&self, id: &str) -> Result<Option<CategorizationRule>> {
            Ok(self
                .rules
                .lock()
                .unwrap()
                .iter()
                .find(|rule| rule.id == id)
                .cloned())
        }
        async fn create(&self, n: NewCategorizationRule) -> Result<CategorizationRule> {
            let now = Utc::now().naive_utc();
            let rule = CategorizationRule {
                id: n.id.unwrap_or_else(|| {
                    format!("rule-{}", now.and_utc().timestamp_nanos_opt().unwrap())
                }),
                name: n.name,
                pattern: n.pattern,
                match_type: n.match_type,
                taxonomy_id: n.taxonomy_id,
                category_id: n.category_id,
                activity_type: n.activity_type,
                amount_op: n.amount_op,
                amount_value: n.amount_value,
                amount_value2: n.amount_value2,
                priority: n.priority,
                is_global: n.is_global,
                account_id: n.account_id,
                payee_id: n.payee_id,
                match_payee_id: n.match_payee_id,
                preset_id: n.preset_id,
                preset_rule_key: n.preset_rule_key,
                preset_version: n.preset_version,
                preset_modified: false,
                created_at: now,
                updated_at: now,
            };
            self.rules.lock().unwrap().push(rule.clone());
            Ok(rule)
        }
        async fn update(
            &self,
            id: &str,
            p: UpdateCategorizationRule,
        ) -> Result<CategorizationRule> {
            let mut rules = self.rules.lock().unwrap();
            let rule = rules
                .iter_mut()
                .find(|rule| rule.id == id)
                .expect("rule exists");
            if let Some(v) = p.name {
                rule.name = v;
            }
            if let Some(v) = p.pattern {
                rule.pattern = v;
            }
            if let Some(v) = p.match_type {
                rule.match_type = v;
            }
            if let Some(v) = p.taxonomy_id {
                rule.taxonomy_id = v;
            }
            if let Some(v) = p.category_id {
                rule.category_id = v;
            }
            if let Some(v) = p.activity_type {
                rule.activity_type = v;
            }
            if let Some(v) = p.amount_op {
                rule.amount_op = v;
            }
            if let Some(v) = p.amount_value {
                rule.amount_value = v;
            }
            if let Some(v) = p.amount_value2 {
                rule.amount_value2 = v;
            }
            if let Some(v) = p.priority {
                rule.priority = v;
            }
            if let Some(v) = p.is_global {
                rule.is_global = v;
            }
            if let Some(v) = p.account_id {
                rule.account_id = v;
            }
            rule.updated_at = Utc::now().naive_utc();
            Ok(rule.clone())
        }
        async fn upsert(&self, n: NewCategorizationRule) -> Result<CategorizationRule> {
            let id = n.id.clone().expect("upsert requires an explicit id");
            let exists = self.rules.lock().unwrap().iter().any(|rule| rule.id == id);
            if exists {
                let patch = UpdateCategorizationRule {
                    name: Some(n.name),
                    pattern: Some(n.pattern),
                    match_type: Some(n.match_type),
                    taxonomy_id: Some(n.taxonomy_id),
                    category_id: Some(n.category_id),
                    activity_type: Some(n.activity_type),
                    amount_op: Some(n.amount_op),
                    amount_value: Some(n.amount_value),
                    amount_value2: Some(n.amount_value2),
                    priority: Some(n.priority),
                    is_global: Some(n.is_global),
                    account_id: Some(n.account_id),
                    payee_id: None,
                    match_payee_id: None,
                };
                self.update(&id, patch).await
            } else {
                self.create(n).await
            }
        }
        async fn import_preset_rules(
            &self,
            preset_id: &str,
            preset_version: &str,
            new_rules: Vec<NewCategorizationRule>,
        ) -> Result<crate::categorization_rules::PresetImportCounts> {
            let mut rules = self.rules.lock().unwrap();
            let mut counts = crate::categorization_rules::PresetImportCounts::default();
            for n in new_rules {
                let Some(rule_key) = n.preset_rule_key.clone() else {
                    continue;
                };
                let existing = rules.iter_mut().find(|rule| {
                    rule.preset_id.as_deref() == Some(preset_id)
                        && rule.preset_rule_key.as_deref() == Some(rule_key.as_str())
                });
                if let Some(existing) = existing {
                    if existing.preset_modified
                        || existing.preset_version.as_deref() == Some(preset_version)
                    {
                        counts.skipped_existing += 1;
                        continue;
                    }
                    existing.name = n.name;
                    existing.pattern = n.pattern;
                    existing.match_type = n.match_type;
                    existing.taxonomy_id = n.taxonomy_id;
                    existing.category_id = n.category_id;
                    existing.activity_type = n.activity_type;
                    existing.amount_op = n.amount_op;
                    existing.amount_value = n.amount_value;
                    existing.amount_value2 = n.amount_value2;
                    existing.priority = n.priority;
                    existing.is_global = n.is_global;
                    existing.account_id = n.account_id;
                    existing.preset_id = n.preset_id;
                    existing.preset_rule_key = n.preset_rule_key;
                    existing.preset_version = n.preset_version;
                    existing.preset_modified = false;
                    existing.updated_at = Utc::now().naive_utc();
                    counts.updated += 1;
                    continue;
                }

                let now = Utc::now().naive_utc();
                rules.push(CategorizationRule {
                    id: n.id.unwrap_or_else(|| {
                        format!("rule-{}", now.and_utc().timestamp_nanos_opt().unwrap())
                    }),
                    name: n.name,
                    pattern: n.pattern,
                    match_type: n.match_type,
                    taxonomy_id: n.taxonomy_id,
                    category_id: n.category_id,
                    activity_type: n.activity_type,
                    amount_op: n.amount_op,
                    amount_value: n.amount_value,
                    amount_value2: n.amount_value2,
                    priority: n.priority,
                    is_global: n.is_global,
                    account_id: n.account_id,
                    payee_id: None,
                    match_payee_id: None,
                    preset_id: n.preset_id,
                    preset_rule_key: n.preset_rule_key,
                    preset_version: n.preset_version,
                    preset_modified: false,
                    created_at: now,
                    updated_at: now,
                });
                counts.added += 1;
            }
            Ok(counts)
        }
        async fn delete(&self, _id: &str) -> Result<()> {
            unimplemented!()
        }
        async fn remove_preset(&self, _id: &str) -> Result<(usize, usize)> {
            unimplemented!()
        }
    }

    #[derive(Default)]
    struct MockAssignmentRepo {
        existing: Mutex<Vec<ActivityTaxonomyAssignment>>,
        writes: Mutex<Vec<NewActivityTaxonomyAssignment>>,
    }

    #[async_trait]
    impl ActivityTaxonomyAssignmentRepositoryTrait for MockAssignmentRepo {
        async fn preview_rules(
            &self,
            items: Vec<NewActivityTaxonomyAssignment>,
            _: bool,
        ) -> Result<crate::activity_assignments::RuleAssignmentResult> {
            Ok(crate::activity_assignments::RuleAssignmentResult {
                eligible: items.len(),
                ..Default::default()
            })
        }
        async fn list_for_activity(&self, _: &str) -> Result<Vec<ActivityTaxonomyAssignment>> {
            unimplemented!()
        }
        async fn list_for_activities(
            &self,
            ids: &[String],
        ) -> Result<Vec<ActivityTaxonomyAssignment>> {
            let id_set: std::collections::HashSet<&str> = ids.iter().map(String::as_str).collect();
            Ok(self
                .existing
                .lock()
                .unwrap()
                .iter()
                .filter(|a| id_set.contains(a.activity_id.as_str()))
                .cloned()
                .collect())
        }
        async fn upsert(
            &self,
            _: NewActivityTaxonomyAssignment,
        ) -> Result<ActivityTaxonomyAssignment> {
            unimplemented!()
        }
        async fn assign_many_single_select(
            &self,
            items: Vec<NewActivityTaxonomyAssignment>,
        ) -> Result<Vec<ActivityTaxonomyAssignment>> {
            self.writes.lock().unwrap().extend(items.iter().cloned());
            // Mirror real DB: a successful write becomes visible to subsequent
            // `list_for_activities` calls. Replaces any prior row with the
            // same (activity_id, taxonomy_id) pair to match the storage layer's
            // single-select delete-then-insert semantics.
            let rows: Vec<ActivityTaxonomyAssignment> = items
                .into_iter()
                .map(|n| ActivityTaxonomyAssignment {
                    id: format!("row-{}-{}", n.activity_id, n.taxonomy_id),
                    activity_id: n.activity_id,
                    taxonomy_id: n.taxonomy_id,
                    category_id: n.category_id,
                    weight: n.weight,
                    source: n.source,
                    created_at: Utc::now().naive_utc(),
                    updated_at: Utc::now().naive_utc(),
                })
                .collect();
            {
                let mut existing = self.existing.lock().unwrap();
                for row in &rows {
                    existing.retain(|a| {
                        !(a.activity_id == row.activity_id && a.taxonomy_id == row.taxonomy_id)
                    });
                    existing.push(row.clone());
                }
            }
            Ok(rows)
        }

        async fn assign_many_single_select_clearing_splits(
            &self,
            items: Vec<NewActivityTaxonomyAssignment>,
            _: std::collections::HashMap<String, Vec<crate::activity_splits::ActivitySplit>>,
        ) -> Result<Vec<ActivityTaxonomyAssignment>> {
            self.assign_many_single_select(items).await
        }
        async fn assign_rule_many_single_select(
            &self,
            items: Vec<NewActivityTaxonomyAssignment>,
            only_uncategorized: bool,
        ) -> Result<Vec<ActivityTaxonomyAssignment>> {
            let mut rows = Vec::new();
            let mut existing = self.existing.lock().unwrap();
            for item in items {
                let current: Vec<ActivityTaxonomyAssignment> = existing
                    .iter()
                    .filter(|a| {
                        a.activity_id == item.activity_id && a.taxonomy_id == item.taxonomy_id
                    })
                    .cloned()
                    .collect();
                if current
                    .iter()
                    .any(|a| a.source.eq_ignore_ascii_case("manual"))
                {
                    continue;
                }
                if only_uncategorized && !current.is_empty() {
                    continue;
                }
                self.writes.lock().unwrap().push(item.clone());
                let row = ActivityTaxonomyAssignment {
                    id: format!("row-{}-{}", item.activity_id, item.taxonomy_id),
                    activity_id: item.activity_id,
                    taxonomy_id: item.taxonomy_id,
                    category_id: item.category_id,
                    weight: item.weight,
                    source: item.source,
                    created_at: Utc::now().naive_utc(),
                    updated_at: Utc::now().naive_utc(),
                };
                existing.retain(|a| {
                    !(a.activity_id == row.activity_id && a.taxonomy_id == row.taxonomy_id)
                });
                existing.push(row.clone());
                rows.push(row);
            }
            Ok(rows)
        }
        async fn delete(&self, _id: &str) -> Result<()> {
            unimplemented!()
        }
        async fn clear_for_taxonomy(&self, _: &str, _: &str) -> Result<()> {
            unimplemented!()
        }
    }

    #[async_trait]
    impl CashActivityServiceTrait for MockActivityRepo {
        async fn list_for_rules(
            &self,
            account_ids: &[String],
        ) -> Result<Vec<crate::cash_activities::CashActivity>> {
            let all = self
                .activities
                .iter()
                .filter(|a| account_ids.contains(&a.account_id))
                .collect::<Vec<_>>();
            let groups = crate::activity_classification::within_spending_transfer_groups(&all);
            all.into_iter()
                .map(|a| {
                    let classification =
                        crate::activity_classification::classify_activity_for_aggregation(
                            a,
                            wealthfolio_core::accounts::account_types::CASH,
                            &groups,
                        );
                    let bucket = if classification.income_amount(Decimal::ONE) != Decimal::ZERO {
                        "income"
                    } else if classification.saving_amount(Decimal::ONE) != Decimal::ZERO {
                        "saving"
                    } else if classification.spending_amount(Decimal::ONE) != Decimal::ZERO {
                        "spending"
                    } else {
                        "neutral"
                    };
                    let mut row = serde_json::to_value(a)?;
                    row["cashFlowBucket"] = serde_json::json!(bucket);
                    row["assignments"] = serde_json::to_value(
                        self.assignments
                            .iter()
                            .filter(|assignment| assignment.activity_id == a.id)
                            .collect::<Vec<_>>(),
                    )?;
                    row["splits"] = serde_json::json!([]);
                    // As the real list says it: a leg with a group is paired.
                    if a.source_group_id.is_some()
                        && matches!(a.effective_type(), "TRANSFER_IN" | "TRANSFER_OUT")
                    {
                        row["transferLinkStatus"] = serde_json::json!("linked");
                    }
                    row["netAmount"] = serde_json::json!(0.0);
                    row["visibleSpendingAmount"] = serde_json::json!(0.0);
                    serde_json::from_value(row).map_err(Into::into)
                })
                .collect()
        }
        async fn payee_accounts(&self, activity_ids: &[String]) -> Result<Vec<String>> {
            let mut accounts: Vec<String> = self
                .activities
                .iter()
                .filter(|a| activity_ids.contains(&a.id))
                .map(|a| a.account_id.clone())
                .collect();
            accounts.dedup();
            Ok(accounts)
        }
        async fn context(&self) -> Result<crate::cash_activities::SpendingContext> {
            unimplemented!()
        }
        async fn search(
            &self,
            _: crate::cash_activities::CashActivitySearchRequest,
        ) -> Result<crate::cash_activities::CashActivitySearchResponse> {
            unimplemented!()
        }
        async fn get_by_activity_ids(
            &self,
            _: &[String],
        ) -> Result<Vec<crate::cash_activities::CashActivity>> {
            unimplemented!()
        }
        async fn bulk_assign_categories(
            &self,
            _: &[crate::activity_assignments::BulkCategoryAssignment],
        ) -> Result<Vec<ActivityTaxonomyAssignment>> {
            unimplemented!()
        }
        /// Every account of the fixture is opted in.
        async fn spending_account_ids(&self) -> Result<Vec<String>> {
            let mut ids: Vec<String> = self
                .activities
                .iter()
                .map(|a| a.account_id.clone())
                .collect();
            ids.sort();
            ids.dedup();
            Ok(ids)
        }
        async fn validate_splits(
            &self,
            _: &str,
            _: &[crate::activity_splits::NewActivitySplit],
        ) -> Result<()> {
            unimplemented!()
        }
        async fn replace_splits_reviewed(
            &self,
            _: crate::activity_splits::SplitReviewState,
            _: Vec<crate::activity_splits::NewActivitySplit>,
        ) -> Result<Vec<crate::activity_splits::ActivitySplit>> {
            unimplemented!()
        }
        async fn set_event_reviewed(
            &self,
            _: &str,
            _: Option<String>,
            _: Option<String>,
        ) -> Result<()> {
            unimplemented!()
        }
    }

    struct MockActivityRepo {
        activities: Vec<Activity>,
        /// Activity-scope assignments the rows carry, as `list_for_rules` loads them.
        assignments: Vec<ActivityTaxonomyAssignment>,
    }

    fn mk_activity(id: &str, account: &str, notes: &str) -> Activity {
        Activity {
            description: None,
            id: id.to_string(),
            account_id: account.to_string(),
            asset_id: None,
            activity_type: "WITHDRAWAL".to_string(),
            activity_type_override: None,
            source_type: None,
            subtype: None,
            status: ActivityStatus::Posted,
            activity_date: Utc::now(),
            settlement_date: None,
            quantity: None,
            unit_price: None,
            amount: None,
            fee: None,
            tax: None,
            currency: "USD".to_string(),
            fx_rate: None,
            notes: Some(notes.to_string()),
            metadata: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
            is_user_modified: false,
            needs_review: false,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    #[async_trait]
    impl ActivityRepositoryTrait for MockActivityRepo {
        fn get_activity(&self, _: &str) -> wealthfolio_core::Result<Activity> {
            unimplemented!()
        }
        fn get_activities(&self) -> wealthfolio_core::Result<Vec<Activity>> {
            Ok(self.activities.clone())
        }
        fn get_activities_by_account_id(&self, _: &str) -> wealthfolio_core::Result<Vec<Activity>> {
            unimplemented!()
        }
        fn get_activities_by_account_ids(
            &self,
            ids: &[String],
        ) -> wealthfolio_core::Result<Vec<Activity>> {
            let set: std::collections::HashSet<&str> = ids.iter().map(String::as_str).collect();
            Ok(self
                .activities
                .iter()
                .filter(|a| set.contains(a.account_id.as_str()))
                .cloned()
                .collect())
        }
        fn get_trading_activities(&self) -> wealthfolio_core::Result<Vec<Activity>> {
            unimplemented!()
        }
        fn get_income_activities(&self) -> wealthfolio_core::Result<Vec<Activity>> {
            unimplemented!()
        }
        fn get_contribution_activities(
            &self,
            _: &[String],
            _: DateTime<Utc>,
            _: DateTime<Utc>,
        ) -> wealthfolio_core::Result<Vec<ContributionActivity>> {
            unimplemented!()
        }
        fn search_activities(
            &self,
            _: i64,
            _: i64,
            _: Option<Vec<String>>,
            _: Option<Vec<String>>,
            _: Option<String>,
            _: Option<Sort>,
            _: Option<bool>,
            _: Option<NaiveDate>,
            _: Option<NaiveDate>,
            _: Option<Vec<String>>,
            _: Option<Vec<String>>,
            _: Option<Vec<String>>,
        ) -> wealthfolio_core::Result<ActivitySearchResponse> {
            unimplemented!()
        }
        async fn create_activity(&self, _: NewActivity) -> wealthfolio_core::Result<Activity> {
            unimplemented!()
        }
        async fn update_activity(&self, _: ActivityUpdate) -> wealthfolio_core::Result<Activity> {
            unimplemented!()
        }
        async fn delete_activity(&self, _: String) -> wealthfolio_core::Result<Activity> {
            unimplemented!()
        }
        async fn link_transfer_activities(
            &self,
            _: String,
            _: String,
        ) -> wealthfolio_core::Result<(Activity, Activity)> {
            unimplemented!()
        }
        async fn unlink_transfer_activities(
            &self,
            _: String,
            _: String,
        ) -> wealthfolio_core::Result<(Activity, Activity)> {
            unimplemented!()
        }
        async fn bulk_mutate_activities(
            &self,
            _: Vec<NewActivity>,
            _: Vec<ActivityUpdate>,
            _: Vec<String>,
        ) -> wealthfolio_core::Result<ActivityBulkMutationResult> {
            unimplemented!()
        }
        async fn create_activities(&self, _: Vec<NewActivity>) -> wealthfolio_core::Result<usize> {
            unimplemented!()
        }
        fn get_first_activity_date(
            &self,
            _: Option<&[String]>,
        ) -> wealthfolio_core::Result<Option<DateTime<Utc>>> {
            unimplemented!()
        }
        fn get_import_mapping(
            &self,
            _: &str,
            _: &str,
        ) -> wealthfolio_core::Result<Option<ImportMapping>> {
            unimplemented!()
        }
        async fn save_import_mapping(&self, _: &ImportMapping) -> wealthfolio_core::Result<()> {
            unimplemented!()
        }
        async fn link_account_template(
            &self,
            _: &str,
            _: &str,
            _: &str,
        ) -> wealthfolio_core::Result<()> {
            unimplemented!()
        }
        fn list_import_templates(&self) -> wealthfolio_core::Result<Vec<ImportTemplate>> {
            unimplemented!()
        }
        fn get_import_template(&self, _: &str) -> wealthfolio_core::Result<Option<ImportTemplate>> {
            unimplemented!()
        }
        async fn save_import_template(&self, _: &ImportTemplate) -> wealthfolio_core::Result<()> {
            unimplemented!()
        }
        async fn delete_import_template(&self, _: &str) -> wealthfolio_core::Result<()> {
            unimplemented!()
        }
        fn get_broker_sync_profile(
            &self,
            _: &str,
            _: &str,
        ) -> wealthfolio_core::Result<Option<ImportTemplate>> {
            unimplemented!()
        }
        async fn save_broker_sync_profile(
            &self,
            _: &ImportTemplate,
        ) -> wealthfolio_core::Result<()> {
            unimplemented!()
        }
        async fn link_broker_sync_profile(
            &self,
            _: &str,
            _: &str,
            _: &str,
        ) -> wealthfolio_core::Result<()> {
            unimplemented!()
        }
        fn get_income_activities_data(
            &self,
            _: Option<&[String]>,
        ) -> wealthfolio_core::Result<Vec<IncomeData>> {
            unimplemented!()
        }
        fn get_first_activity_date_overall(&self) -> wealthfolio_core::Result<DateTime<Utc>> {
            unimplemented!()
        }
        fn get_activity_bounds_for_assets(
            &self,
            _: &[String],
        ) -> wealthfolio_core::Result<HashMap<String, (Option<NaiveDate>, Option<NaiveDate>)>>
        {
            unimplemented!()
        }
        fn get_holdings_snapshot_bounds_for_assets(
            &self,
            _: &[String],
        ) -> wealthfolio_core::Result<HashMap<String, (Option<NaiveDate>, Option<NaiveDate>)>>
        {
            unimplemented!()
        }
        fn check_existing_duplicates(
            &self,
            _: &[String],
        ) -> wealthfolio_core::Result<HashMap<String, String>> {
            unimplemented!()
        }
        async fn bulk_upsert(
            &self,
            _: Vec<ActivityUpsert>,
        ) -> wealthfolio_core::Result<BulkUpsertResult> {
            unimplemented!()
        }
        async fn reassign_asset(&self, _: &str, _: &str) -> wealthfolio_core::Result<u32> {
            unimplemented!()
        }
        async fn get_activity_accounts_and_currencies_by_asset_id(
            &self,
            _: &str,
        ) -> wealthfolio_core::Result<(Vec<String>, Vec<String>)> {
            unimplemented!()
        }
    }

    fn mk_rule(id: &str, pattern: &str, tax: &str, cat: &str, priority: i32) -> CategorizationRule {
        CategorizationRule {
            id: id.to_string(),
            name: id.to_string(),
            pattern: pattern.to_string(),
            match_type: RuleMatchType::Contains,
            taxonomy_id: Some(tax.to_string()),
            category_id: Some(cat.to_string()),
            activity_type: None,
            amount_op: None,
            amount_value: None,
            amount_value2: None,
            priority,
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

    fn mk_assignment(
        activity_id: &str,
        tax: &str,
        cat: &str,
        source: &str,
    ) -> ActivityTaxonomyAssignment {
        ActivityTaxonomyAssignment {
            id: format!("a-{activity_id}-{tax}"),
            activity_id: activity_id.to_string(),
            taxonomy_id: tax.to_string(),
            category_id: cat.to_string(),
            weight: 10_000,
            source: source.to_string(),
            created_at: Utc::now().naive_utc(),
            updated_at: Utc::now().naive_utc(),
        }
    }

    #[tokio::test]
    async fn incompatible_savings_rule_does_not_block_a_spending_rule() {
        let rules_repo = Arc::new(MockRulesRepo {
            rules: Mutex::new(vec![
                mk_rule(
                    "savings",
                    "TRANSFER",
                    "savings_categories",
                    "cat_savings_investments",
                    10,
                ),
                mk_rule(
                    "spending",
                    "TRANSFER",
                    "spending_categories",
                    "cat_other",
                    1,
                ),
            ]),
        });
        let assignment_repo = Arc::new(MockAssignmentRepo::default());
        let activity_repo = Arc::new(MockActivityRepo {
            activities: vec![mk_activity("withdrawal", "acct1", "TRANSFER TO BROKER")],
            assignments: vec![],
        });
        let svc = CategorizationRulesService::new(
            rules_repo,
            activity_repo,
            Arc::new(ActivityTaxonomyAssignmentService::new(
                assignment_repo.clone(),
            )),
            Arc::new(MemoryPayees::default()),
        );

        let summary = svc
            .rerun_detailed(&["acct1".to_string()], true)
            .await
            .unwrap();
        assert_eq!(summary.matched, 1);
        assert_eq!(summary.decisions.changed, 1);
        assert_eq!(summary.decisions.incompatible, 0);
        let writes = assignment_repo.writes.lock().unwrap();
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].category_id, "cat_other");
    }

    #[tokio::test]
    async fn savings_rules_report_incompatible_withdrawals_and_accept_linked_transfers() {
        let rules_repo = Arc::new(MockRulesRepo {
            rules: Mutex::new(vec![mk_rule(
                "savings",
                "BROKER",
                "savings_categories",
                "cat_savings_investments",
                10,
            )]),
        });
        let assignment_repo = Arc::new(MockAssignmentRepo::default());
        let withdrawal = mk_activity("withdrawal", "acct1", "BROKER");
        let mut unlinked = mk_activity("unlinked", "acct1", "BROKER");
        unlinked.activity_type = "TRANSFER_OUT".to_string();
        let mut linked = unlinked.clone();
        linked.id = "linked".to_string();
        // The counterpart is outside the Spending scope, so only this leg is loaded.
        linked.source_group_id = Some("investment-transfer".to_string());
        let activity_repo = Arc::new(MockActivityRepo {
            activities: vec![withdrawal, unlinked, linked],
            assignments: vec![],
        });
        let svc = CategorizationRulesService::new(
            rules_repo,
            activity_repo,
            Arc::new(ActivityTaxonomyAssignmentService::new(
                assignment_repo.clone(),
            )),
            Arc::new(MemoryPayees::default()),
        );

        let summary = svc
            .rerun_detailed(&["acct1".to_string()], true)
            .await
            .unwrap();
        assert_eq!(summary.matched, 3);
        assert_eq!(summary.decisions.changed, 1);
        assert_eq!(summary.decisions.incompatible, 2);
        let writes = assignment_repo.writes.lock().unwrap();
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].activity_id, "linked");
        assert_eq!(writes[0].taxonomy_id, "savings_categories");
    }

    #[tokio::test]
    async fn incompatible_matches_skip_rows_categorized_in_their_own_taxonomy() {
        // A spending rule matching refund deposits, which are income.
        let rules_repo = Arc::new(MockRulesRepo {
            rules: Mutex::new(vec![mk_rule(
                "shopping",
                "AMZN",
                "spending_categories",
                "cat_shopping",
                10,
            )]),
        });
        let assignment_repo = Arc::new(MockAssignmentRepo::default());
        let mut categorized = mk_activity("categorized", "acct1", "AMZN REFUND");
        categorized.activity_type = "DEPOSIT".to_string();
        let mut uncategorized = categorized.clone();
        uncategorized.id = "uncategorized".to_string();
        let now = Utc::now().naive_utc();
        let activity_repo = Arc::new(MockActivityRepo {
            activities: vec![categorized, uncategorized],
            assignments: vec![ActivityTaxonomyAssignment {
                id: "manual-income".to_string(),
                activity_id: "categorized".to_string(),
                taxonomy_id: "income_sources".to_string(),
                category_id: "cat_income_other".to_string(),
                weight: 10_000,
                source: "manual".to_string(),
                created_at: now,
                updated_at: now,
            }],
        });
        let svc = CategorizationRulesService::new(
            rules_repo,
            activity_repo,
            Arc::new(ActivityTaxonomyAssignmentService::new(
                assignment_repo.clone(),
            )),
            Arc::new(MemoryPayees::default()),
        );

        for only_uncategorized in [true, false] {
            let summary = svc
                .rerun_detailed(&["acct1".to_string()], only_uncategorized)
                .await
                .unwrap();
            // Both still match, so the legacy numeric result is unchanged.
            assert_eq!(summary.matched, 2);
            assert_eq!(summary.decisions.incompatible, 1);
        }
        assert!(assignment_repo.writes.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn rerun_does_not_skip_cross_taxonomy_for_manual_income() {
        // Activity has a manual income_sources assignment and NO spending_categories
        // assignment. A rule targeting spending_categories should still apply.
        let rule = mk_rule("r1", "AMAZON", "spending_categories", "cat_food", 10);
        let rules_repo = Arc::new(MockRulesRepo {
            rules: Mutex::new(vec![rule]),
        });
        let assignment_repo = Arc::new(MockAssignmentRepo {
            existing: Mutex::new(vec![mk_assignment(
                "act1",
                "income_sources",
                "src_paycheck",
                "manual",
            )]),
            writes: Mutex::new(vec![]),
        });
        let activity_repo = Arc::new(MockActivityRepo {
            activities: vec![mk_activity("act1", "acct1", "AMAZON ORDER #123")],
            assignments: vec![],
        });
        let assignment_service = Arc::new(ActivityTaxonomyAssignmentService::new(
            assignment_repo.clone() as Arc<dyn ActivityTaxonomyAssignmentRepositoryTrait>,
        ));
        let svc = CategorizationRulesService::new(
            rules_repo as Arc<dyn CategorizationRulesRepositoryTrait>,
            activity_repo as Arc<dyn CashActivityServiceTrait>,
            assignment_service,
            Arc::new(MemoryPayees::default()),
        );

        let matched = svc
            .rerun_all(&["acct1".to_string()], /* only_uncategorized */ false)
            .await
            .unwrap();
        assert_eq!(matched, 1, "rule should have matched");

        let writes = assignment_repo.writes.lock().unwrap();
        assert_eq!(
            writes.len(),
            1,
            "spending_categories assignment should be written"
        );
        assert_eq!(writes[0].activity_id, "act1");
        assert_eq!(writes[0].taxonomy_id, "spending_categories");
        assert_eq!(writes[0].category_id, "cat_food");

        // The existing manual income_sources row is untouched — nothing was
        // written targeting (act1, income_sources).
        assert!(!writes.iter().any(|w| w.taxonomy_id == "income_sources"));
        let still_there = assignment_repo
            .existing
            .lock()
            .unwrap()
            .iter()
            .any(|a| a.taxonomy_id == "income_sources" && a.source == "manual");
        assert!(still_there);
    }

    #[tokio::test]
    async fn rerun_preserves_manual_same_taxonomy() {
        let rule = mk_rule("r1", "AMAZON", "spending_categories", "cat_food", 10);
        let rules_repo = Arc::new(MockRulesRepo {
            rules: Mutex::new(vec![rule]),
        });
        let assignment_repo = Arc::new(MockAssignmentRepo {
            existing: Mutex::new(vec![mk_assignment(
                "act1",
                "spending_categories",
                "cat_other",
                "manual",
            )]),
            writes: Mutex::new(vec![]),
        });
        let activity_repo = Arc::new(MockActivityRepo {
            activities: vec![mk_activity("act1", "acct1", "AMAZON ORDER #123")],
            assignments: vec![],
        });
        let assignment_service = Arc::new(ActivityTaxonomyAssignmentService::new(
            assignment_repo.clone() as Arc<dyn ActivityTaxonomyAssignmentRepositoryTrait>,
        ));
        let svc = CategorizationRulesService::new(
            rules_repo as Arc<dyn CategorizationRulesRepositoryTrait>,
            activity_repo as Arc<dyn CashActivityServiceTrait>,
            assignment_service,
            Arc::new(MemoryPayees::default()),
        );

        let _ = svc.rerun_all(&["acct1".to_string()], false).await.unwrap();
        let writes = assignment_repo.writes.lock().unwrap();
        assert!(
            writes.is_empty(),
            "manual same-taxonomy must block the rule"
        );
    }

    /// Rules changed while a run after a rule change waits for the lock start
    /// no run of their own: the waiting one reads the rules once it starts.
    /// A change after it started waits for one more.
    #[tokio::test]
    async fn rule_changes_share_the_run_that_is_waiting() {
        let rule = mk_rule("r1", "AMAZON", "spending_categories", "cat_food", 10);
        let rules_repo = Arc::new(MockRulesRepo {
            rules: Mutex::new(vec![rule]),
        });
        let activity_repo = Arc::new(MockActivityRepo {
            activities: vec![
                mk_activity("act1", "acct1", "AMAZON ORDER #123"),
                mk_activity("act2", "acct2", "AMAZON ORDER #456"),
            ],
            assignments: vec![],
        });
        let assignment_service = Arc::new(ActivityTaxonomyAssignmentService::new(Arc::new(
            MockAssignmentRepo::default(),
        )
            as Arc<dyn ActivityTaxonomyAssignmentRepositoryTrait>));
        let svc = Arc::new(CategorizationRulesService::new(
            rules_repo as Arc<dyn CategorizationRulesRepositoryTrait>,
            activity_repo as Arc<dyn CashActivityServiceTrait>,
            assignment_service,
            Arc::new(MemoryPayees::default()),
        ));
        let accounts = vec!["acct1".to_string()];

        // Another run holds the lock.
        let running = svc.rerun_lock.lock().await;
        let waiting = tokio::spawn({
            let (svc, accounts) = (svc.clone(), accounts.clone());
            async move { svc.rerun_after_rule_change(&accounts).await }
        });
        while svc.waiting_rule_change_run().is_none() {
            tokio::task::yield_now().await;
        }
        for _ in 0..3 {
            let skipped = svc.rerun_after_rule_change(&accounts).await.unwrap();
            assert!(skipped.is_none(), "the waiting run covers this change");
        }
        // An account opted in meanwhile joins the waiting run.
        let both = vec!["acct1".to_string(), "acct2".to_string()];
        let skipped = svc.rerun_after_rule_change(&both).await.unwrap();
        assert!(skipped.is_none(), "the waiting run covers this change");
        drop(running);
        let ran = waiting.await.unwrap().unwrap();
        assert_eq!(ran.map(|summary| summary.matched), Some(2));

        let after = svc.rerun_after_rule_change(&accounts).await.unwrap();
        assert!(after.is_some(), "a change after the run started runs again");
    }

    #[tokio::test]
    async fn concurrent_rerun_all_do_not_interleave() {
        // Two reruns are spawned concurrently against the same single matching
        // activity with `only_uncategorized=true`. With the rerun_lock in place,
        // the first rerun's write becomes visible to the second's skip-set
        // (the mock now mirrors writes into `existing`), so the second rerun
        // writes nothing. Without the lock, both skip-sets are built before
        // either write fires and the activity is written twice.
        let rule = mk_rule("r1", "AMAZON", "spending_categories", "cat_food", 10);
        let rules_repo = Arc::new(MockRulesRepo {
            rules: Mutex::new(vec![rule]),
        });
        let assignment_repo = Arc::new(MockAssignmentRepo::default());
        let activity_repo = Arc::new(MockActivityRepo {
            activities: vec![mk_activity("act1", "acct1", "AMAZON ORDER #123")],
            assignments: vec![],
        });
        let assignment_service = Arc::new(ActivityTaxonomyAssignmentService::new(
            assignment_repo.clone() as Arc<dyn ActivityTaxonomyAssignmentRepositoryTrait>,
        ));
        let svc = Arc::new(CategorizationRulesService::new(
            rules_repo as Arc<dyn CategorizationRulesRepositoryTrait>,
            activity_repo as Arc<dyn CashActivityServiceTrait>,
            assignment_service,
            Arc::new(MemoryPayees::default()),
        ));

        let svc_a = svc.clone();
        let svc_b = svc.clone();
        let (a, b) = tokio::join!(
            tokio::spawn(async move {
                svc_a
                    .rerun_all(&["acct1".to_string()], /* only_uncategorized */ true)
                    .await
            }),
            tokio::spawn(async move {
                svc_b
                    .rerun_all(&["acct1".to_string()], /* only_uncategorized */ true)
                    .await
            }),
        );
        a.unwrap().unwrap();
        b.unwrap().unwrap();

        let writes = assignment_repo.writes.lock().unwrap();
        assert_eq!(
            writes.len(),
            1,
            "with serialized reruns, the second rerun's skip-set must see the first's write and skip — got {} writes ({:?})",
            writes.len(),
            writes
                .iter()
                .map(|w| (w.activity_id.clone(), w.taxonomy_id.clone()))
                .collect::<Vec<_>>()
        );
    }

    #[tokio::test]
    async fn create_rejects_global_with_account_id() {
        let rules_repo = Arc::new(MockRulesRepo {
            rules: Mutex::new(vec![]),
        });
        let assignment_repo = Arc::new(MockAssignmentRepo::default());
        let assignment_service = Arc::new(ActivityTaxonomyAssignmentService::new(
            assignment_repo as Arc<dyn ActivityTaxonomyAssignmentRepositoryTrait>,
        ));
        let activity_repo = Arc::new(MockActivityRepo {
            activities: vec![],
            assignments: vec![],
        });
        let svc = CategorizationRulesService::new(
            rules_repo as Arc<dyn CategorizationRulesRepositoryTrait>,
            activity_repo as Arc<dyn CashActivityServiceTrait>,
            assignment_service,
            Arc::new(MemoryPayees::default()),
        );

        let err = svc
            .create(NewCategorizationRule {
                id: None,
                name: "x".to_string(),
                pattern: "AMAZON".to_string(),
                match_type: RuleMatchType::Contains,
                taxonomy_id: Some("spending_categories".to_string()),
                category_id: Some("cat_food".to_string()),
                activity_type: None,
                amount_op: None,
                amount_value: None,
                amount_value2: None,
                priority: 1,
                is_global: true,
                account_id: Some("acct1".to_string()),
                payee_id: None,
                match_payee_id: None,
                preset_id: None,
                preset_rule_key: None,
                preset_version: None,
            })
            .await
            .unwrap_err();
        assert!(err
            .to_string()
            .contains("global rule cannot also have an account_id"));
    }

    #[tokio::test]
    async fn create_rejects_account_scope_without_account_id() {
        let rules_repo = Arc::new(MockRulesRepo {
            rules: Mutex::new(vec![]),
        });
        let assignment_repo = Arc::new(MockAssignmentRepo::default());
        let assignment_service = Arc::new(ActivityTaxonomyAssignmentService::new(
            assignment_repo as Arc<dyn ActivityTaxonomyAssignmentRepositoryTrait>,
        ));
        let activity_repo = Arc::new(MockActivityRepo {
            activities: vec![],
            assignments: vec![],
        });
        let svc = CategorizationRulesService::new(
            rules_repo as Arc<dyn CategorizationRulesRepositoryTrait>,
            activity_repo as Arc<dyn CashActivityServiceTrait>,
            assignment_service,
            Arc::new(MemoryPayees::default()),
        );

        let err = svc
            .create(NewCategorizationRule {
                id: None,
                name: "x".to_string(),
                pattern: "AMAZON".to_string(),
                match_type: RuleMatchType::Contains,
                taxonomy_id: Some("spending_categories".to_string()),
                category_id: Some("cat_food".to_string()),
                activity_type: None,
                amount_op: None,
                amount_value: None,
                amount_value2: None,
                priority: 1,
                is_global: false,
                account_id: None,
                payee_id: None,
                match_payee_id: None,
                preset_id: None,
                preset_rule_key: None,
                preset_version: None,
            })
            .await
            .unwrap_err();
        assert!(err
            .to_string()
            .contains("Account-scoped rules require accountId"));
    }

    #[tokio::test]
    async fn create_rejects_invalid_regex_pattern() {
        let rules_repo = Arc::new(MockRulesRepo {
            rules: Mutex::new(vec![]),
        });
        let assignment_repo = Arc::new(MockAssignmentRepo::default());
        let assignment_service = Arc::new(ActivityTaxonomyAssignmentService::new(
            assignment_repo as Arc<dyn ActivityTaxonomyAssignmentRepositoryTrait>,
        ));
        let activity_repo = Arc::new(MockActivityRepo {
            activities: vec![],
            assignments: vec![],
        });
        let svc = CategorizationRulesService::new(
            rules_repo as Arc<dyn CategorizationRulesRepositoryTrait>,
            activity_repo as Arc<dyn CashActivityServiceTrait>,
            assignment_service,
            Arc::new(MemoryPayees::default()),
        );

        let err = svc
            .create(NewCategorizationRule {
                id: None,
                name: "bad regex".to_string(),
                pattern: "(unclosed".to_string(),
                match_type: RuleMatchType::Regex,
                taxonomy_id: Some("spending_categories".to_string()),
                category_id: Some("cat_food".to_string()),
                activity_type: None,
                amount_op: None,
                amount_value: None,
                amount_value2: None,
                priority: 1,
                is_global: true,
                account_id: None,
                payee_id: None,
                match_payee_id: None,
                preset_id: None,
                preset_rule_key: None,
                preset_version: None,
            })
            .await
            .unwrap_err();
        assert!(err.to_string().contains("Invalid regex pattern"));
    }

    #[tokio::test]
    async fn update_rejects_invalid_regex_pattern() {
        let rules_repo = Arc::new(MockRulesRepo {
            rules: Mutex::new(vec![mk_rule(
                "rule-1",
                "AMAZON",
                "spending_categories",
                "cat_food",
                1,
            )]),
        });
        let assignment_repo = Arc::new(MockAssignmentRepo::default());
        let assignment_service = Arc::new(ActivityTaxonomyAssignmentService::new(
            assignment_repo as Arc<dyn ActivityTaxonomyAssignmentRepositoryTrait>,
        ));
        let activity_repo = Arc::new(MockActivityRepo {
            activities: vec![],
            assignments: vec![],
        });
        let svc = CategorizationRulesService::new(
            rules_repo as Arc<dyn CategorizationRulesRepositoryTrait>,
            activity_repo as Arc<dyn CashActivityServiceTrait>,
            assignment_service,
            Arc::new(MemoryPayees::default()),
        );

        let err = svc
            .update(
                "rule-1",
                UpdateCategorizationRule {
                    pattern: Some("(unclosed".to_string()),
                    match_type: Some(RuleMatchType::Regex),
                    ..Default::default()
                },
            )
            .await
            .unwrap_err();
        assert!(err.to_string().contains("Invalid regex pattern"));
    }

    #[tokio::test]
    async fn import_preset_upgrades_unmodified_old_version_rule() {
        let preset = presets::load_preset("us").unwrap();
        let preset_rule = preset.rules.first().unwrap();
        let mut installed = mk_rule(
            "installed-rule",
            "OLD PATTERN",
            "spending_categories",
            "old_cat",
            1,
        );
        installed.preset_id = Some(preset.preset_id.clone());
        installed.preset_rule_key = Some(preset_rule.key.clone());
        installed.preset_version = Some("0.0.0".to_string());
        installed.preset_modified = false;

        let rules_repo = Arc::new(MockRulesRepo {
            rules: Mutex::new(vec![installed]),
        });
        let assignment_repo = Arc::new(MockAssignmentRepo::default());
        let assignment_service = Arc::new(ActivityTaxonomyAssignmentService::new(
            assignment_repo as Arc<dyn ActivityTaxonomyAssignmentRepositoryTrait>,
        ));
        let activity_repo = Arc::new(MockActivityRepo {
            activities: vec![],
            assignments: vec![],
        });
        let svc = CategorizationRulesService::new(
            rules_repo.clone() as Arc<dyn CategorizationRulesRepositoryTrait>,
            activity_repo as Arc<dyn CashActivityServiceTrait>,
            assignment_service,
            Arc::new(MemoryPayees::default()),
        );
        let mut resolver = HashMap::new();
        resolver.insert(
            preset_rule.category_key.clone(),
            ("spending_categories".to_string(), "new_cat".to_string()),
        );

        let result = svc.import_preset("us", &resolver).await.unwrap();

        assert_eq!(result.updated, 1);
        let rules = rules_repo.rules.lock().unwrap();
        let updated_rule = rules
            .iter()
            .find(|rule| rule.id == "installed-rule")
            .unwrap();
        assert_eq!(updated_rule.pattern, preset_rule.pattern);
        assert_eq!(updated_rule.priority, preset_rule.priority);
        assert_eq!(updated_rule.category_id.as_deref(), Some("new_cat"));
        assert_eq!(
            updated_rule.preset_version.as_deref(),
            Some(preset.preset_version.as_str())
        );
        assert!(!updated_rule.preset_modified);
    }

    #[tokio::test]
    async fn french_preset_upgrade_preserves_user_edits_and_is_idempotent() {
        let preset = presets::load_preset("fr").unwrap();
        assert_ne!(preset.preset_version, "2026-09.1");
        let mut electronics = mk_rule(
            "installed-electronics",
            "(?i)boulanger",
            "spending_categories",
            "shopping_electronics",
            82,
        );
        electronics.match_type = RuleMatchType::Regex;
        electronics.preset_id = Some("fr".to_string());
        electronics.preset_rule_key = Some("fr.electronics".to_string());
        electronics.preset_version = Some("2026-09.1".to_string());

        let mut edited = mk_rule(
            "edited-home",
            "CUSTOM ACTION RULE",
            "spending_categories",
            "shopping_home",
            99,
        );
        edited.preset_id = Some("fr".to_string());
        edited.preset_rule_key = Some("fr.home_goods".to_string());
        edited.preset_version = Some("2026-09.1".to_string());
        edited.preset_modified = true;

        let (svc, repo, _) = mk_svc(vec![electronics, edited.clone()], vec![]);
        let resolver = preset
            .rules
            .iter()
            .map(|rule| {
                (
                    rule.category_key.clone(),
                    ("spending_categories".to_string(), rule.category_key.clone()),
                )
            })
            .collect();

        let result = svc.import_preset("fr", &resolver).await.unwrap();
        assert_eq!(result.added, preset.rules.len() - 2);
        assert_eq!(result.updated, 1);
        assert_eq!(result.skipped_existing, 1);
        assert_eq!(result.skipped_unknown_category, 0);

        let upgraded = repo.get("installed-electronics").await.unwrap().unwrap();
        assert_eq!(
            upgraded.preset_version.as_deref(),
            Some(preset.preset_version.as_str())
        );
        assert!(upgraded.pattern.contains(r"\bboulanger\b"));
        let preserved = repo.get("edited-home").await.unwrap().unwrap();
        assert_eq!(preserved.pattern, edited.pattern);
        assert_eq!(preserved.priority, edited.priority);
        assert_eq!(preserved.preset_version, edited.preset_version);
        assert!(preserved.preset_modified);

        let repeated = svc.import_preset("fr", &resolver).await.unwrap();
        assert_eq!(repeated.added, 0);
        assert_eq!(repeated.updated, 0);
        assert_eq!(repeated.skipped_existing, preset.rules.len());
    }

    #[tokio::test]
    async fn preset_import_and_upgrade_keep_rule_activity_types() {
        let preset = presets::load_preset("it").unwrap();
        let mut groceries = mk_rule(
            "installed-groceries",
            "(?i)esselunga",
            "spending_categories",
            "groceries",
            80,
        );
        groceries.match_type = RuleMatchType::Regex;
        groceries.preset_id = Some("it".to_string());
        groceries.preset_rule_key = Some("it.food_groceries".to_string());
        groceries.preset_version = Some("0.0.0".to_string());

        let (svc, repo, _) = mk_svc(vec![groceries], vec![]);
        let result = svc.import_preset("it", &resolver_for("it")).await.unwrap();
        assert_eq!(result.added, preset.rules.len() - 1);
        assert_eq!(result.updated, 1);

        let activity_type_of = |key: &str| {
            let rules = repo.rules.lock().unwrap();
            rules
                .iter()
                .find(|rule| rule.preset_rule_key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("rule {key} should be installed"))
                .activity_type
                .clone()
        };
        assert_eq!(
            activity_type_of("it.food_groceries").as_deref(),
            Some("WITHDRAWAL")
        );
        assert_eq!(
            activity_type_of("it.income_salary").as_deref(),
            Some("DEPOSIT")
        );
        assert_eq!(activity_type_of("it.fees_bank"), None);

        let (svc, repo, _) = mk_svc(vec![], vec![]);
        svc.import_preset("fr", &resolver_for("fr")).await.unwrap();
        assert!(repo
            .rules
            .lock()
            .unwrap()
            .iter()
            .all(|rule| rule.activity_type.is_none()));
    }

    fn resolver_for(preset_id: &str) -> HashMap<String, (String, String)> {
        presets::load_preset(preset_id)
            .unwrap()
            .rules
            .iter()
            .map(|rule| {
                (
                    rule.category_key.clone(),
                    ("spending_categories".to_string(), rule.category_key.clone()),
                )
            })
            .collect()
    }

    fn dec(s: &str) -> Decimal {
        s.parse().unwrap()
    }

    fn mk_svc(
        rules: Vec<CategorizationRule>,
        activities: Vec<Activity>,
    ) -> (
        CategorizationRulesService,
        Arc<MockRulesRepo>,
        Arc<MockAssignmentRepo>,
    ) {
        let rules_repo = Arc::new(MockRulesRepo {
            rules: Mutex::new(rules),
        });
        let assignment_repo = Arc::new(MockAssignmentRepo::default());
        let assignment_service = Arc::new(ActivityTaxonomyAssignmentService::new(
            assignment_repo.clone() as Arc<dyn ActivityTaxonomyAssignmentRepositoryTrait>,
        ));
        let activity_repo = Arc::new(MockActivityRepo {
            activities,
            assignments: vec![],
        });
        let svc = CategorizationRulesService::new(
            rules_repo.clone() as Arc<dyn CategorizationRulesRepositoryTrait>,
            activity_repo as Arc<dyn CashActivityServiceTrait>,
            assignment_service,
            Arc::new(MemoryPayees::default()),
        );
        (svc, rules_repo, assignment_repo)
    }

    fn base_new_rule() -> NewCategorizationRule {
        NewCategorizationRule {
            id: None,
            name: "amount rule".to_string(),
            pattern: "AMAZON".to_string(),
            match_type: RuleMatchType::Contains,
            taxonomy_id: Some("spending_categories".to_string()),
            category_id: Some("cat_food".to_string()),
            activity_type: None,
            amount_op: None,
            amount_value: None,
            amount_value2: None,
            priority: 1,
            is_global: true,
            account_id: None,
            payee_id: None,
            match_payee_id: None,
            preset_id: None,
            preset_rule_key: None,
            preset_version: None,
        }
    }

    #[test]
    fn validate_rule_amount_matrix() {
        // Positive: every operator with a value; between inclusive of equal bounds; zero.
        for op in [
            RuleAmountOp::Eq,
            RuleAmountOp::Gt,
            RuleAmountOp::Gte,
            RuleAmountOp::Lt,
            RuleAmountOp::Lte,
        ] {
            assert!(validate_rule_amount(Some(op), Some(dec("10.50")), None).is_ok());
        }
        assert!(validate_rule_amount(
            Some(RuleAmountOp::Between),
            Some(dec("10")),
            Some(dec("20"))
        )
        .is_ok());
        assert!(validate_rule_amount(
            Some(RuleAmountOp::Between),
            Some(dec("10")),
            Some(dec("10"))
        )
        .is_ok());
        assert!(validate_rule_amount(Some(RuleAmountOp::Eq), Some(dec("0")), None).is_ok());
        assert!(validate_rule_amount(None, None, None).is_ok());

        // Negative: missing value, missing upper, swapped bounds, negative values.
        assert!(validate_rule_amount(Some(RuleAmountOp::Gt), None, None).is_err());
        assert!(validate_rule_amount(Some(RuleAmountOp::Between), Some(dec("10")), None).is_err());
        assert!(validate_rule_amount(
            Some(RuleAmountOp::Between),
            Some(dec("20")),
            Some(dec("10"))
        )
        .is_err());
        assert!(validate_rule_amount(Some(RuleAmountOp::Gt), Some(dec("-1")), None).is_err());
        assert!(
            validate_rule_amount(Some(RuleAmountOp::Between), Some(dec("1")), Some(dec("-2")))
                .is_err()
        );
    }

    #[tokio::test]
    async fn create_normalizes_amount_condition() {
        let (svc, _, _) = mk_svc(vec![], vec![]);

        // Values without an operator are dropped rather than stored.
        let mut no_op = base_new_rule();
        no_op.amount_value = Some(dec("50"));
        no_op.amount_value2 = Some(dec("60"));
        let created = svc.create(no_op).await.unwrap();
        assert_eq!(created.amount_op, None);
        assert_eq!(created.amount_value, None);
        assert_eq!(created.amount_value2, None);

        // A non-between operator drops the stale upper value.
        let mut gt = base_new_rule();
        gt.amount_op = Some(RuleAmountOp::Gt);
        gt.amount_value = Some(dec("100"));
        gt.amount_value2 = Some(dec("200"));
        let created = svc.create(gt).await.unwrap();
        assert_eq!(created.amount_op, Some(RuleAmountOp::Gt));
        assert_eq!(created.amount_value, Some(dec("100")));
        assert_eq!(created.amount_value2, None);
    }

    #[tokio::test]
    async fn create_rejects_invalid_amount_conditions() {
        let (svc, _, _) = mk_svc(vec![], vec![]);

        let mut missing_value = base_new_rule();
        missing_value.amount_op = Some(RuleAmountOp::Gte);
        let err = svc.create(missing_value).await.unwrap_err();
        assert!(err.to_string().contains("requires a value"));

        let mut swapped = base_new_rule();
        swapped.amount_op = Some(RuleAmountOp::Between);
        swapped.amount_value = Some(dec("55"));
        swapped.amount_value2 = Some(dec("45"));
        let err = svc.create(swapped).await.unwrap_err();
        assert!(err.to_string().contains("less than or equal"));

        let mut negative = base_new_rule();
        negative.amount_op = Some(RuleAmountOp::Lt);
        negative.amount_value = Some(dec("-5"));
        let err = svc.create(negative).await.unwrap_err();
        assert!(err.to_string().contains("cannot be negative"));
    }

    #[tokio::test]
    async fn update_clearing_op_clears_values() {
        let mut rule = mk_rule("r1", "AMAZON", "spending_categories", "cat_food", 1);
        rule.amount_op = Some(RuleAmountOp::Between);
        rule.amount_value = Some(dec("10"));
        rule.amount_value2 = Some(dec("20"));
        let (svc, _, _) = mk_svc(vec![rule], vec![]);

        let updated = svc
            .update(
                "r1",
                UpdateCategorizationRule {
                    amount_op: Some(None),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(updated.amount_op, None);
        assert_eq!(updated.amount_value, None);
        assert_eq!(updated.amount_value2, None);
    }

    #[tokio::test]
    async fn update_changing_op_from_between_drops_upper_value() {
        let mut rule = mk_rule("r1", "AMAZON", "spending_categories", "cat_food", 1);
        rule.amount_op = Some(RuleAmountOp::Between);
        rule.amount_value = Some(dec("10"));
        rule.amount_value2 = Some(dec("20"));
        let (svc, _, _) = mk_svc(vec![rule], vec![]);

        let updated = svc
            .update(
                "r1",
                UpdateCategorizationRule {
                    amount_op: Some(Some(RuleAmountOp::Gt)),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(updated.amount_op, Some(RuleAmountOp::Gt));
        assert_eq!(updated.amount_value, Some(dec("10")));
        assert_eq!(updated.amount_value2, None);
    }

    #[tokio::test]
    async fn update_rejects_swapped_between_bounds() {
        let mut rule = mk_rule("r1", "AMAZON", "spending_categories", "cat_food", 1);
        rule.amount_op = Some(RuleAmountOp::Between);
        rule.amount_value = Some(dec("10"));
        rule.amount_value2 = Some(dec("20"));
        let (svc, _, _) = mk_svc(vec![rule], vec![]);

        // Raising the lower value above the existing upper must be rejected.
        let err = svc
            .update(
                "r1",
                UpdateCategorizationRule {
                    amount_value: Some(Some(dec("100"))),
                    ..Default::default()
                },
            )
            .await
            .unwrap_err();
        assert!(err.to_string().contains("less than or equal"));
    }

    fn mk_activity_amt(id: &str, account: &str, notes: &str, amount: &str) -> Activity {
        let mut a = mk_activity(id, account, notes);
        a.amount = Some(amount.parse().unwrap());
        a
    }

    #[tokio::test]
    async fn rerun_applies_amount_condition() {
        let mut rule = mk_rule("r1", "TRANSFER", "spending_categories", "cat_savings", 5);
        rule.amount_op = Some(RuleAmountOp::Gte);
        rule.amount_value = Some(dec("1000"));
        let (svc, _, assignment_repo) = mk_svc(
            vec![rule],
            vec![
                mk_activity_amt("small", "acct1", "TRANSFER TO SAVINGS", "50"),
                mk_activity_amt("large", "acct1", "TRANSFER TO SAVINGS", "1500"),
                // Signed amounts are compared unsigned.
                mk_activity_amt("negative", "acct1", "TRANSFER TO SAVINGS", "-2000"),
                // No amount at all: never matches an amount-conditioned rule.
                mk_activity("no_amount", "acct1", "TRANSFER TO SAVINGS"),
            ],
        );

        let matched = svc.rerun_all(&["acct1".to_string()], false).await.unwrap();
        assert_eq!(matched, 2);

        let writes = assignment_repo.writes.lock().unwrap();
        let mut written: Vec<&str> = writes.iter().map(|w| w.activity_id.as_str()).collect();
        written.sort();
        assert_eq!(written, vec!["large", "negative"]);
    }

    /// After the change, an import puts the statement text in the description
    /// and leaves notes empty. A rule written against that text when it was
    /// the note still categorizes the row. Preview plans with the same
    /// `plan_rerun`.
    #[tokio::test]
    async fn a_rule_on_the_old_note_text_matches_a_newly_imported_row() {
        let rule = mk_rule("r1", "TESCO", "spending_categories", "cat_food", 5);
        let mut imported = mk_activity("imported", "acct1", "");
        imported.notes = None;
        imported.description = Some("CARD TESCO STORES 3021".to_string());
        let mut edited = mk_activity("edited", "acct1", "Weekly shop");
        edited.description = Some("CARD TESCO STORES 3021".to_string());
        let (svc, _, assignment_repo) = mk_svc(
            vec![rule],
            vec![imported, edited, mk_activity("other", "acct1", "RENT")],
        );

        let matched = svc.rerun_all(&["acct1".to_string()], false).await.unwrap();
        assert_eq!(matched, 2);

        let writes = assignment_repo.writes.lock().unwrap();
        let mut written: Vec<&str> = writes.iter().map(|w| w.activity_id.as_str()).collect();
        written.sort();
        assert_eq!(written, vec!["edited", "imported"]);
    }

    /// A row with no note still matches a rule for an empty note, with or
    /// without a description.
    #[tokio::test]
    async fn a_row_without_a_note_still_matches_an_empty_note_regex() {
        let mut rule = mk_rule("r1", "^$", "spending_categories", "cat_misc", 5);
        rule.match_type = RuleMatchType::Regex;
        let mut bare = mk_activity("bare", "acct1", "");
        bare.notes = None;
        let mut described = mk_activity("described", "acct1", "");
        described.notes = None;
        described.description = Some("CARD TESCO".to_string());
        let (svc, _, _) = mk_svc(vec![rule], vec![bare, described]);

        let matched = svc.rerun_all(&["acct1".to_string()], false).await.unwrap();
        assert_eq!(matched, 2);
    }

    // ----- payees ----------------------------------------------------------

    fn payee_service(
        rules: Vec<CategorizationRule>,
        activities: Vec<Activity>,
        payees: &Arc<MemoryPayees>,
    ) -> (CategorizationRulesService, Arc<MockAssignmentRepo>) {
        payees
            .texts
            .lock()
            .unwrap()
            .extend(activities.iter().filter_map(|activity| {
                let text = crate::payees::bank_text(
                    None,
                    activity.description.as_deref(),
                    activity.notes.as_deref(),
                )?;
                Some((activity.id.clone(), text.to_string()))
            }));
        let assignment_repo = Arc::new(MockAssignmentRepo::default());
        let service = CategorizationRulesService::new(
            Arc::new(MockRulesRepo {
                rules: Mutex::new(rules),
            }),
            Arc::new(MockActivityRepo {
                activities,
                assignments: vec![],
            }),
            Arc::new(ActivityTaxonomyAssignmentService::new(
                assignment_repo.clone(),
            )),
            payees.clone(),
        );
        (service, assignment_repo)
    }

    fn linked(payee: &str, source: &str) -> Option<(Option<String>, String)> {
        Some((Some(payee.to_string()), source.to_string()))
    }

    /// A preview counts the rows without a payee that a rule would give its
    /// payee: not one the user cleared, nor a linked transfer, and none for
    /// a rule that sets no payee.
    #[tokio::test]
    async fn a_rule_preview_counts_the_rows_it_would_give_a_payee() {
        let mut linked_leg = mk_activity("linked", "acct1", "ONLINE ORDER");
        linked_leg.activity_type = "TRANSFER_OUT".to_string();
        linked_leg.source_group_id = Some("g1".to_string());
        let activities = vec![
            mk_activity("mine", "acct1", "ONLINE ORDER"),
            mk_activity("none", "acct1", "ONLINE ORDER"),
            mk_activity("named", "acct1", "ONLINE ORDER"),
            mk_activity("cleared", "acct1", "ONLINE ORDER"),
            linked_leg,
        ];
        let payees = Arc::new(MemoryPayees::default());
        payees.add_payee("Shop");
        payees.set_link("mine", Some("Shop"), None, "manual");
        payees.set_link("named", None, Some("Elsewhere"), "import");
        payees.set_link("cleared", None, None, "manual");
        let (service, _) = payee_service(vec![], activities, &payees);
        let sets_shop = NewCategorizationRule {
            pattern: "online order".into(),
            taxonomy_id: None,
            category_id: None,
            payee_id: Some("Shop".into()),
            ..base_new_rule()
        };
        let accounts = ["acct1".to_string()];
        let preview = service
            .preview_rule(&accounts, sets_shop.clone())
            .await
            .unwrap();
        assert_eq!((preview.match_count, preview.without_payee_count), (5, 2));

        let category_rule = NewCategorizationRule {
            pattern: "online order".into(),
            ..base_new_rule()
        };
        let preview = service
            .preview_rule(&accounts, category_rule.clone())
            .await
            .unwrap();
        assert_eq!(preview.without_payee_count, 0);

        // Without the payees, a rule that sets one cannot say what it does.
        payees
            .fail_reads
            .store(true, std::sync::atomic::Ordering::SeqCst);
        assert!(service.preview_rule(&accounts, sets_shop).await.is_err());
        assert!(service.preview_rule(&accounts, category_rule).await.is_ok());
    }

    /// A preview reads every row of the accounts as a run does, counts those
    /// that show another payee than the one the rule sets, lists the newest
    /// first, and writes nothing.
    #[tokio::test]
    async fn a_rule_preview_lists_what_the_rule_would_match() {
        let dated = |id: &str, notes: &str, day: i64| {
            let mut activity = mk_activity(id, "acct1", notes);
            activity.activity_date = Utc::now() - chrono::Duration::days(day);
            activity
        };
        let activities = vec![
            dated("mine", "AMAZON.COM*1", 3),
            dated("theirs", "AMAZON MKTPL*2", 1),
            dated("none", "Amazon Prime", 2),
            dated("costco", "COSTCO WHSE", 0),
            {
                let mut other = dated("elsewhere", "AMAZON.COM*3", 0);
                other.account_id = "acct2".into();
                other
            },
        ];
        let payees = Arc::new(MemoryPayees::default());
        payees.add_payee("Amazon");
        payees.add_payee("Shop");
        payees.set_link("mine", Some("Amazon"), None, "manual");
        payees.set_link("theirs", Some("Shop"), None, "manual");
        let (service, assignments) = payee_service(vec![], activities, &payees);
        let draft = NewCategorizationRule {
            pattern: "amazon".into(),
            taxonomy_id: None,
            category_id: None,
            payee_id: Some("Amazon".into()),
            ..base_new_rule()
        };

        let preview = service
            .preview_rule(&["acct1".to_string()], draft.clone())
            .await
            .unwrap();
        assert_eq!((preview.match_count, preview.other_payee_count), (3, 1));
        let rows: Vec<(&str, Option<&str>, Option<&str>)> = preview
            .examples
            .iter()
            .map(|row| {
                (
                    row.activity_id.as_str(),
                    row.text.as_deref(),
                    row.payee_id.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            rows,
            [
                ("theirs", Some("AMAZON MKTPL*2"), Some("Shop")),
                ("none", Some("Amazon Prime"), None),
                ("mine", Some("AMAZON.COM*1"), Some("Amazon")),
            ]
        );
        assert_eq!(payees.writes.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert!(assignments.writes.lock().unwrap().is_empty());

        let category_rule = NewCategorizationRule {
            pattern: "amazon".into(),
            ..base_new_rule()
        };
        let preview = service
            .preview_rule(&["acct1".to_string()], category_rule)
            .await
            .unwrap();
        assert_eq!((preview.match_count, preview.other_payee_count), (3, 0));

        let bad_regex = NewCategorizationRule {
            pattern: "(".into(),
            match_type: RuleMatchType::Regex,
            ..draft
        };
        assert!(service
            .preview_rule(&["acct1".to_string()], bad_regex)
            .await
            .is_err());
    }

    /// The offer for "chosen", a transaction of Corner Cafe that the user put
    /// in Coffee: the winning rule, the payee's own, and the priority.
    async fn offer_for(
        rules: Vec<CategorizationRule>,
        chosen_before: &[&str],
    ) -> Option<(Option<String>, Option<String>, i32)> {
        let payees = Arc::new(MemoryPayees::default());
        payees.add_payee("Corner Cafe");
        let mut activities = vec![mk_activity("chosen", "acct1", "CORNER CAFE 12")];
        let mut assignments = vec![mk_assignment(
            "chosen",
            "spending_categories",
            "cat_coffee",
            "manual",
        )];
        for (n, category) in chosen_before.iter().enumerate() {
            let id = format!("before-{n}");
            activities.push(mk_activity(&id, "acct1", "CORNER CAFE 12"));
            assignments.push(mk_assignment(
                &id,
                "spending_categories",
                category,
                "manual",
            ));
        }
        for activity in &activities {
            payees.set_link(&activity.id, Some("Corner Cafe"), None, "manual");
        }
        offer(rules, activities, assignments, payees)
            .await
            .map(|offer| {
                (
                    offer.winning_rule.map(|rule| rule.id),
                    offer.own_rule.map(|rule| rule.id),
                    offer.priority,
                )
            })
    }

    async fn offer(
        rules: Vec<CategorizationRule>,
        activities: Vec<Activity>,
        assignments: Vec<ActivityTaxonomyAssignment>,
        payees: Arc<MemoryPayees>,
    ) -> Option<RuleOffer> {
        let assignment_repo = Arc::new(MockAssignmentRepo::default());
        let service = CategorizationRulesService::new(
            Arc::new(MockRulesRepo {
                rules: Mutex::new(rules),
            }),
            Arc::new(MockActivityRepo {
                activities,
                assignments,
            }),
            Arc::new(ActivityTaxonomyAssignmentService::new(
                assignment_repo.clone(),
            )),
            payees.clone(),
        );
        let offer = service
            .rule_offer(&["acct1".to_string()], "chosen")
            .await
            .unwrap();
        assert!(assignment_repo.writes.lock().unwrap().is_empty());
        assert_eq!(payees.writes.load(std::sync::atomic::Ordering::SeqCst), 0);
        offer
    }

    fn text_rule(id: &str, pattern: &str, category: &str, priority: i32) -> CategorizationRule {
        mk_rule(id, pattern, "spending_categories", category, priority)
    }

    #[tokio::test]
    async fn a_rule_offer_depends_on_the_rule_that_decides_now() {
        let preset = || CategorizationRule {
            match_type: RuleMatchType::Regex,
            ..text_rule("preset", "CORNER CAFE|BISTRO", "cat_dining", 90)
        };
        let some = |id: &str| Some(id.to_string());

        // No rule: a new one.
        assert_eq!(offer_for(vec![], &[]).await, Some((None, None, 0)));
        // A rule already gives the category.
        assert_eq!(
            offer_for(vec![payee_rule("own", "Corner Cafe", "cat_coffee", 0)], &[]).await,
            None
        );
        // The payee's own rule gives another, by payee or by its whole name.
        for own in [
            payee_rule("own", "Corner Cafe", "cat_dining", 5),
            text_rule("own", "corner cafe", "cat_dining", 5),
        ] {
            assert_eq!(
                offer_for(vec![own], &[]).await,
                Some((some("own"), some("own"), 5))
            );
        }
        // A rule for more than the payee: an exception that wins over it.
        for broad in [preset(), text_rule("preset", "CAFE", "cat_dining", 90)] {
            assert_eq!(
                offer_for(vec![broad], &[]).await,
                Some((some("preset"), None, 91))
            );
        }
        // The payee's own rule loses, whatever it gives: raise it.
        for category in ["cat_coffee", "cat_dining"] {
            assert_eq!(
                offer_for(
                    vec![preset(), payee_rule("own", "Corner Cafe", category, 0)],
                    &[]
                )
                .await,
                Some((some("preset"), some("own"), 91))
            );
        }
    }

    #[tokio::test]
    async fn a_rule_offer_follows_the_users_choices_for_the_payee() {
        // The payee's usual category does it without a rule.
        assert_eq!(offer_for(vec![], &["cat_coffee"]).await, None);
        // The choices disagree.
        assert_eq!(offer_for(vec![], &["cat_gifts"]).await, None);
        // Choices of what the rule gives do not count against a new one.
        let rules = || vec![payee_rule("own", "Corner Cafe", "cat_dining", 0)];
        assert!(offer_for(rules(), &["cat_dining", "cat_dining"])
            .await
            .is_some());
        assert_eq!(offer_for(rules(), &["cat_gifts"]).await, None);
    }

    /// The offer for "chosen", a transaction with this bank text and no payee
    /// that the user put in Coffee: the winning rule, the merchant's own, the
    /// priority, and what a new rule matches.
    async fn text_offer_for(
        text: &str,
        rules: Vec<CategorizationRule>,
        chosen_before: &[(&str, &str)],
    ) -> Option<(Option<String>, Option<String>, i32, String)> {
        let row = |id: &str, text: &str| Activity {
            notes: None,
            description: Some(text.to_string()),
            source_system: Some("CSV".to_string()),
            ..mk_activity(id, "acct1", "")
        };
        let manual =
            |id: &str, category| mk_assignment(id, "spending_categories", category, "manual");
        let mut activities = vec![row("chosen", text)];
        let mut assignments = vec![manual("chosen", "cat_coffee")];
        for (n, (text, category)) in chosen_before.iter().enumerate() {
            let id = format!("before-{n}");
            activities.push(row(&id, text));
            assignments.push(manual(&id, category));
        }
        offer(rules, activities, assignments, Default::default())
            .await
            .map(|offer| {
                (
                    offer.winning_rule.map(|rule| rule.id),
                    offer.own_rule.map(|rule| rule.id),
                    offer.priority,
                    offer.text.unwrap().pattern,
                )
            })
    }

    #[tokio::test]
    async fn without_a_payee_the_offer_is_for_the_merchant_in_the_bank_text() {
        const TEXT: &str = "POS PURCHASE CORNER COFFEE #12 TORONTO ON";
        let some = |id: &str| Some(id.to_string());
        let pattern = || "CORNER COFFEE".to_string();

        assert_eq!(
            text_offer_for(TEXT, vec![], &[]).await,
            Some((None, None, 0, pattern()))
        );
        // A rule already gives the category.
        assert_eq!(
            text_offer_for(TEXT, vec![text_rule("own", "COFFEE", "cat_coffee", 0)], &[]).await,
            None
        );
        // The merchant's own rule, and one for more than the merchant.
        assert_eq!(
            text_offer_for(
                TEXT,
                vec![text_rule("own", "corner coffee", "cat_dining", 5)],
                &[]
            )
            .await,
            Some((some("own"), some("own"), 5, pattern()))
        );
        assert_eq!(
            text_offer_for(
                TEXT,
                vec![text_rule("broad", "COFFEE", "cat_dining", 90)],
                &[]
            )
            .await,
            Some((some("broad"), None, 91, pattern()))
        );
        // Nothing is learned without a payee, so agreeing choices still get
        // the offer; choices for the same merchant that disagree do not.
        for (text, category, offered) in [
            ("CORNER COFFEE 0042", "cat_coffee", true),
            ("CORNER COFFEE 0042", "cat_gifts", false),
            ("CORNER BAKERY 0042", "cat_gifts", true),
        ] {
            assert_eq!(
                text_offer_for(TEXT, vec![], &[(text, category)])
                    .await
                    .is_some(),
                offered,
                "{text} {category}"
            );
        }
        // Texts that name no merchant, or too short a one.
        for text in ["E-TRANSFER ROSS SMITH", "CHEQUE 104", "BP 1234"] {
            assert_eq!(text_offer_for(text, vec![], &[]).await, None, "{text}");
        }
    }

    #[tokio::test]
    async fn a_transaction_the_user_typed_gets_no_text_rule() {
        for (source, offered) in [
            (Some("CSV"), true),
            (Some("SNAPTRADE"), true),
            (Some("MANUAL"), false),
        ] {
            let mut row = mk_activity("chosen", "acct1", "Lunch with Sam");
            row.source_system = source.map(str::to_string);
            let chosen = mk_assignment("chosen", "spending_categories", "cat_coffee", "manual");
            let offer = offer(vec![], vec![row], vec![chosen], Default::default()).await;
            assert_eq!(offer.is_some(), offered, "{source:?}");
        }
    }

    #[tokio::test]
    async fn no_rule_is_offered_without_a_choice_of_the_user() {
        let coffee = |source| {
            vec![mk_assignment(
                "chosen",
                "spending_categories",
                "cat_coffee",
                source,
            )]
        };
        let row = || mk_activity("chosen", "acct1", "CORNER CAFE 12");
        let payees = || {
            let payees = Arc::new(MemoryPayees::default());
            payees.add_payee("Corner Cafe");
            payees.set_link("chosen", Some("Corner Cafe"), None, "manual");
            payees
        };
        let mut transfer = row();
        transfer.activity_type = "TRANSFER_OUT".to_string();
        transfer.source_group_id = Some("g1".to_string());
        let mut elsewhere = row();
        elsewhere.account_id = "acct2".to_string();

        assert!(offer(vec![], vec![row()], coffee("manual"), payees())
            .await
            .is_some());
        for (row, assignments) in [
            (row(), coffee("rule")),
            (row(), vec![]),
            (transfer, coffee("manual")),
            (elsewhere, coffee("manual")),
        ] {
            assert_eq!(offer(vec![], vec![row], assignments, payees()).await, None);
        }
    }

    /// The new priority is enough to win: the matcher picks the offered rule.
    #[test]
    fn the_offered_priority_wins_over_the_deciding_rule() {
        let rules = [
            text_rule("broad", "CAFE", "cat_dining", 90),
            text_rule("new", "CORNER CAFE", "cat_coffee", 91),
        ];
        let compiled = compile_rules(&rules, &PayeeDirectory::default());
        let activity = mk_activity("a", "acct1", "CORNER CAFE 12");
        let subject = RuleSubject::new(&activity, None, None);
        let winner = match_compiled_for_taxonomy(&compiled, Some("spending_categories"), &subject);
        assert_eq!(winner.unwrap().rule.id, "new");
    }

    /// A preview counts only what saving the rule categorizes: uncategorized
    /// transactions of the category's own kind.
    #[tokio::test]
    async fn a_rule_preview_counts_the_uncategorized_rows() {
        let mut income = mk_activity("income", "acct1", "AMAZON");
        income.activity_type = "DEPOSIT".to_string();
        let service = CategorizationRulesService::new(
            Arc::new(MockRulesRepo {
                rules: Mutex::new(vec![]),
            }),
            Arc::new(MockActivityRepo {
                activities: vec![
                    mk_activity("open", "acct1", "AMAZON"),
                    mk_activity("done", "acct1", "AMAZON"),
                    income,
                ],
                assignments: vec![mk_assignment(
                    "done",
                    "spending_categories",
                    "cat_x",
                    "rule",
                )],
            }),
            Arc::new(ActivityTaxonomyAssignmentService::new(Arc::new(
                MockAssignmentRepo::default(),
            ))),
            Arc::new(MemoryPayees::default()),
        );
        let accounts = ["acct1".to_string()];
        let preview = service
            .preview_rule(&accounts, base_new_rule())
            .await
            .unwrap();
        assert_eq!((preview.match_count, preview.uncategorized_count), (3, 1));
        let without_category = NewCategorizationRule {
            taxonomy_id: None,
            category_id: None,
            activity_type: Some("WITHDRAWAL".into()),
            ..base_new_rule()
        };
        let preview = service
            .preview_rule(&accounts, without_category)
            .await
            .unwrap();
        assert_eq!(preview.uncategorized_count, 0);
    }

    /// Many rules are previewed from one read of the transactions, with the
    /// counts a preview of each rule gives, in the order they were sent.
    #[tokio::test]
    async fn many_rules_are_previewed_from_one_read() {
        let mut linked_leg = mk_activity("linked", "acct1", "ONLINE ORDER");
        linked_leg.activity_type = "TRANSFER_OUT".to_string();
        linked_leg.source_group_id = Some("g1".to_string());
        let activities = vec![
            mk_activity("mine", "acct1", "ONLINE ORDER"),
            mk_activity("none", "acct1", "ONLINE ORDER"),
            mk_activity("named", "acct1", "ONLINE ORDER"),
            mk_activity("cleared", "acct1", "ONLINE ORDER"),
            mk_activity("cafe", "acct1", "CORNER CAFE"),
            linked_leg,
        ];
        let payees = Arc::new(MemoryPayees::default());
        payees.add_payee("Shop");
        payees.add_payee("Cafe");
        payees.set_link("mine", Some("Shop"), None, "manual");
        payees.set_link("named", None, Some("Elsewhere"), "import");
        payees.set_link("cleared", None, None, "manual");
        payees.set_link("cafe", Some("Cafe"), None, "manual");
        let (service, assignments) = payee_service(vec![], activities, &payees);
        let sets = |pattern: &str, payee: &str| NewCategorizationRule {
            pattern: pattern.into(),
            taxonomy_id: None,
            category_id: None,
            payee_id: Some(payee.into()),
            ..base_new_rule()
        };
        let drafts = vec![
            sets("online order", "Shop"),
            sets("order", "Cafe"),
            sets("cafe", "Cafe"),
            sets("nothing like it", "Shop"),
            NewCategorizationRule {
                pattern: "online".into(),
                ..base_new_rule()
            },
        ];
        let accounts = ["acct1".to_string()];

        let mut one_by_one = Vec::new();
        for draft in &drafts {
            let mut preview = service
                .preview_rule(&accounts, draft.clone())
                .await
                .unwrap();
            preview.examples.clear();
            one_by_one.push(preview);
        }
        let reads = payees.link_reads.load(std::sync::atomic::Ordering::SeqCst);
        let batch = service
            .preview_rule_counts(&accounts, drafts.clone())
            .await
            .unwrap();
        assert_eq!(batch, one_by_one);
        assert_eq!(
            payees.link_reads.load(std::sync::atomic::Ordering::SeqCst) - reads,
            1
        );
        let counts: Vec<_> = batch
            .iter()
            .map(|p| (p.match_count, p.other_payee_count, p.without_payee_count))
            .collect();
        assert_eq!(
            counts,
            [(5, 0, 2), (5, 1, 2), (1, 0, 0), (0, 0, 0), (5, 0, 0)]
        );
        assert_eq!(payees.writes.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert!(assignments.writes.lock().unwrap().is_empty());

        // One invalid rule fails them all; so do too many.
        let mut with_bad = drafts.clone();
        with_bad.push(NewCategorizationRule {
            pattern: "(".into(),
            match_type: RuleMatchType::Regex,
            ..base_new_rule()
        });
        assert!(service
            .preview_rule_counts(&accounts, with_bad)
            .await
            .is_err());
        let too_many = vec![drafts[0].clone(); MAX_RULE_PREVIEW_BATCH + 1];
        assert!(service
            .preview_rule_counts(&accounts, too_many)
            .await
            .is_err());
        assert!(service
            .preview_rule_counts(&[], drafts)
            .await
            .unwrap()
            .iter()
            .all(|p| *p == RulePreview::default()));
    }

    /// Both modes resolve rows without a payee, and drop one a rule set that
    /// no rule sets any more. Only an overwriting run changes one an import
    /// set, and it keeps it when nothing else is found. What the user chose or
    /// cleared, a payee that was deleted, a transfer between the user's
    /// accounts and a row without an imported name are left alone, and notes
    /// never make a payee.
    #[tokio::test]
    async fn a_run_sets_payees_in_its_mode() {
        let ids = [
            "new",
            "known",
            "wrong",
            "by_rule",
            "manual",
            "cleared",
            "deleted",
            "moved_in",
            "moved_out",
            "note_only",
        ];
        let mut activities: Vec<Activity> = ids
            .iter()
            .map(|id| mk_activity(id, "acct1", "CAFE NERO"))
            .collect();
        for activity in &mut activities {
            let transfer_type = match activity.id.as_str() {
                "moved_in" => "TRANSFER_IN",
                "moved_out" => "TRANSFER_OUT",
                _ => continue,
            };
            activity.activity_type = transfer_type.to_string();
            activity.source_group_id = Some("pair".to_string());
        }

        for overwrite in [false, true] {
            let payees = Arc::new(MemoryPayees::default());
            for id in ["Known", "Wrong", "Ruled", "Chosen"] {
                payees.add_payee(id);
            }
            for history in ["h1", "h2"] {
                payees.set_link(history, Some("Known"), Some("KNOWN*1"), "manual");
            }
            payees.set_link("new", None, Some("New  Shop"), "import");
            payees.set_link("known", None, Some("known*1"), "import");
            payees.set_link("wrong", Some("Wrong"), Some("KNOWN*1"), "import");
            payees.set_link("by_rule", Some("Ruled"), None, "rule");
            payees.set_link("manual", Some("Chosen"), Some("KNOWN*1"), "manual");
            payees.set_link("cleared", None, Some("Cleared"), "manual");
            payees.set_link("deleted", Some("gone"), Some("Deleted"), "import");
            payees.set_link("moved_in", None, Some("Own account"), "import");
            payees.set_link("moved_out", None, Some("Own account"), "import");

            let (service, _) = payee_service(vec![], activities.clone(), &payees);
            let preview = service
                .preview_rerun(&["acct1".to_string()], !overwrite)
                .await
                .unwrap();
            assert_eq!(payees.writes.load(std::sync::atomic::Ordering::SeqCst), 0);
            let summary = service
                .rerun_detailed(&["acct1".to_string()], !overwrite)
                .await
                .unwrap();
            let writes = payees.writes.load(std::sync::atomic::Ordering::SeqCst);
            assert_eq!(writes, if overwrite { 4 } else { 3 });
            assert_eq!(
                (preview.payees_changed, summary.payees_changed),
                (writes, writes)
            );

            assert_eq!(payees.link("new"), linked("New  Shop", "import"));
            assert_eq!(payees.link("known"), linked("Known", "import"));
            let corrected = if overwrite { "Known" } else { "Wrong" };
            assert_eq!(payees.link("wrong"), linked(corrected, "import"));
            assert_eq!(payees.link("by_rule"), None);
            assert_eq!(payees.link("manual"), linked("Chosen", "manual"));
            assert_eq!(payees.link("cleared"), Some((None, "manual".into())));
            assert_eq!(payees.link("deleted"), linked("gone", "import"));
            assert_eq!(payees.link("moved_in"), Some((None, "import".into())));
            assert_eq!(payees.link("moved_out"), Some((None, "import".into())));
            assert_eq!(payees.link("note_only"), None);
            assert_eq!(payees.payees.lock().unwrap().len(), 5);

            // A second run finds nothing left to set.
            let writes = payees.writes.load(std::sync::atomic::Ordering::SeqCst);
            service
                .rerun_all(&["acct1".to_string()], !overwrite)
                .await
                .unwrap();
            assert_eq!(
                payees.writes.load(std::sync::atomic::Ordering::SeqCst),
                writes
            );
        }
    }

    /// A row without an imported name gets the payee its exact description,
    /// else its note, was given before. A text the history does not know
    /// makes no payee, and a lone correction does not outvote what the app
    /// found for a text such as `PAYPAL *`.
    #[tokio::test]
    async fn a_description_finds_the_payee_it_was_given_before() {
        const JOES: &str = "JOES DINER 0042 SPRINGFIELD IL";
        let described = |id: &str, text: &str| {
            let mut activity = mk_activity(id, "acct1", "");
            activity.description = Some(text.to_string());
            activity
        };
        let activities = vec![
            described("chosen", JOES),
            described("chosen_too", JOES),
            described("same", JOES),
            mk_activity("noted", "acct1", JOES),
            described("other_store", "JOES DINER 0117 SHELBYVILLE IL"),
            described("unknown", "BURGER BARN"),
            described("pp_hand", "PAYPAL *"),
            described("pp_1", "PAYPAL *"),
            described("pp_2", "PAYPAL *"),
            described("pp_new", "PAYPAL *"),
        ];
        let payees = Arc::new(MemoryPayees::default());
        for id in ["Joe's Diner", "Shop A", "Shop B"] {
            payees.add_payee(id);
        }
        payees.set_link("chosen", Some("Joe's Diner"), None, "manual");
        payees.set_link("chosen_too", Some("Joe's Diner"), None, "manual");
        payees.set_link("pp_hand", Some("Shop A"), None, "manual");
        payees.set_link("pp_1", Some("Shop B"), None, "import");
        payees.set_link("pp_2", Some("Shop B"), None, "import");
        let (service, _) = payee_service(vec![], activities, &payees);
        let summary = service
            .rerun_detailed(&["acct1".to_string()], true)
            .await
            .unwrap();
        assert_eq!(summary.payees_changed, 2);
        assert_eq!(payees.link("same"), linked("Joe's Diner", "import"));
        assert_eq!(payees.link("noted"), linked("Joe's Diner", "import"));
        assert_eq!(payees.link("other_store"), None);
        assert_eq!(payees.link("unknown"), None);
        // One correction alone decides no description, and the app's own
        // links on it do not vote.
        assert_eq!(payees.link("pp_new"), None);
        assert_eq!(payees.link("pp_hand"), linked("Shop A", "manual"));
        assert_eq!(payees.payees.lock().unwrap().len(), 3, "no payee is made");
    }

    /// A description that many payees share, such as `CARD PAYMENT`, is not
    /// spread by one correction: only two that agree, and more than half of
    /// those made, decide it.
    #[tokio::test]
    async fn a_shared_description_needs_agreeing_corrections() {
        const JOES: Option<&str> = Some("Joe's Diner");
        // `None`: a row the user cleared.
        for (hand, changed) in [
            (&[JOES][..], 0),
            (&[JOES, JOES], 38),
            (&[JOES, Some("Hydro")], 0),
            (&[JOES, JOES, None, None], 0),
            (&[JOES, JOES, JOES, None], 36),
        ] {
            let activities: Vec<Activity> = (0..40)
                .map(|n| {
                    let mut activity = mk_activity(&format!("row{n:02}"), "acct1", "");
                    activity.description = Some("CARD PAYMENT".to_string());
                    activity
                })
                .collect();
            let payees = Arc::new(MemoryPayees::default());
            for payee in ["Joe's Diner", "Hydro"] {
                payees.add_payee(payee);
            }
            for (n, payee) in hand.iter().enumerate() {
                payees.set_link(&format!("row{n:02}"), *payee, None, "manual");
            }
            let (service, _) = payee_service(vec![], activities, &payees);
            let summary = service
                .rerun_detailed(&["acct1".to_string()], true)
                .await
                .unwrap();
            assert_eq!(summary.payees_changed, changed, "{hand:?}");
            // A second run finds no more: the links it made do not vote.
            let again = service
                .rerun_detailed(&["acct1".to_string()], true)
                .await
                .unwrap();
            assert_eq!(again.payees_changed, 0, "{hand:?}");
        }
    }

    /// A rule written against the old note text matches the payee column,
    /// which no longer lands in the notes; a missing name matches nothing.
    #[tokio::test]
    async fn rules_test_the_imported_payee_name_on_its_own() {
        let payees = Arc::new(MemoryPayees::default());
        payees.set_link("named", None, Some(" Cafe Nero "), "import");
        let mut exact = mk_rule("exact", "cafe nero", "spending_categories", "cat_food", 1);
        exact.match_type = RuleMatchType::Exact;
        let mut blank = mk_rule("blank", "", "spending_categories", "cat_blank", 9);
        blank.match_type = RuleMatchType::Exact;
        let activities = vec![
            mk_activity("named", "acct1", "Lunch"),
            mk_activity("unnamed", "acct1", "Lunch"),
        ];
        let (service, assignments) = payee_service(vec![exact, blank], activities, &payees);
        let summary = service
            .rerun_detailed(&["acct1".to_string()], true)
            .await
            .unwrap();
        assert_eq!(summary.matched, 1);
        let writes = assignments.writes.lock().unwrap();
        assert_eq!(writes.len(), 1);
        assert_eq!(
            (
                writes[0].activity_id.as_str(),
                writes[0].category_id.as_str()
            ),
            ("named", "cat_food")
        );
    }

    /// The rows are categorized also when their payees cannot be written or
    /// read; without reading them, the imported names cannot match.
    #[tokio::test]
    async fn a_payee_failure_does_not_keep_rows_from_being_categorized() {
        use std::sync::atomic::Ordering;
        for (fail_reads, categorized) in [(false, 2), (true, 1)] {
            let payees = Arc::new(MemoryPayees::default());
            payees.fail_reads.store(fail_reads, Ordering::SeqCst);
            payees.fail_writes.store(true, Ordering::SeqCst);
            payees.set_link("by_name", None, Some("CAFE NERO"), "import");
            let rule = mk_rule("r", "CAFE", "spending_categories", "cat_food", 1);
            let activities = vec![
                mk_activity("by_note", "acct1", "CAFE"),
                mk_activity("by_name", "acct1", "Lunch"),
            ];
            let (service, assignments) = payee_service(vec![rule], activities, &payees);
            let preview = service
                .preview_rerun(&["acct1".to_string()], true)
                .await
                .unwrap();
            assert_eq!(preview.matched, categorized);
            let summary = service
                .rerun_detailed(&["acct1".to_string()], true)
                .await
                .unwrap();
            assert_eq!(summary.matched, categorized);
            assert_eq!(assignments.writes.lock().unwrap().len(), categorized);
            assert_eq!(payees.link("by_name"), Some((None, "import".into())));
        }
    }

    /// Learning counts each row's payee, so a run that could not set or read
    /// them learns nothing, and its preview does not offer to.
    #[tokio::test]
    async fn a_payee_failure_also_skips_learning() {
        use std::sync::atomic::Ordering;
        let ids = ["chosen-1", "chosen-2", "open", "unresolved"];
        let chosen = |id: &str| ActivityTaxonomyAssignment {
            id: id.into(),
            activity_id: id.into(),
            taxonomy_id: "spending_categories".into(),
            category_id: "cat_food".into(),
            weight: 10_000,
            source: "manual".into(),
            created_at: Utc::now().naive_utc(),
            updated_at: Utc::now().naive_utc(),
        };
        let accounts = ["acct1".to_string()];
        for (fail_reads, fail_writes, previewed, learned) in [
            (false, false, 1, 1),
            (false, true, 1, 0),
            (true, false, 0, 0),
        ] {
            let payees = Arc::new(MemoryPayees::default());
            payees.add_payee("Cafe");
            for id in ["chosen-1", "chosen-2", "open"] {
                payees.set_link(id, Some("Cafe"), None, "manual");
            }
            // Gives the payee pass something to write.
            payees.set_link("unresolved", None, Some("New"), "import");
            payees.fail_reads.store(fail_reads, Ordering::SeqCst);
            payees.fail_writes.store(fail_writes, Ordering::SeqCst);
            let assignment_repo = Arc::new(MockAssignmentRepo::default());
            let service = CategorizationRulesService::new(
                Arc::new(MockRulesRepo {
                    rules: Mutex::new(vec![]),
                }),
                Arc::new(MockActivityRepo {
                    activities: ids.map(|id| mk_activity(id, "acct1", "Lunch")).into(),
                    assignments: vec![chosen("chosen-1"), chosen("chosen-2")],
                }),
                Arc::new(ActivityTaxonomyAssignmentService::new(
                    assignment_repo.clone(),
                )),
                payees,
            );
            let preview = service.preview_rerun(&accounts, true).await.unwrap();
            assert_eq!(preview.decisions.eligible, previewed);
            let run = service.rerun_detailed(&accounts, true).await.unwrap();
            assert_eq!((run.matched, run.decisions.changed), (0, learned));
            assert_eq!(assignment_repo.writes.lock().unwrap().len(), learned);
        }
    }

    /// A run over one account learns from the choices made in the other
    /// opted-in accounts, and writes only to its own.
    #[tokio::test]
    async fn a_run_learns_from_every_opted_in_account() {
        let chosen = |id: &str| ActivityTaxonomyAssignment {
            id: id.into(),
            activity_id: id.into(),
            taxonomy_id: "spending_categories".into(),
            category_id: "cat_food".into(),
            weight: 10_000,
            source: "manual".into(),
            created_at: Utc::now().naive_utc(),
            updated_at: Utc::now().naive_utc(),
        };
        let payees = Arc::new(MemoryPayees::default());
        payees.add_payee("Cafe");
        for id in ["chosen-1", "chosen-2", "open-1", "open-2"] {
            payees.set_link(id, Some("Cafe"), None, "manual");
        }
        let assignment_repo = Arc::new(MockAssignmentRepo::default());
        let service = CategorizationRulesService::new(
            Arc::new(MockRulesRepo {
                rules: Mutex::new(vec![]),
            }),
            Arc::new(MockActivityRepo {
                activities: vec![
                    mk_activity("chosen-1", "checking", "Lunch"),
                    mk_activity("chosen-2", "checking", "Lunch"),
                    mk_activity("open-1", "checking", "Lunch"),
                    mk_activity("open-2", "card", "Lunch"),
                ],
                assignments: vec![chosen("chosen-1"), chosen("chosen-2")],
            }),
            Arc::new(ActivityTaxonomyAssignmentService::new(
                assignment_repo.clone(),
            )),
            payees,
        );
        let card = ["card".to_string()];

        let preview = service.preview_rerun(&card, true).await.unwrap();
        assert_eq!(preview.decisions.eligible, 1);
        service.rerun_detailed(&card, true).await.unwrap();
        let writes = assignment_repo.writes.lock().unwrap();
        let written: Vec<_> = writes
            .iter()
            .map(|w| {
                (
                    w.activity_id.as_str(),
                    w.category_id.as_str(),
                    w.source.as_str(),
                )
            })
            .collect();
        assert_eq!(written, [("open-2", "cat_food", "history")]);
    }

    fn payee_rule(id: &str, payee: &str, category: &str, priority: i32) -> CategorizationRule {
        let mut rule = mk_rule(id, "", "spending_categories", category, priority);
        rule.match_type = RuleMatchType::Payee;
        rule.match_payee_id = Some(payee.to_string());
        rule
    }

    /// A payee set by hand gives its rows the category of a "payee is" rule,
    /// also in place of one a rule set for the old payee, or else the payee's
    /// usual category while they are uncategorized. Only those rows, and never
    /// Without the payees, a payee changed by hand changes no category: a
    /// text rule alone could replace one the payee's rule would not.
    #[tokio::test]
    async fn a_payee_set_by_hand_changes_no_category_when_payees_cannot_be_read() {
        let payees = Arc::new(MemoryPayees::default());
        payees.add_payee("Cafe");
        payees.set_link("row", Some("Cafe"), None, "manual");
        payees
            .fail_reads
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let assignments = vec![mk_assignment(
            "row",
            "spending_categories",
            "cat_imported",
            "import",
        )];
        let assignment_repo = Arc::new(MockAssignmentRepo::default());
        *assignment_repo.existing.lock().unwrap() = assignments.clone();
        let service = CategorizationRulesService::new(
            Arc::new(MockRulesRepo {
                rules: Mutex::new(vec![
                    payee_rule("cafe", "Cafe", "cat_cafe", 9),
                    mk_rule("text", "LUNCH", "spending_categories", "cat_text", 1),
                ]),
            }),
            Arc::new(MockActivityRepo {
                activities: vec![mk_activity("row", "acct1", "LUNCH")],
                assignments,
            }),
            Arc::new(ActivityTaxonomyAssignmentService::new(
                assignment_repo.clone(),
            )),
            payees.clone(),
        );

        service.categorize_by_payee(&["row".into()]).await;

        assert!(assignment_repo.writes.lock().unwrap().is_empty());
    }

    /// over a category the user chose.
    #[tokio::test]
    async fn a_payee_set_by_hand_categorizes_its_rows() {
        let payees = Arc::new(MemoryPayees::default());
        payees.add_payee("Cafe");
        payees.add_payee("Bakery");
        for id in ["set", "categorized", "ruled", "other"] {
            payees.set_link(id, Some("Cafe"), None, "manual");
        }
        payees.set_link("bread", Some("Bakery"), None, "manual");
        for id in ["voted-1", "voted-2"] {
            payees.set_link(id, Some("Bakery"), None, "manual");
        }
        let activities = [
            "set",
            "categorized",
            "ruled",
            "other",
            "bread",
            "voted-1",
            "voted-2",
        ]
        .iter()
        .map(|id| mk_activity(id, "acct1", "LUNCH"))
        .collect();
        let assignments = vec![
            mk_assignment("categorized", "spending_categories", "cat_mine", "manual"),
            mk_assignment("ruled", "spending_categories", "cat_old", "rule"),
            mk_assignment("voted-1", "spending_categories", "cat_bread", "manual"),
            mk_assignment("voted-2", "spending_categories", "cat_bread", "manual"),
        ];
        let assignment_repo = Arc::new(MockAssignmentRepo::default());
        *assignment_repo.existing.lock().unwrap() = assignments.clone();
        let service = CategorizationRulesService::new(
            Arc::new(MockRulesRepo {
                rules: Mutex::new(vec![payee_rule("cafe", "Cafe", "cat_cafe", 1)]),
            }),
            Arc::new(MockActivityRepo {
                activities,
                assignments,
            }),
            Arc::new(ActivityTaxonomyAssignmentService::new(
                assignment_repo.clone(),
            )),
            payees.clone(),
        );

        service
            .categorize_by_payee(&[
                "set".into(),
                "categorized".into(),
                "ruled".into(),
                "bread".into(),
            ])
            .await;

        let mut written: Vec<_> = assignment_repo
            .writes
            .lock()
            .unwrap()
            .iter()
            .map(|w| (w.activity_id.clone(), w.category_id.clone()))
            .collect();
        written.sort();
        assert_eq!(
            written,
            [
                ("bread".to_string(), "cat_bread".to_string()),
                ("ruled".to_string(), "cat_cafe".to_string()),
                ("set".to_string(), "cat_cafe".to_string()),
            ]
        );
    }

    /// Rules see the payee a row has after its payee was set in the same run:
    /// by a rule, from its imported name or by hand. Where a set payee was
    /// refused, they see the one the row kept. A preview finds the same, and
    /// when the payees cannot be written, rules see the stored ones.
    #[tokio::test]
    async fn rules_match_the_payee_a_row_has_after_the_payee_pass() {
        use std::sync::atomic::Ordering;
        let ids = [
            "by_rule", "by_name", "by_hand", "cleared", "existing", "missing",
        ];
        let activities: Vec<Activity> = ids
            .iter()
            .map(|id| mk_activity(id, "acct1", "SQ COFFEE"))
            .collect();
        let mut sets_cafe = mk_rule("sets", "COFFEE", "spending_categories", "none", 50);
        sets_cafe.taxonomy_id = None;
        sets_cafe.category_id = None;
        sets_cafe.payee_id = Some("Cafe".into());
        let rules = vec![
            sets_cafe,
            payee_rule("cafe", "Cafe", "cat_cafe", 9),
            payee_rule("other", "Other", "cat_other", 8),
        ];

        for (overwrite, fail_writes) in [(false, false), (true, false), (false, true)] {
            let payees = Arc::new(MemoryPayees::default());
            payees.add_payee("Cafe");
            payees.add_payee("Other");
            payees.set_link("by_hand", Some("Other"), None, "manual");
            payees.set_link("cleared", None, None, "manual");
            payees.set_link("existing", Some("Other"), None, "import");
            payees.set_link("missing", Some("gone"), None, "import");
            payees.fail_writes.store(fail_writes, Ordering::SeqCst);

            let (service, assignments) = payee_service(rules.clone(), activities.clone(), &payees);
            let accounts = ["acct1".to_string()];
            let preview = service.preview_rerun(&accounts, !overwrite).await.unwrap();
            let summary = service.rerun_detailed(&accounts, !overwrite).await.unwrap();
            let mut categories: Vec<(String, String)> = assignments
                .writes
                .lock()
                .unwrap()
                .iter()
                .map(|write| (write.activity_id.clone(), write.category_id.clone()))
                .collect();
            categories.sort();
            let expected: &[(&str, &str)] = match (overwrite, fail_writes) {
                (_, true) => &[("by_hand", "cat_other"), ("existing", "cat_other")],
                (false, _) => &[
                    ("by_hand", "cat_other"),
                    ("by_name", "cat_cafe"),
                    ("by_rule", "cat_cafe"),
                    ("existing", "cat_other"),
                ],
                (true, _) => &[
                    ("by_hand", "cat_other"),
                    ("by_name", "cat_cafe"),
                    ("by_rule", "cat_cafe"),
                    ("existing", "cat_cafe"),
                ],
            };
            let expected: Vec<(String, String)> = expected
                .iter()
                .map(|(id, category)| (id.to_string(), category.to_string()))
                .collect();
            assert_eq!(categories, expected, "overwrite {overwrite}");
            // A row without a match is not counted: the rule that only sets a
            // payee is not in the category pool.
            assert_eq!(summary.matched, expected.len());
            if !fail_writes {
                assert_eq!(preview.matched, summary.matched);
                assert_eq!(preview.decisions.eligible, expected.len());
            }
        }
    }

    /// A rule that only sets a payee changes no category, so the preview and
    /// the run say how many payees it changes, and never one set by hand. In
    /// both modes it takes over a payee another rule set: it wins now.
    #[tokio::test]
    async fn a_rule_that_only_sets_a_payee_says_what_it_changes() {
        let activities: Vec<Activity> = ["none", "by_rule", "already", "by_hand", "cleared"]
            .iter()
            .map(|id| mk_activity(id, "acct1", "SQ COFFEE"))
            .collect();
        let mut sets_cafe = mk_rule("sets", "COFFEE", "spending_categories", "none", 50);
        sets_cafe.taxonomy_id = None;
        sets_cafe.category_id = None;
        sets_cafe.payee_id = Some("Cafe".into());

        for overwrite in [false, true] {
            let payees = Arc::new(MemoryPayees::default());
            payees.add_payee("Cafe");
            payees.add_payee("Other");
            payees.set_link("by_rule", Some("Other"), None, "rule");
            payees.set_link("already", Some("Cafe"), None, "rule");
            payees.set_link("by_hand", Some("Other"), None, "manual");
            payees.set_link("cleared", None, None, "manual");
            let (service, _) = payee_service(vec![sets_cafe.clone()], activities.clone(), &payees);
            let accounts = ["acct1".to_string()];
            let preview = service.preview_rerun(&accounts, !overwrite).await.unwrap();
            let summary = service.rerun_detailed(&accounts, !overwrite).await.unwrap();
            for result in [preview, summary] {
                assert_eq!(
                    (
                        result.matched,
                        result.decisions.changed,
                        result.payees_changed
                    ),
                    (0, 0, 2)
                );
            }
            assert_eq!(payees.link("by_rule"), linked("Cafe", "rule"));
            assert_eq!(payees.link("by_hand"), linked("Other", "manual"));
            assert_eq!(payees.link("cleared"), Some((None, "manual".into())));
        }
    }

    /// A payee a rule set goes, in both modes, once no rule sets a payee on
    /// its row: the rule was deleted or no longer matches. A row the rule
    /// still matches keeps it, and so do payees set by hand or by an import.
    /// The row is then resolved as any row without a payee: its imported
    /// name finds one.
    #[tokio::test]
    async fn a_payee_no_rule_sets_any_more_goes() {
        let activities: Vec<Activity> = [
            ("matched", "SQ COFFEE"),
            ("unmatched", "TESCO STORES"),
            ("named", "TESCO STORES"),
            ("by_hand", "TESCO STORES"),
            ("imported", "TESCO STORES"),
        ]
        .iter()
        .map(|(id, text)| mk_activity(id, "acct1", text))
        .collect();
        let mut sets_cafe = mk_rule("sets", "COFFEE", "spending_categories", "none", 50);
        sets_cafe.taxonomy_id = None;
        sets_cafe.category_id = None;
        sets_cafe.payee_id = Some("Cafe".into());

        for (rules, overwrite) in [
            (vec![sets_cafe.clone()], false),
            (vec![sets_cafe.clone()], true),
            (vec![], false),
            (vec![], true),
        ] {
            let case = format!("{} rules, overwrite {overwrite}", rules.len());
            let rule_deleted = rules.is_empty();
            let payees = Arc::new(MemoryPayees::default());
            payees.add_payee("Cafe");
            payees.set_link("matched", Some("Cafe"), None, "rule");
            payees.set_link("unmatched", Some("Cafe"), None, "rule");
            payees.set_link("named", Some("Cafe"), Some("Tesco"), "rule");
            payees.set_link("by_hand", Some("Cafe"), None, "manual");
            payees.set_link("imported", Some("Cafe"), Some("Cafe"), "import");
            let (service, _) = payee_service(rules, activities.clone(), &payees);
            let accounts = ["acct1".to_string()];
            let preview = service.preview_rerun(&accounts, !overwrite).await.unwrap();
            let summary = service.rerun_detailed(&accounts, !overwrite).await.unwrap();
            let changed = if rule_deleted { 3 } else { 2 };
            assert_eq!(preview.payees_changed, changed, "{case}");
            assert_eq!(summary.payees_changed, changed, "{case}");

            let matched = if rule_deleted {
                None
            } else {
                linked("Cafe", "rule")
            };
            assert_eq!(payees.link("matched"), matched, "{case}");
            assert_eq!(payees.link("unmatched"), None, "{case}");
            assert_eq!(payees.link("named"), linked("Tesco", "import"), "{case}");
            assert_eq!(payees.link("by_hand"), linked("Cafe", "manual"), "{case}");
            assert_eq!(payees.link("imported"), linked("Cafe", "import"), "{case}");
        }
    }

    /// A payee a rule set follows the rule that wins now, in both modes: when
    /// the row's text changed to another rule's, or its rule now sets another
    /// payee. A row whose rule still wins keeps its payee.
    #[tokio::test]
    async fn a_payee_a_rule_set_follows_the_rule_that_wins_now() {
        let sets = |id: &str, pattern: &str, payee: &str| {
            let mut rule = mk_rule(id, pattern, "spending_categories", "none", 10);
            rule.taxonomy_id = None;
            rule.category_id = None;
            rule.payee_id = Some(payee.into());
            rule
        };
        let rules = vec![
            sets("cafe", "CORNER CAFE", "Cafe"),
            sets("mart", "MEGA MART", "Mart"),
        ];
        let activities: Vec<Activity> = [
            ("posted", "MEGA MART #12"),
            ("repointed", "SQ *CORNER CAFE"),
            ("kept", "SQ *CORNER CAFE"),
        ]
        .iter()
        .map(|(id, text)| mk_activity(id, "acct1", text))
        .collect();
        for overwrite in [false, true] {
            let payees = Arc::new(MemoryPayees::default());
            for payee in ["Cafe", "Mart", "Old Cafe"] {
                payees.add_payee(payee);
            }
            payees.set_link("posted", Some("Cafe"), None, "rule");
            payees.set_link("repointed", Some("Old Cafe"), None, "rule");
            payees.set_link("kept", Some("Cafe"), None, "rule");
            let (service, _) = payee_service(rules.clone(), activities.clone(), &payees);
            let accounts = ["acct1".to_string()];
            let preview = service.preview_rerun(&accounts, !overwrite).await.unwrap();
            let summary = service.rerun_detailed(&accounts, !overwrite).await.unwrap();
            assert_eq!(preview.payees_changed, 2, "overwrite {overwrite}");
            assert_eq!(summary.payees_changed, 2, "overwrite {overwrite}");
            assert_eq!(payees.link("posted"), linked("Mart", "rule"));
            assert_eq!(payees.link("repointed"), linked("Cafe", "rule"));
            assert_eq!(payees.link("kept"), linked("Cafe", "rule"));
        }
    }

    /// A transfer linked between the user's accounts gets no payee, also one
    /// to savings, which still counts as saving: not from a rule, nor from its
    /// imported name. An unlinked transfer out still counts as spending and
    /// gets one.
    #[tokio::test]
    async fn a_linked_transfer_to_savings_gets_no_payee() {
        let mut sets_broker = mk_rule("broker", "BROKER", "spending_categories", "none", 10);
        sets_broker.taxonomy_id = None;
        sets_broker.category_id = None;
        sets_broker.payee_id = Some("Broker".into());
        let transfer = |id: &str, group: Option<&str>| {
            let mut activity = mk_activity(id, "acct1", "BROKER TRANSFER");
            activity.activity_type = "TRANSFER_OUT".to_string();
            // The other leg is outside Spending, so this one is saving.
            activity.source_group_id = group.map(str::to_string);
            activity
        };
        let activities = vec![
            transfer("by_rule", Some("g1")),
            transfer("named", Some("g2")),
            transfer("unlinked", None),
            // Its payee was set before it was linked, by the rule that still
            // matches it.
            transfer("linked_late", Some("g3")),
        ];
        for overwrite in [false, true] {
            let payees = Arc::new(MemoryPayees::default());
            payees.add_payee("Broker");
            payees.set_link("named", None, Some("Brokerage"), "import");
            payees.set_link("linked_late", Some("Broker"), None, "rule");
            let (service, _) =
                payee_service(vec![sets_broker.clone()], activities.clone(), &payees);
            service
                .rerun_detailed(&["acct1".to_string()], !overwrite)
                .await
                .unwrap();
            assert_eq!(payees.link("by_rule"), None, "overwrite {overwrite}");
            assert_eq!(
                payees.link("named"),
                Some((None, "import".to_string())),
                "overwrite {overwrite}"
            );
            assert_eq!(payees.link("unlinked"), linked("Broker", "rule"));
            assert_eq!(payees.link("linked_late"), None, "overwrite {overwrite}");
        }
    }

    /// Without reading the payees, no rule that matches one applies, and a
    /// rule never creates or sets one.
    #[tokio::test]
    async fn payee_rules_match_nothing_when_payees_cannot_be_read() {
        let payees = Arc::new(MemoryPayees::default());
        payees.add_payee("Cafe");
        payees.set_link("row", Some("Cafe"), None, "manual");
        payees
            .fail_reads
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let rules = vec![
            payee_rule("cafe", "Cafe", "cat_cafe", 9),
            mk_rule("text", "COFFEE", "spending_categories", "cat_text", 1),
        ];
        let activities = vec![mk_activity("row", "acct1", "COFFEE")];
        let (service, assignments) = payee_service(rules, activities, &payees);
        let accounts = ["acct1".to_string()];
        let preview = service.preview_rerun(&accounts, true).await.unwrap();
        let summary = service.rerun_detailed(&accounts, true).await.unwrap();
        assert_eq!((preview.matched, summary.matched), (1, 1));
        assert_eq!(
            assignments.writes.lock().unwrap()[0].category_id,
            "cat_text"
        );
    }

    /// An imported name a rule used to override resolves again once a run
    /// finds no rule, such as after its text was edited, in either mode. A row
    /// with no imported name is left without a payee.
    #[tokio::test]
    async fn a_run_without_a_rule_uses_the_imported_name() {
        let payees = Arc::new(MemoryPayees::default());
        payees.add_payee("Cafe");
        payees.set_link("named", Some("Cafe"), Some("BAKERY"), "rule");
        payees.set_link("unnamed", Some("Cafe"), None, "rule");
        let mut sets_cafe = mk_rule("sets", "COFFEE", "spending_categories", "cat", 1);
        sets_cafe.taxonomy_id = None;
        sets_cafe.category_id = None;
        sets_cafe.payee_id = Some("Cafe".into());
        let edited = |id: &str| {
            let mut activity = mk_activity(id, "acct1", "");
            activity.description = Some("Edited text".to_string());
            activity
        };
        let activities = vec![edited("named"), edited("unnamed")];
        let (service, _) = payee_service(vec![sets_cafe], activities, &payees);
        let accounts = ["acct1".to_string()];
        service.rerun_all(&accounts, true).await.unwrap();
        assert_eq!(payees.link("named"), linked("BAKERY", "import"));
        assert_eq!(payees.link("unnamed"), None);
        service.rerun_all(&accounts, false).await.unwrap();
        assert_eq!(payees.link("named"), linked("BAKERY", "import"));
        assert_eq!(payees.link("unnamed"), None);
    }

    /// A rule names the payee it matches exactly when it matches one, and then
    /// it sets none. An add-on sets neither.
    #[tokio::test]
    async fn invalid_payee_rules_are_rejected() {
        let new_rule =
            |match_type, payee: Option<&str>, matched: Option<&str>| NewCategorizationRule {
                payee_id: payee.map(str::to_string),
                match_payee_id: matched.map(str::to_string),
                match_type,
                ..serde_json::from_value(serde_json::json!({
                    "id": "rule", "name": "Rule", "pattern": "CAFE"
                }))
                .unwrap()
            };
        let payees = Arc::new(MemoryPayees::default());
        let (service, _) = payee_service(vec![], vec![], &payees);
        use RuleMatchType::{Contains, Payee};
        for (match_type, payee, matched) in [
            (Payee, None, None),
            (Payee, Some("a"), Some("b")),
            (Payee, None, Some(" ")),
            (Contains, None, Some("a")),
            (Contains, Some(""), None),
        ] {
            let rule = new_rule(match_type, payee, matched);
            assert!(validate_rule_input(&rule).is_err(), "{rule:?}");
            assert!(service.create(rule.clone()).await.is_err(), "{rule:?}");
            assert!(service.upsert(rule).await.is_err());
        }
        // A rule sets a payee or a category, not both.
        let both = NewCategorizationRule {
            taxonomy_id: Some("spending_categories".into()),
            category_id: Some("cat".into()),
            ..new_rule(Contains, Some("a"), None)
        };
        assert!(validate_rule_input(&both).is_err());
        assert!(service.create(both).await.is_err());
        for (match_type, payee, matched) in [(Payee, None, Some("a")), (Contains, Some("a"), None)]
        {
            let rule = new_rule(match_type, payee, matched);
            assert!(service.upsert(rule.clone()).await.is_err(), "an add-on");
            assert!(service.create(rule).await.is_ok());
        }
        assert!(service.upsert(new_rule(Contains, None, None)).await.is_ok());
    }
}
