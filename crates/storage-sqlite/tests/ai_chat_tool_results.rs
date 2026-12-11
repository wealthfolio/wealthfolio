#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]
//! Patches to the tool results of one stored assistant message.

mod common;

use std::sync::Arc;

use serde_json::json;
use wealthfolio_ai::{ChatMessage, ChatMessagePart, ChatRepositoryTrait, ChatThread};
use wealthfolio_storage_sqlite::ai_chat::AiChatRepository;
use wealthfolio_storage_sqlite::db;

const CARDS: usize = 20;

fn tool_call_id(n: usize) -> String {
    format!("tc-{n}")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_patches_to_one_message_all_land() {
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
    let repo = Arc::new(AiChatRepository::new(pool, writer));

    let thread = repo.create_thread(ChatThread::new()).await.unwrap();
    let mut message = ChatMessage::assistant(&thread.id);
    message.content.parts = (0..CARDS)
        .map(|n| ChatMessagePart::ToolResult {
            tool_call_id: tool_call_id(n),
            success: true,
            data: json!({ "draftStatus": "draft" }),
            meta: Default::default(),
            error: None,
        })
        .collect();
    repo.create_message(message).await.unwrap();

    // Every card marks its own result at once.
    let mut marks = tokio::task::JoinSet::new();
    for n in 0..CARDS {
        let repo = repo.clone();
        let thread_id = thread.id.clone();
        marks.spawn(async move {
            repo.patch_tool_result(
                &thread_id,
                &tool_call_id(n),
                json!({ "draftStatus": "applied" }),
            )
            .await
            .unwrap()
            .expect("stored tool result")
        });
    }
    while let Some(mark) = marks.join_next().await {
        mark.unwrap();
    }

    let stored = repo.get_messages_by_thread(&thread.id).unwrap();
    assert_eq!(stored.len(), 1);

    // A patch returns the message as stored.
    let returned = repo
        .patch_tool_result(
            &thread.id,
            &tool_call_id(0),
            json!({ "draftStatus": "applied" }),
        )
        .await
        .unwrap()
        .expect("stored tool result");
    assert_eq!(
        serde_json::to_value(&returned).unwrap(),
        serde_json::to_value(&stored[0]).unwrap()
    );
    for part in &stored[0].content.parts {
        let ChatMessagePart::ToolResult {
            tool_call_id,
            data,
            meta,
            ..
        } = part
        else {
            panic!("only tool results were stored");
        };
        assert_eq!(
            data["draftStatus"], "applied",
            "{tool_call_id} lost its mark"
        );
        assert_eq!(
            meta["draftStatus"], "applied",
            "{tool_call_id} lost its mark"
        );
    }
}

#[tokio::test]
async fn patch_before_the_message_is_stored_finds_nothing() {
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
    let repo = AiChatRepository::new(pool, writer);
    let thread = repo.create_thread(ChatThread::new()).await.unwrap();

    let patched = repo
        .patch_tool_result(
            &thread.id,
            "tc-missing",
            json!({ "draftStatus": "applied" }),
        )
        .await
        .unwrap();
    assert!(patched.is_none());
}

#[tokio::test]
async fn patch_returns_the_message_as_stored_after_truncation() {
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
    let repo = AiChatRepository::new(pool, writer);
    let thread = repo.create_thread(ChatThread::new()).await.unwrap();

    let result = |id: &str, data| ChatMessagePart::ToolResult {
        tool_call_id: id.to_string(),
        success: true,
        data,
        meta: Default::default(),
        error: None,
    };
    let mut message = ChatMessage::assistant(&thread.id);
    message.content.parts = vec![
        result("tc-big", json!({ "blob": "x".repeat(200_000) })),
        result("tc-card", json!({ "draftStatus": "draft" })),
    ];
    repo.create_message(message).await.unwrap();

    // The patch takes the message past the size limit, so storing truncates it.
    let returned = repo
        .patch_tool_result(
            &thread.id,
            "tc-card",
            json!({ "draftStatus": "applied", "note": "y".repeat(80_000) }),
        )
        .await
        .unwrap()
        .expect("stored tool result");

    assert!(returned.content.truncated);
    let stored = repo.get_messages_by_thread(&thread.id).unwrap();
    assert_eq!(
        serde_json::to_value(&returned).unwrap(),
        serde_json::to_value(&stored[0]).unwrap()
    );
}
