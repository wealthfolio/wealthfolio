#![allow(clippy::unwrap_used, reason = "test code")]
mod common;

use diesel::prelude::*;
use std::sync::Arc;
use wealthfolio_core::goals::{GoalRepositoryTrait, NewGoal, SaveGoalPlan};
use wealthfolio_storage_sqlite::{db, goals::GoalRepository};

#[derive(QueryableByName)]
struct Count {
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    n: i64,
}

/// A save made from a revision is written once, bumps the revision and queues one
/// sync entry. The same save again, now made from an older revision, is refused
/// inside the write: the row and the outbox stay as they were.
#[tokio::test]
async fn a_save_from_an_older_revision_writes_nothing() {
    let dir = common::TestDir::new();
    let access = db::DbAccess::plaintext(dir.path().join("app.db").to_str().unwrap());
    access.prepare().unwrap();
    access.run_migrations().unwrap();
    let pool = access.create_pool().unwrap();
    let (writer, _task) = db::write_actor::spawn_writer_with_sync_state(
        (*pool).clone(),
        Arc::new(|| {}),
        Arc::default(),
    )
    .unwrap();
    let repo = GoalRepository::new(pool.clone(), writer);
    let goal = repo
        .insert_new_goal(
            serde_json::from_value::<NewGoal>(serde_json::json!({
                "goalType": "retirement", "title": "Retire"
            }))
            .unwrap(),
        )
        .await
        .unwrap();
    let save = |monthly: u32, expected_version: Option<i32>| SaveGoalPlan {
        goal_id: goal.id.clone(),
        plan_kind: "retirement".into(),
        planner_mode: Some("traditional".into()),
        settings_json: format!(r#"{{"monthlyContribution":{monthly}}}"#),
        summary_json: None,
        expected_version,
    };
    let outbox_rows = || {
        diesel::sql_query("SELECT COUNT(*) n FROM sync_outbox WHERE entity = 'goal_plan'")
            .get_result::<Count>(&mut pool.get().unwrap())
            .unwrap()
            .n
    };

    // A first save has no revision to be made from; one made from "revision 1" has
    // nothing to match.
    let refused = repo.save_goal_plan(save(100, Some(1))).await.unwrap_err();
    assert_eq!(refused.public_error().error_code, "GOAL_PLAN_CHANGED");
    assert!(repo.load_goal_plan(&goal.id).unwrap().is_none());
    assert_eq!(
        repo.save_goal_plan(save(100, None)).await.unwrap().version,
        1
    );

    let queued = outbox_rows();
    let saved = repo.save_goal_plan(save(200, Some(1))).await.unwrap();
    assert_eq!(saved.version, 2);
    assert_eq!(outbox_rows(), queued + 1);

    let refused = repo.save_goal_plan(save(300, Some(1))).await.unwrap_err();
    assert_eq!(refused.public_error().error_code, "GOAL_PLAN_CHANGED");
    let stored = repo.load_goal_plan(&goal.id).unwrap().unwrap();
    assert_eq!(stored.version, 2);
    assert_eq!(stored.settings_json, r#"{"monthlyContribution":200}"#);
    assert_eq!(stored.updated_at, saved.updated_at);
    assert_eq!(outbox_rows(), queued + 1);
}
