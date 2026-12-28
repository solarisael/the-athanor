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
    commands::{
        library::{FamiliarNote, FamiliarNoteKind, Reply as LibReply},
        research::{OrihonEntry, Reply as ResReply},
    },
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
        let R::Research(ResReply::OrihonRecord {
            seq, folded_nodes, ..
        }) = ask(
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
    let original = format!(
        "long turn 3: xylophone42f9b1 — {}end of proof",
        "detail ".repeat(160)
    );
    for i in 0..24 {
        let text = if i == 3 {
            original.clone()
        } else {
            format!("long turn {i}: routine step — {}done", "detail ".repeat(40))
        };
        let R::Research(ResReply::OrihonRecord {
            seq, folded_nodes, ..
        }) = ask(
            &alpha,
            "alpha",
            json!({
                "type": "research",
                "action": "orihon_record",
                "book_id": "task-long",
                "text": text,
            }),
        )
        .await?
        else {
            bail!("expected OrihonRecord");
        };
        assert_eq!(seq, i);
        if i < 20 {
            assert_eq!(folded_nodes, 0);
        } else if i == 20 {
            assert!(folded_nodes > 0, "first fold at the threshold");
        }
    }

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
    let [OrihonEntry::Unit { seq: 3, text, .. }] = entries.as_slice() else {
        bail!("expected only turn 3, got {entries:?}");
    };
    assert!(text.contains("xylophone42f9b1"));
    let R::Research(ResReply::OrihonRead { entries, .. }) = ask(
        &alpha,
        "alpha",
        json!({"type":"research","action":"orihon_read","mode":"unfold",
               "level":0,"first":3,"book_id":"task-long"}),
    )
    .await?
    else {
        bail!("expected OrihonRead unfold");
    };
    let [OrihonEntry::Unit { seq: 3, text, .. }] = entries.as_slice() else {
        bail!("expected unfolded turn 3, got {entries:?}");
    };
    assert_eq!(text, &original);

    // Cross-room isolation: beta cannot read alpha's task book.
    let R::Research(ResReply::OrihonRead {
        entries: beta_entries,
        end: beta_end,
        ..
    }) = ask(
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
    let checkpoint = "checkpoint: found xylophone42f9b1";
    let R::Library(LibReply::WorkerNotebookAppend { entry_id }) = ask(
        &alpha,
        "alpha",
        json!({
            "type": "library",
            "action": "worker_notebook_append",
            "book_id": "task-long",
            "familiar": "cisma-kitten",
            "body": checkpoint,
        }),
    )
    .await?
    else {
        bail!("expected notebook receipt");
    };
    let alpha = backend(&pool, "alpha", "op_a")?;
    let R::Library(LibReply::WorkerNotebookRead { entries, more }) = ask(
        &alpha,
        "alpha",
        json!({"type":"library","action":"worker_notebook_read","book_id":"task-long"}),
    )
    .await?
    else {
        bail!("expected notebook page");
    };
    assert!(!more);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].entry_id, entry_id);
    assert_eq!(entries[0].body, checkpoint);
    assert_eq!(entries[0].familiar.as_deref(), Some("cisma-kitten"));
    let R::Research(ResReply::OrihonFoldView {
        end,
        cut,
        prefix,
        tail,
        ..
    }) = ask(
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
    for (seq, entry) in (20..24).zip(&tail) {
        assert!(matches!(entry, OrihonEntry::Unit { seq: n, text, .. }
            if *n == seq && text.starts_with(&format!("long turn {seq}:"))));
    }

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
    assert_eq!(
        swept, 1,
        "only expired non-retained task-short should sweep"
    );
    let remaining: Vec<String> = sqlx::query_scalar(
        "SELECT book_id FROM worker_orihon_books WHERE room='alpha' ORDER BY book_id",
    )
    .fetch_all(&pool)
    .await?;
    assert_eq!(remaining, vec!["task-long", "task-retained"]);
    Ok(())
}

async fn forja_notes(
    house: &HouseBackend,
    room: &str,
    persistent: bool,
) -> Result<Vec<FamiliarNote>> {
    let R::Library(LibReply::FamiliarContinuityRead {
        persistent: opted_in,
        notes,
        more,
    }) = ask(
        house,
        room,
        json!({"type":"library","action":"familiar_continuity_read","familiar_id":"forja"}),
    )
    .await?
    else {
        bail!("expected FamiliarContinuityRead");
    };
    assert_eq!(opted_in, persistent);
    assert!(!more);
    Ok(notes)
}

