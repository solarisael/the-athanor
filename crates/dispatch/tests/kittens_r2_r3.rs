//! End-to-end PostgreSQL acceptance proof for:
//! - #166 (Kitten Rung 2): Task-bounded ephemeral Orihon ((room, book_id) isolation,
//!   threshold-only folding, lossless search/unfold, TTL sweep, successor resume)
//! - #167 (Kitten Rung 3): Opt-in persistent familiar continuity, bounded kitten-to-GIGA
//!   proposals (hard cap 3/book), promotion -> Rung 1 prepare_context delivery, cross-room refusal
use anyhow::{Result, bail};
use dispatch::{HouseBackend, PgHouse, RoomIdentity};
use hearth_ids::{OperatorKey, RoomKey, Slug};
use protocol::{
    ClientEnvelope, Failure, FailureClass, ServerResponse as R,
    commands::{library::Reply as LibReply, research::Reply as ResReply},
};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

#[path = "kittens_r2_r3/familiar.rs"]
mod familiar;

async fn install(pool: &PgPool) -> Result<()> {
    sqlx::raw_sql(include_str!("../../../substrate/schema_v1.sql"))
        .execute(pool)
        .await?;
    akasha::install(pool).await?;
    insula::install(pool).await?;
    lessons::install(pool).await?;
    orihon::install(pool).await?;
    giga::Store::new(pool.clone()).install().await?;
    worker_store::install(pool).await?;
    familiar_continuity::install(pool).await?;
    sqlx::raw_sql(
        "INSERT INTO operators(operator_key,display_name) VALUES ('op_a','Op A'), ('op_b','Op B');
         INSERT INTO spirits(room,operator_key,spirit_name) VALUES
           ('alpha','op_a','Alpha'),
           ('beta','op_b','Beta')",
    )
    .execute(pool)
    .await?;
    Ok(())
}

fn backend(pool: &PgPool, room: &str, op: &str) -> Result<HouseBackend> {
    let identity = RoomIdentity {
        room: RoomKey::parse(room)?,
        operator: Some(OperatorKey::parse(op)?),
    };
    Ok(HouseBackend::Postgres(PgHouse::new(
        pool.clone(),
        identity,
        Slug::parse("orchard")?,
        [3; 32],
    )))
}

async fn ask(house: &HouseBackend, room: &str, command: Value) -> Result<R> {
    let frame: ClientEnvelope = serde_json::from_value(json!({
        "meta": {"room": room, "request_id": Uuid::new_v4()}, "command": command
    }))?;
    Ok(house.execute(&frame).await?)
}

async fn ask_err(house: &HouseBackend, room: &str, command: Value) -> Failure {
    let frame: ClientEnvelope = serde_json::from_value(json!({
        "meta": {"room": room, "request_id": Uuid::new_v4()}, "command": command
    }))
    .unwrap();
    house.execute(&frame).await.unwrap_err()
}

