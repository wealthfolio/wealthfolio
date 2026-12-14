//! The goals the dashboard lists, and how long each has left. The web
//! dashboard's rules (`pages/dashboard/goals.tsx`).

use chrono::{DateTime, Datelike, NaiveDate};

use super::Goal;

/// Goals listed before pointing to the rest.
pub const MAX_DASHBOARD_GOALS: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoalTimeLeft {
    NoDeadline,
    /// The deadline is today or past.
    Due,
    /// Whole months left; never both zero.
    Left {
        years: u32,
        months: u32,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct DashboardGoals {
    /// Active goals in the order shown, at most [`MAX_DASHBOARD_GOALS`].
    pub shown: Vec<(Goal, GoalTimeLeft)>,
    /// Active goals beyond those.
    pub hidden_count: usize,
}

/// The active goals: retirement first, then the nearest deadline, the largest
/// target and the oldest.
pub fn dashboard_goals(goals: Vec<Goal>, today: NaiveDate) -> DashboardGoals {
    let mut active: Vec<Goal> = goals
        .into_iter()
        .filter(|goal| goal.status_lifecycle == "active")
        .collect();
    active.sort_by(|a, b| {
        let is_other = |goal: &Goal| goal.goal_type != "retirement";
        let time = |goal: &Goal| deadline(goal).unwrap_or(NaiveDate::MAX);
        is_other(a)
            .cmp(&is_other(b))
            .then_with(|| time(a).cmp(&time(b)))
            .then_with(|| target(b).total_cmp(&target(a)))
            .then_with(|| a.created_at.cmp(&b.created_at))
    });
    let hidden_count = active.len().saturating_sub(MAX_DASHBOARD_GOALS);
    active.truncate(MAX_DASHBOARD_GOALS);
    DashboardGoals {
        shown: active
            .into_iter()
            .map(|goal| {
                let left = time_left(deadline(&goal), today);
                (goal, left)
            })
            .collect(),
        hidden_count,
    }
}

/// The date set for the goal, or the one it is projected to be reached on.
fn deadline(goal: &Goal) -> Option<NaiveDate> {
    let text = goal
        .target_date
        .as_deref()
        .or(goal.projected_completion_date.as_deref())?;
    text.parse().ok().or_else(|| {
        DateTime::parse_from_rfc3339(text)
            .ok()
            .map(|at| at.date_naive())
    })
}

fn target(goal: &Goal) -> f64 {
    goal.summary_target_amount
        .or(goal.target_amount)
        .unwrap_or_default()
}

fn time_left(deadline: Option<NaiveDate>, today: NaiveDate) -> GoalTimeLeft {
    let Some(deadline) = deadline else {
        return GoalTimeLeft::NoDeadline;
    };
    if deadline <= today {
        return GoalTimeLeft::Due;
    }
    let month_index = |date: NaiveDate| date.year() * 12 + date.month0() as i32;
    let mut months = month_index(deadline) - month_index(today);
    if deadline.day() < today.day() {
        months -= 1;
    }
    // Under a month still reads as one.
    let months = months.max(1).unsigned_abs();
    GoalTimeLeft::Left {
        years: months / 12,
        months: months % 12,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn goal(id: &str, goal_type: &str, target_date: Option<&str>, target: f64) -> Goal {
        Goal {
            id: id.into(),
            goal_type: goal_type.into(),
            title: id.into(),
            description: None,
            target_amount: Some(target),
            status_lifecycle: "active".into(),
            status_health: "on_track".into(),
            priority: 0,
            cover_image_key: None,
            currency: None,
            start_date: None,
            target_date: target_date.map(Into::into),
            summary_current_value: None,
            summary_progress: None,
            projected_completion_date: None,
            projected_value_at_target_date: None,
            created_at: "2026-01-01T00:00:00Z".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
            summary_target_amount: None,
        }
    }

    fn day(text: &str) -> NaiveDate {
        text.parse().expect("test date")
    }

    #[test]
    fn retirement_leads_then_the_nearest_deadline_then_the_largest_target() {
        let mut older = goal("older", "home", None, 900.0);
        older.created_at = "2025-01-01T00:00:00Z".into();
        let mut done = goal("done", "home", Some("2026-01-01"), 1.0);
        done.status_lifecycle = "achieved".into();
        let shown = dashboard_goals(
            vec![
                goal("no date", "home", None, 900.0),
                goal("later", "car", Some("2028-01-01"), 10.0),
                goal("large", "home", None, 1000.0),
                older,
                done,
                goal("soon", "car", Some("2027-01-01"), 10.0),
                goal("retirement", "retirement", Some("2050-01-01"), 10.0),
                goal("small", "home", None, 5.0),
            ],
            day("2026-12-14"),
        );
        let order: Vec<_> = shown.shown.iter().map(|(goal, _)| &*goal.id).collect();
        assert_eq!(order, ["retirement", "soon", "later", "large", "older"]);
        assert_eq!(shown.hidden_count, 2);
    }

    #[test]
    fn time_left_counts_whole_months() {
        let left = |deadline: &str| time_left(Some(day(deadline)), day("2026-12-14"));
        assert_eq!(time_left(None, day("2026-12-14")), GoalTimeLeft::NoDeadline);
        assert_eq!(left("2026-12-14"), GoalTimeLeft::Due);
        let of = |years, months| GoalTimeLeft::Left { years, months };
        assert_eq!(left("2026-12-20"), of(0, 1));
        assert_eq!(left("2027-03-13"), of(0, 2));
        assert_eq!(left("2027-03-14"), of(0, 3));
        assert_eq!(left("2028-12-14"), of(2, 0));
        assert_eq!(left("2029-03-01"), of(2, 2));
    }

    #[test]
    fn a_projected_date_stands_in_for_a_missing_deadline() {
        let mut projected = goal("projected", "home", None, 1.0);
        projected.projected_completion_date = Some("2027-01-14T00:00:00Z".into());
        let shown = dashboard_goals(vec![projected], day("2026-12-14")).shown;
        assert_eq!(
            shown[0].1,
            GoalTimeLeft::Left {
                years: 0,
                months: 1
            }
        );
    }
}