#[sqlx::test(migrations = false)]
async fn rung3_persistent_familiar_continuity_giga_cap_and_promotion_loop(
    pool: PgPool,
) -> Result<()> {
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

    // 2. Register the same canonical familiar in two independent rooms.
    let opt_in = |room: &str| {
        json!({
            "type":"library","action":"spellbook_write","scope":room,
            "page":{"version":1,"collective":"kittens","familiars":[{
                "id":"forja","name":"Forja","lane":"smol-executor","ompAgent":"forja-kitten",
                "modelRole":"@builder","description":"Builder kitten","persistent":true,
                "pinnedBook":"forja-craft"
            }]}
        })
    };
    ask(&alpha, "alpha", opt_in("alpha")).await?;

    let craft = "Always run guardrails.mjs before editing crates/protocol.";
    let reflection = "Notice when a refactor drifts into duplicated tables.";
    let beta_only = "Check the brass hinges before assembly.";
    let R::Library(LibReply::FamiliarContinuityWrite { id: craft_id }) = ask(
        &alpha,
        "alpha",
        json!({
            "type": "library",
            "action": "familiar_continuity_write",
            "familiar_id": "forja-kitten",
            "kind": "craft",
            "project": "the-athanor",
            "body": craft,
        }),
    )
    .await?
    else {
        bail!("missing craft receipt");
    };
    let R::Library(LibReply::FamiliarContinuityWrite { id: reflection_id }) = ask(
        &alpha,
        "alpha",
        json!({
            "type": "library",
            "action": "familiar_continuity_write",
            "familiar_id": "forja-kitten",
            "kind": "anamnesis",
            "body": reflection,
        }),
    )
    .await?
    else {
        bail!("missing anamnesis receipt");
    };
    assert!(forja_notes(&beta, "beta", false).await?.is_empty());
    ask(&beta, "beta", opt_in("beta")).await?;
    let R::Library(LibReply::FamiliarContinuityWrite { id: beta_id }) = ask(
        &beta,
        "beta",
        json!({"type":"library","action":"familiar_continuity_write",
               "familiar_id":"forja","kind":"craft","body":beta_only}),
    )
    .await?
    else {
        bail!("missing beta receipt");
    };
    let notes = forja_notes(&alpha, "alpha", true).await?;
    assert_eq!(notes.len(), 2);
    assert_eq!(
        (notes[0].id, notes[0].body.as_str()),
        (reflection_id, reflection)
    );
    assert_eq!((notes[1].id, notes[1].body.as_str()), (craft_id, craft));
    let beta_notes = forja_notes(&beta, "beta", true).await?;
    assert_eq!(beta_notes.len(), 1);
    assert_eq!(
        (beta_notes[0].id, beta_notes[0].body.as_str()),
        (beta_id, beta_only)
    );

    let parent_rows: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM memories WHERE room='alpha'),
                (SELECT count(*) FROM orihon_units WHERE room='alpha')",
    )
    .fetch_one(&pool)
    .await?;
    assert_eq!(parent_rows, (0, 0));

    let wake = json!({"type":"prepare_context","query":"build a slice",
        "familiar":"forja-kitten","project":"the-athanor","max_bytes":4096});
    for (house, room) in [(&alpha, "alpha"), (&beta, "beta")] {
        let R::ContextPrepared { text } = ask(house, room, wake.clone()).await? else {
            bail!("expected ContextPrepared");
        };
        assert_eq!(text.contains(craft), room == "alpha");
        assert_eq!(text.contains(reflection), room == "alpha");
        assert_eq!(text.contains(beta_only), room == "beta");
    }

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
    let R::Research(ResReply::FamiliarPropose {
        candidate_id: beta_candidate,
        remaining_for_book: 2,
    }) = ask(
        &beta,
        "beta",
        json!({"type":"research","action":"familiar_propose",
            "familiar_id":"forja","book_id":"book-42","summary":"A separate discovery"}),
    )
    .await?
    else {
        bail!("beta should have an independent proposal budget");
    };
    let R::Research(ResReply::GigaCandidateList { candidates }) = ask(
        &beta,
        "beta",
        json!({"type":"research","action":"giga_candidate_list"}),
    )
    .await?
    else {
        bail!("expected beta candidate list");
    };
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].candidate_id, beta_candidate.get());
    let R::Research(ResReply::GigaCandidateList { candidates }) = ask(
        &alpha,
        "alpha",
        json!({ "type": "research", "action": "giga_candidate_list" }),
    )
    .await?
    else {
        bail!("expected GigaCandidateList");
    };
    let candidate_id = first_candidate.unwrap();
    assert_eq!(candidates.len(), 3);
    let first = candidates
        .iter()
        .find(|c| c.candidate_id == candidate_id.get())
        .unwrap();
    assert!(
        first
            .summary
            .contains("[familiar:forja book:book-42 project:the-athanor]")
    );
    let lessons_before: i64 = sqlx::query_scalar("SELECT count(*) FROM lessons")
        .fetch_one(&pool)
        .await?;
    assert_eq!(lessons_before, 0);

    // Cross-room refusal: beta cannot promote alpha's kitten candidate!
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

    let R::ContextPrepared { text: wake_after } = ask(&alpha, "alpha", wake).await? else {
        bail!("expected ContextPrepared");
    };
    assert!(wake_after.contains("Check crate DP budget before editing"));

    // 5. Parent stewardship: prune familiar notes down to latest 1, then 0.
    assert_eq!(notes[0].kind, FamiliarNoteKind::Anamnesis);
    for keep in [1, 0] {
        let R::Library(LibReply::FamiliarContinuityPrune { deleted }) = ask(
            &alpha,
            "alpha",
            json!({"type":"library","action":"familiar_continuity_prune",
                "familiar_id":"forja-kitten","keep_latest":keep}),
        )
        .await?
        else {
            bail!("expected FamiliarContinuityPrune");
        };
        assert_eq!(deleted, 1);
        assert_eq!(forja_notes(&alpha, "alpha", true).await?, &notes[..keep]);
        assert_eq!(forja_notes(&beta, "beta", true).await?, beta_notes);
    }
    Ok(())
}