#[sqlx::test(migrations = false)]
async fn rung2_task_orihon_isolation_threshold_unfold_sweep_and_resume(pool: PgPool) -> Result<()> {
    install(&pool).await?;
    let alpha = backend(&pool, "alpha", "op_a")?;
    let beta = backend(&pool, "beta", "op_b")?;

    // 1. Short 10-turn kitten: 0 fold nodes created (prompt prefix stays untouched!).
    for i in 0..10 {
        let R::Research(ResReply::OrihonRecord { seq, folded_nodes, .. }) = ask(
            &alpha,
            "alpha",
            json!({
                "type": "research",
                "action": "orihon_record",
                "book_id": "task-short",
                "text": format!("short turn {i}: routine check"),
            }),
        )
        .await?
        else {
            bail!("expected OrihonRecord");
        };
        assert_eq!(seq, i);
        assert_eq!(folded_nodes, 0, "short run must create 0 fold nodes");
    }

    // 2. Long 24-turn kitten: turns 0..19 log only, turn 20 crosses threshold and folds!
    let mut folded_seen = 0u32;
    for i in 0..24 {
        let needle = if i == 3 {
            "xylophone42f9b1"
        } else {
            "routine step"
        };
        let R::Research(ResReply::OrihonRecord { folded_nodes, .. }) = ask(
            &alpha,
            "alpha",
            json!({
                "type": "research",
                "action": "orihon_record",
                "book_id": "task-long",
                "text": format!("long turn {i}: {needle} — {}", "detail ".repeat(40)),
            }),
        )
        .await?
        else {
            bail!("expected OrihonRecord");
        };
        if i < 20 {
            assert_eq!(folded_nodes, 0);
        } else {
            folded_seen += folded_nodes;
        }
    }
    assert!(folded_seen > 0, "expected deterministic ExtractiveCondenser folds past threshold");

    // 3. Parent room Orihon receives 0 rows from any subagent run.
    let parent_units: i64 =
        sqlx::query_scalar("SELECT count(*) FROM orihon_units WHERE room='alpha'")
            .fetch_one(&pool)
            .await?;
    assert_eq!(parent_units, 0);

    // 4. Lossless search + unfold on book_id recovers exact string from turn 3.
    let R::Research(ResReply::OrihonRead { entries, .. }) = ask(
        &alpha,
        "alpha",
        json!({
            "type": "research",
            "action": "orihon_read",
            "mode": "search",
            "query": "xylophone42f9b1",
            "book_id": "task-long",
        }),
    )
    .await?
    else {
        bail!("expected OrihonRead search");
    };
    assert_eq!(entries.len(), 1);
    assert!(serde_json::to_string(&entries[0])?.contains("xylophone42f9b1"));

    // Cross-room isolation: beta cannot read alpha's task book.
    let R::Research(ResReply::OrihonRead { entries: beta_entries, end: beta_end, .. }) = ask(
        &beta,
        "beta",
        json!({
            "type": "research",
            "action": "orihon_read",
            "mode": "search",
            "query": "xylophone42f9b1",
            "book_id": "task-long",
        }),
    )
    .await?
    else {
        bail!("expected OrihonRead");
    };
    assert_eq!(beta_end, 0);
    assert!(beta_entries.is_empty());

    // 5. Successor resume: folded view + worker_notebook entries both readable for task-long.
    ask(
        &alpha,
        "alpha",
        json!({
            "type": "library",
            "action": "worker_notebook_append",
            "book_id": "task-long",
            "familiar": "cisma-kitten",
            "body": "checkpoint: found xylophone42f9b1",
        }),
    )
    .await?;
    let R::Research(ResReply::OrihonFoldView { end, cut, prefix, tail, .. }) = ask(
        &alpha,
        "alpha",
        json!({
            "type": "research",
            "action": "orihon_fold_view",
            "budget_bytes": 4096,
            "target_bytes": 2048,
            "tail_units": 4,
            "book_id": "task-long",
        }),
    )
    .await?
    else {
        bail!("expected OrihonFoldView");
    };
    assert_eq!(end, 24);
    assert!(cut > 0, "expected folded prefix cut > 0");
    assert!(!prefix.is_empty());
    assert_eq!(tail.len(), 4);

    // 6. TTL sweep cleans expired non-retained books without touching retained ones.
    ask(
        &alpha,
        "alpha",
        json!({
            "type": "research",
            "action": "orihon_record",
            "book_id": "task-retained",
            "retain": true,
            "text": "retained long-running project book",
        }),
    )
    .await?;
    sqlx::query(
        "UPDATE worker_orihon_books SET expires_at = NOW() - INTERVAL '1 hour'
         WHERE room='alpha' AND book_id IN ('task-short', 'task-retained')",
    )
    .execute(&pool)
    .await?;
    let R::Research(ResReply::TaskOrihonSweep { swept }) = ask(
        &alpha,
        "alpha",
        json!({ "type": "research", "action": "task_orihon_sweep" }),
    )
    .await?
    else {
        bail!("expected TaskOrihonSweep");
    };
    assert_eq!(swept, 1, "only expired non-retained task-short should sweep");
    let remaining: Vec<String> = sqlx::query_scalar(
        "SELECT book_id FROM worker_orihon_books WHERE room='alpha' ORDER BY book_id",
    )
    .fetch_all(&pool)
    .await?;
    assert_eq!(remaining, vec!["task-long", "task-retained"]);
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn rung3_persistent_familiar_continuity_giga_cap_and_promotion_loop(pool: PgPool) -> Result<()> {
    install(&pool).await?;
    let alpha = backend(&pool, "alpha", "op_a")?;
    let beta = backend(&pool, "beta", "op_b")?;

    // 1. Non-opted-in familiar is refused persistent continuity writes.
    let err = ask_err(
        &alpha,
        "alpha",
        json!({
            "type": "library",
            "action": "familiar_continuity_write",
            "familiar_id": "forja-kitten",
            "kind": "craft",
            "body": "should be refused before opt-in",
        }),
    )
    .await;
    assert_eq!(err.class(), FailureClass::Forbidden);

    // 2. Opt in `forja-kitten` via room spellbook_pages (`persistent: true`).
    ask(
        &alpha,
        "alpha",
        json!({
            "type": "library",
            "action": "spellbook_write",
            "scope": "alpha",
            "page": {
                "version": 1,
                "collective": "kittens",
                "familiars": [{
                    "id": "forja",
                    "name": "Forja",
                    "lane": "smol-executor",
                    "ompAgent": "forja-kitten",
                    "modelRole": "@builder",
                    "description": "Builder kitten",
                    "persistent": true,
                    "pinnedBook": "forja-craft"
                }]
            }
        }),
    )
    .await?;

    // Now Forja can store craft + anamnesis notes across tasks.
    ask(
        &alpha,
        "alpha",
        json!({
            "type": "library",
            "action": "familiar_continuity_write",
            "familiar_id": "forja-kitten",
            "kind": "craft",
            "project": "the-athanor",
            "body": "Always run guardrails.mjs before editing crates/protocol.",
        }),
    )
    .await?;
    ask(
        &alpha,
        "alpha",
        json!({
            "type": "library",
            "action": "familiar_continuity_write",
            "familiar_id": "forja-kitten",
            "kind": "anamnesis",
            "body": "Notice when a refactor drifts into duplicated tables.",
        }),
    )
    .await?;

    // Parent personal memories and orihon_units stay completely untouched!
    let mem_count: i64 = sqlx::query_scalar("SELECT count(*) FROM memories WHERE room='alpha'")
        .fetch_one(&pool)
        .await?;
    assert_eq!(mem_count, 0);

    // Waking Forja receives its persistent continuity automatically!
    let R::ContextPrepared { text: wake_before } = ask(
        &alpha,
        "alpha",
        json!({
            "type": "prepare_context",
            "query": "build a slice",
            "familiar": "forja-kitten",
            "project": "the-athanor",
            "max_bytes": 4096,
        }),
    )
    .await?
    else {
        bail!("expected ContextPrepared");
    };
    assert!(wake_before.contains("## Familiar continuity (forja-kitten)"));
    assert!(wake_before.contains("Always run guardrails.mjs"));

    // Cross-room check: beta cannot see alpha's Forja continuity.
    let R::Library(LibReply::FamiliarContinuityRead { persistent, notes, .. }) = ask(
        &beta,
        "beta",
        json!({
            "type": "library",
            "action": "familiar_continuity_read",
            "familiar_id": "forja-kitten",
        }),
    )
    .await?
    else {
        bail!("expected FamiliarContinuityRead");
    };
    assert!(!persistent);
    assert!(notes.is_empty());

    // 3. Kitten submits 3 GIGA proposals (per-book cap = 3); 4th is refused!
    let mut first_candidate = None;
    for i in 1..=3 {
        let R::Research(ResReply::FamiliarPropose {
            candidate_id,
            remaining_for_book,
        }) = ask(
            &alpha,
            "alpha",
            json!({
                "type": "research",
                "action": "familiar_propose",
                "familiar_id": "forja-kitten",
                "book_id": "book-42",
                "project": "the-athanor",
                "summary": format!("Craft discovery #{i}: check crate DP budget first"),
                "evidence": format!("observed in book-42 turn {i}"),
            }),
        )
        .await?
        else {
            bail!("expected FamiliarPropose");
        };
        if i == 1 {
            first_candidate = Some(candidate_id);
        }
        assert_eq!(remaining_for_book, (3 - i) as u8);
    }

    let cap_err = ask_err(
        &alpha,
        "alpha",
        json!({
            "type": "research",
            "action": "familiar_propose",
            "familiar_id": "forja-kitten",
            "book_id": "book-42",
            "summary": "4th proposal must be refused",
        }),
    )
    .await;
    assert_eq!(cap_err.class(), FailureClass::PreconditionFailed);

    // Unpromoted candidate is in alpha's giga_candidate_list, NOT in lessons yet, and invisible to beta.
    let R::Research(ResReply::GigaCandidateList { candidates }) = ask(
        &alpha,
        "alpha",
        json!({ "type": "research", "action": "giga_candidate_list" }),
    )
    .await?
    else {
        bail!("expected GigaCandidateList");
    };
    assert_eq!(candidates.len(), 3);
    assert!(candidates[0].summary.contains("[familiar:forja book:book-42 project:the-athanor]"));
    let lessons_before: i64 = sqlx::query_scalar("SELECT count(*) FROM lessons")
        .fetch_one(&pool)
        .await?;
    assert_eq!(lessons_before, 0);

    // Cross-room refusal: beta cannot promote alpha's kitten candidate!
    let candidate_id = first_candidate.unwrap();
    let cross_err = ask_err(
        &beta,
        "beta",
        json!({
            "type": "research",
            "action": "giga_promote",
            "candidate_id": candidate_id,
            "target": {
                "kind": "project_lesson",
                "project": "the-athanor",
                "slug": "forja-dp-check",
                "title": "Check crate DP budget before editing",
                "body": "Always run guardrails.mjs first."
            }
        }),
    )
    .await;
    assert_eq!(cross_err.class(), FailureClass::NotFound);

    // 4. Alpha promotes candidate -> subsequent Forja wake automatically receives the promoted lesson!
    ask(
        &alpha,
        "alpha",
        json!({
            "type": "research",
            "action": "giga_promote",
            "candidate_id": candidate_id,
            "target": {
                "kind": "project_lesson",
                "project": "the-athanor",
                "slug": "forja-dp-check",
                "title": "Check crate DP budget before editing",
                "body": "Always run guardrails.mjs before editing protocol."
            }
        }),
    )
    .await?;

    let R::ContextPrepared { text: wake_after } = ask(
        &alpha,
        "alpha",
        json!({
            "type": "prepare_context",
            "query": "build next slice",
            "familiar": "forja-kitten",
            "project": "the-athanor",
            "max_bytes": 4096,
        }),
    )
    .await?
    else {
        bail!("expected ContextPrepared");
    };
    assert!(wake_after.contains("Check crate DP budget before editing"));

    // 5. Parent stewardship: prune familiar notes down to latest 1, then 0.
    let R::Library(LibReply::FamiliarContinuityPrune { deleted }) = ask(
        &alpha,
        "alpha",
        json!({
            "type": "library",
            "action": "familiar_continuity_prune",
            "familiar_id": "forja-kitten",
            "keep_latest": 1,
        }),
    )
    .await?
    else {
        bail!("expected FamiliarContinuityPrune");
    };
    assert_eq!(deleted, 1);
    Ok(())
}
