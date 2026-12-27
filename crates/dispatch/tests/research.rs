mod embedding;

use anyhow::{Context, Result, bail};
use chrono::Utc;
use dispatch::{Embeddings, HouseBackend, PgHouse, RoomIdentity};
use embedding::{MODEL, PendingEmbedding, client};
use giga::{CandidateDraft, Capture, Settlement, Source, SourceRole, Store};
use hearth::machines::giga::GigaReviewState;
use hearth_ids::{NonEmptyText, OperatorKey, Rfc3339Timestamp, RoomKey, Sha256Hex, Slug};
use orihon::{Archive, Entry, Key, PgArchive};
use protocol::{
    ClientEnvelope, FailureClass, ServerResponse,
    commands::research::{OrihonEntry, PromotedRecord, Reply},
};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::time::Duration;
use tokio::{net::TcpListener, time::timeout};
use tokio_util::task::TaskTracker;
use uuid::Uuid;

fn open(pool: &PgPool, room: &str, operator: &str) -> Result<HouseBackend> {
    let identity = RoomIdentity {
        room: RoomKey::parse(room)?,
        operator: Some(OperatorKey::parse(operator)?),
    };
    Ok(HouseBackend::Postgres(PgHouse::new(
        pool.clone(),
        identity,
        Slug::parse("library")?,
        [5; 32],
    )))
}

async fn setup(pool: &PgPool) -> Result<HouseBackend> {
    sqlx::raw_sql(include_str!("../../../substrate/schema_v1.sql"))
        .execute(pool)
        .await?;
    akasha::install(pool).await?;
    insula::install(pool).await?;
    lessons::install(pool).await?;
    orihon::install(pool).await?;
    Store::new(pool.clone()).install().await?;
    sqlx::raw_sql(
        "INSERT INTO operators(operator_key,display_name) VALUES ('reader','Reader'),('other','Other');
         INSERT INTO spirits(room,operator_key,spirit_name)
         VALUES ('east','reader','East'),('west','reader','West')",
    )
    .execute(pool)
    .await?;
    open(pool, "east", "reader")
}

fn frame(room: &str, mut command: Value) -> Result<ClientEnvelope> {
    command["type"] = json!("research");
    Ok(serde_json::from_value(
        json!({"meta":{"room":room,"request_id":Uuid::new_v4()},"command":command}),
    )?)
}

async fn run(house: &HouseBackend, room: &str, command: Value) -> Result<Reply> {
    match house.execute(&frame(room, command)?).await? {
        ServerResponse::Research(mut reply) => {
            if let Reply::OrihonRead { entries, .. } = &mut reply {
                for entry in entries {
                    if let OrihonEntry::Unit { recorded_at, .. } = entry {
                        recorded_at.take().context("undated original")?;
                    }
                }
            }
            Ok(reply)
        }
        other => bail!("unexpected response {other:?}"),
    }
}

async fn refusal(house: &HouseBackend, room: &str, command: Value) -> Result<FailureClass> {
    match house.execute(&frame(room, command)?).await {
        Err(failure) => Ok(failure.class()),
        Ok(reply) => bail!("expected a refusal, got {reply:?}"),
    }
}

async fn capture(pool: &PgPool, session: &str, summaries: &[&str]) -> Result<i64> {
    let store = Store::new(pool.clone());
    let room = RoomKey::parse("east")?;
    let source = Source {
        id: NonEmptyText::parse("turn-1")?,
        role: SourceRole::User,
        text: "abc".into(),
        sha256: Sha256Hex::parse(
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        )?,
    };
    let event = store
        .capture(
            &room,
            &Capture {
                session: NonEmptyText::parse(session)?,
                key: NonEmptyText::parse("window")?,
                sources: vec![source],
            },
        )
        .await?;

    let lease = store.claim(&room).await?.lease.context("missing lease")?;
    let drafts = summaries
        .iter()
        .map(|summary| {
            Ok(CandidateDraft {
                summary: NonEmptyText::parse(*summary)?,
                proof_ids: vec![NonEmptyText::parse("turn-1")?],
            })
        })
        .collect::<Result<Vec<_>>>()?;
    store
        .settle(&room, lease, Settlement::Complete(drafts))
        .await?;
    Ok(event)
}

/// Units 0..5, with a complete fold over 0..2 and a leaf over 2.
async fn archive(pool: &PgPool) -> Result<()> {
    let room = RoomKey::parse("east")?;
    let book = PgArchive::new(pool, &room);
    let mut units = Vec::new();
    for (seq, text) in ["zero", "one", "two", "three", "four"].iter().enumerate() {
        let unit = Entry::new(Key::Unit(seq as u64), text)?;
        book.save(&unit).await?;
        units.push(unit);
    }

    let left = Entry::leaf(&units[0], "leaf zero")?;
    let right = Entry::leaf(&units[1], "leaf one")?;
    let parent = Entry::branch(&left, &right, "both")?;
    let lone = Entry::leaf(&units[2], "leaf two")?;
    for node in [&left, &right, &parent, &lone] {
        book.save(node).await?;
    }
    Ok(())
}

fn unit(seq: u64, text: &str) -> OrihonEntry {
    OrihonEntry::Unit {
        seq,
        text: text.into(),
        origin: None,
        recorded_at: None,
    }
}

fn fold(level: u8, first: u64, last: u64, text: &str) -> OrihonEntry {
    OrihonEntry::Fold {
        level,
        first,
        last,
        text: text.into(),
    }
}

#[sqlx::test(migrations = false)]
async fn each_promotion_target_is_written_once_for_its_room_and_operator(
    pool: PgPool,
) -> Result<()> {
    let east = setup(&pool).await?;
    let west = open(&pool, "west", "reader")?;
    capture(&pool, "one", &["first", "second", "third"]).await?;

    let list = json!({"action":"giga_candidate_list","state":"pending"});
    let Reply::GigaCandidateList { candidates } = run(&east, "east", list.clone()).await? else {
        bail!("missing candidates")
    };
    assert_eq!(candidates.len(), 3);
    assert_eq!(candidates[0].proof_ids, ["turn-1"]);
    assert_eq!(
        run(&west, "west", list).await?,
        Reply::GigaCandidateList { candidates: vec![] }
    );
    let older =
        json!({"action":"giga_candidate_list","before":candidates[0].candidate_id,"limit":1});
    assert_eq!(
        run(&east, "east", older).await?,
        Reply::GigaCandidateList {
            candidates: vec![candidates[1].clone()]
        }
    );

    let promote = |index: usize, target: Value| {
        json!({"action":"giga_promote","candidate_id":candidates[index].candidate_id,
               "note":"kept","target":target})
    };
    let memory = promote(
        0,
        json!({"kind":"memory","title":"Tide","body":"The tide turned"}),
    );
    assert_eq!(
        refusal(&west, "west", memory.clone()).await?,
        FailureClass::NotFound
    );
    let Reply::GigaPromote {
        record: PromotedRecord::Memory { id },
        ..
    } = run(&east, "east", memory.clone()).await?
    else {
        bail!("missing memory receipt")
    };
    let owner: (String, String, String) =
        sqlx::query_as("SELECT room, operator_key, scope FROM memories WHERE id=$1")
            .bind(id.get())
            .fetch_one(&pool)
            .await?;
    assert_eq!(owner, ("east".into(), "reader".into(), "private".into()));
    assert_eq!(
        refusal(&east, "east", memory).await?,
        FailureClass::IllegalTransition
    );
    let memories: i64 = sqlx::query_scalar("SELECT count(*) FROM memories")
        .fetch_one(&pool)
        .await?;
    assert_eq!(memories, 1);

    let coding = promote(
        1,
        json!({"kind":"coding_lesson","slug":"bounds","title":"Bounds","body":"Check them","tags":["loops"]}),
    );
    let project = |name: &str| {
        promote(
            2,
            json!({"kind":"project_lesson","project":name,"slug":"berth","title":"Berth","body":"Moor first"}),
        )
    };
    sqlx::query(
        "INSERT INTO lessons(family,scope,project,slug,title,body)
         VALUES ('project','east','harbor','berth','Old','Old')",
    )
    .execute(&pool)
    .await?;
    assert_eq!(
        refusal(&east, "east", project("shipyard")).await?,
        FailureClass::Conflict
    );
    for command in [coding, project("harbor")] {
        assert!(matches!(
            run(&east, "east", command).await?,
            Reply::GigaPromote {
                record: PromotedRecord::Lesson { .. },
                ..
            }
        ));
    }
    let written: Vec<(String, String, Option<String>, String)> =
        sqlx::query_as("SELECT family, scope, project, body FROM lessons ORDER BY family")
            .fetch_all(&pool)
            .await?;
    assert_eq!(
        written,
        [
            ("coding".into(), "east".into(), None, "Check them".into()),
            (
                "project".into(),
                "east".into(),
                Some("harbor".into()),
                "Moor first".into()
            ),
        ]
    );

    let operators: Vec<Option<String>> =
        sqlx::query_scalar("SELECT promotion_operator FROM giga_reviews ORDER BY review_id")
            .fetch_all(&pool)
            .await?;
    assert_eq!(operators, vec![Some("reader".to_owned()); 3]);
    assert_eq!(
        east.status().await?,
        ServerResponse::Insula { transitions: 3 }
    );
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn giga_lesson_receipt_precedes_slow_embedding_and_the_vector_lands(
    pool: PgPool,
) -> Result<()> {
    let HouseBackend::Postgres(pg) = setup(&pool).await? else {
        bail!("expected a PostgreSQL room")
    };
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let provider = client(listener.local_addr()?, MODEL, Duration::from_secs(45))?;
    let tasks = TaskTracker::new();
    let embeddings = Embeddings::new(&pool, provider, tasks.clone());
    let east = HouseBackend::Postgres(pg.with_embeddings(embeddings));
    capture(&pool, "one", &["check bounds"]).await?;
    let list = json!({"action":"giga_candidate_list","state":"pending"});
    let Reply::GigaCandidateList { candidates } = run(&east, "east", list).await? else {
        bail!("missing candidates")
    };
    let candidate = candidates.first().context("missing candidate")?;
    let command = json!({"action":"giga_promote","candidate_id":candidate.candidate_id,
        "target":{"kind":"coding_lesson","slug":"bounds","title":"Bounds","body":"Check them","tags":["loops"]}});
    let mut promotion = frame("east", command)?;
    promotion.meta.expires_at = Some(Rfc3339Timestamp::from_utc(
        Utc::now() + Duration::from_secs(1),
    )?);

    // The listener cannot answer until the caller has its receipt and sees the committed row.
    let receipt = timeout(Duration::from_millis(900), east.execute(&promotion))
        .await
        .context("promotion waited for Ollama")??;
    let ServerResponse::Research(Reply::GigaPromote {
        candidate_id,
        record: PromotedRecord::Lesson { id },
    }) = receipt
    else {
        bail!("missing lesson receipt")
    };
    assert_eq!(candidate_id.get(), candidate.candidate_id);
    let saved: (String, Option<Vec<f32>>) = sqlx::query_as(
        "SELECT l.body, e.embedding FROM lessons l LEFT JOIN lesson_embeddings e
         ON e.lesson_id=l.id WHERE l.id=$1 AND l.scope='east'",
    )
    .bind(id.get())
    .fetch_one(&pool)
    .await?;
    assert_eq!(saved, ("Check them".into(), None));

    let pending = timeout(Duration::from_secs(3), async {
        let (stream, _) = listener.accept().await?;
        PendingEmbedding::receive(stream, tasks, "Bounds\n\nCheck them").await
    })
    .await??;
    pending.release([3.0, 4.0]).await?;
    let vector: Vec<f32> = sqlx::query_scalar(
        "SELECT embedding FROM lesson_embeddings WHERE lesson_id=$1 AND model='test:latest'",
    )
    .bind(id.get())
    .fetch_one(&pool)
    .await?;
    assert_eq!(vector, [3.0, 4.0]);
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn manual_giga_pages_honor_limits(pool: PgPool) -> Result<()> {
    let east = setup(&pool).await?;
    for i in 0..102 {
        capture(&pool, &format!("empty-{i}"), &[]).await?;
    }
    for i in 0..13 {
        capture(
            &pool,
            &format!("batch-{i}"),
            &["a", "b", "c", "d", "e", "f", "g", "h"],
        )
        .await?;
    }
    for (limit, count) in [(None, 100), (Some(101), 101)] {
        let list = json!({"action":"giga_candidate_list","limit":limit});
        let Reply::GigaCandidateList { candidates } = run(&east, "east", list).await? else {
            bail!("missing candidates")
        };
        assert_eq!(candidates.len(), count);
        let check = json!({"action":"giga_queue_maintenance","operation":"check","limit":limit});
        let Reply::GigaQueueMaintenance { eligible, .. } = run(&east, "east", check).await? else {
            bail!("missing maintenance preview")
        };
        assert_eq!(eligible.len(), count);
    }
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn maintenance_deletes_only_this_rooms_finished_events(pool: PgPool) -> Result<()> {
    let east = setup(&pool).await?;
    let west = open(&pool, "west", "reader")?;
    let empty = capture(&pool, "empty", &[]).await?;
    let cited = capture(&pool, "cited", &["keep this"]).await?;
    let pending: i64 = sqlx::query_scalar(
        "INSERT INTO giga_events(room,source_kind,payload) VALUES ('east','conversation_window','[]')
         RETURNING event_id",
    )
    .fetch_one(&pool)
    .await?;

    let maintain =
        |operation: &str| json!({"action":"giga_queue_maintenance","operation":operation});
    let receipt = |eligible: Vec<i64>, deleted| Reply::GigaQueueMaintenance { eligible, deleted };
    assert_eq!(
        run(&west, "west", maintain("purge")).await?,
        receipt(vec![], 0)
    );
    assert_eq!(
        run(&east, "east", maintain("check")).await?,
        receipt(vec![empty], 0)
    );
    assert_eq!(
        run(&east, "east", maintain("purge")).await?,
        receipt(vec![empty], 1)
    );
    let left: Vec<i64> = sqlx::query_scalar("SELECT event_id FROM giga_events ORDER BY event_id")
        .fetch_all(&pool)
        .await?;
    assert_eq!(left, [cited, pending]);
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn health_reports_the_rooms_outstanding_work(pool: PgPool) -> Result<()> {
    let east = setup(&pool).await?;
    let west = open(&pool, "west", "reader")?;
    let event = capture(&pool, "done", &[]).await?;
    sqlx::query(
        "INSERT INTO giga_events(room,source_kind,payload,capture_session,capture_key)
         SELECT room,source_kind,payload,'waiting',capture_key FROM giga_events WHERE event_id=$1",
    )
    .bind(event)
    .execute(&pool)
    .await?;

    let health = json!({"action":"giga_health"});
    assert!(matches!(
        run(&east, "east", health.clone()).await?,
        Reply::GigaHealth {
            backlog: 1,
            dead_letter: 0,
            failure_streak: 0,
            oldest_age_secs: Some(_)
        }
    ));
    assert!(matches!(
        run(&west, "west", health).await?,
        Reply::GigaHealth {
            backlog: 0,
            oldest_age_secs: None,
            ..
        }
    ));
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn orihon_pages_resume_without_gaps_and_folds_open_to_their_sources(
    pool: PgPool,
) -> Result<()> {
    let east = setup(&pool).await?;
    archive(&pool).await?;
    let read = |mut bounds: Value| {
        bounds["action"] = json!("orihon_read");
        bounds
    };
    let page = |entries: Vec<OrihonEntry>, next| Reply::OrihonRead {
        entries,
        end: 5,
        next,
    };

    for (bounds, expected) in [
        (
            json!({"mode":"range","start":1,"limit":2}),
            page(vec![unit(1, "one"), unit(2, "two")], Some(3)),
        ),
        (
            json!({"mode":"range","start":3,"limit":500}),
            page(vec![unit(3, "three"), unit(4, "four")], None),
        ),
        (json!({"mode":"range","start":5}), page(vec![], None)),
        (
            json!({"mode":"view"}),
            page(
                vec![
                    fold(1, 0, 1, "both"),
                    fold(0, 2, 2, "leaf two"),
                    unit(3, "three"),
                    unit(4, "four"),
                ],
                None,
            ),
        ),
        // A cut through a fold must not reveal the sequence after it.
        (
            json!({"mode":"view","end":1}),
            page(vec![fold(0, 0, 0, "leaf zero")], None),
        ),
        (
            json!({"mode":"unfold","level":1,"first":0}),
            page(
                vec![fold(0, 0, 0, "leaf zero"), fold(0, 1, 1, "leaf one")],
                None,
            ),
        ),
        (
            json!({"mode":"unfold","level":0,"first":2}),
            page(vec![unit(2, "two")], None),
        ),
    ] {
        assert_eq!(run(&east, "east", read(bounds)).await?, expected);
    }

    let unwritten = read(json!({"mode":"unfold","level":1,"first":2}));
    assert_eq!(
        refusal(&east, "east", unwritten).await?,
        FailureClass::NotFound
    );
    let misaligned = read(json!({"mode":"unfold","level":1,"first":1}));
    assert_eq!(
        refusal(&east, "east", misaligned).await?,
        FailureClass::InvalidInput
    );
    assert_eq!(
        run(
            &open(&pool, "west", "reader")?,
            "west",
            read(json!({"mode":"view"}))
        )
        .await?,
        Reply::OrihonRead {
            entries: vec![],
            end: 0,
            next: None
        }
    );
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn manual_archive_pages_honor_limits(pool: PgPool) -> Result<()> {
    let east = setup(&pool).await?;
    let room = RoomKey::parse("east")?;
    let archive = PgArchive::new(&pool, &room);
    for seq in 0..66 {
        archive
            .save(&Entry::new(Key::Unit(seq), "lantern")?)
            .await?;
    }
    for (mut command, default) in [
        (json!({"action":"orihon_read","mode":"range","start":0}), 64),
        (
            json!({"action":"orihon_read","mode":"search","query":"lantern"}),
            10,
        ),
    ] {
        for count in [default, 65, 66] {
            let Reply::OrihonRead { entries, .. } = run(&east, "east", command.clone()).await?
            else {
                bail!("missing archive page")
            };
            assert_eq!(entries.len(), count);
            command["limit"] = if count == default {
                json!(65)
            } else {
                json!(u16::MAX)
            };
        }
    }
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn large_units_split_pages_but_never_stall_them(pool: PgPool) -> Result<()> {
    let east = setup(&pool).await?;
    let room = RoomKey::parse("east")?;
    let text = "word ".repeat(120_000);
    for seq in 0..2 {
        PgArchive::new(&pool, &room)
            .save(&Entry::new(Key::Unit(seq), &text)?)
            .await?;
    }

    for (start, resume) in [(0, Some(1)), (1, None)] {
        let command = json!({"action":"orihon_read","mode":"range","start":start});
        let Reply::OrihonRead { entries, next, .. } = run(&east, "east", command).await? else {
            bail!("missing page")
        };
        assert_eq!(entries.len(), 1);
        assert_eq!(next, resume);
    }
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn wrong_operators_and_retired_rooms_cannot_read_or_change_research(
    pool: PgPool,
) -> Result<()> {
    let east = setup(&pool).await?;
    let intruder = open(&pool, "east", "other")?;
    archive(&pool).await?;
    let event = capture(&pool, "empty", &[]).await?;
    capture(&pool, "one", &["first"]).await?;
    let candidate: i64 = sqlx::query_scalar("SELECT candidate_id FROM giga_candidates")
        .fetch_one(&pool)
        .await?;
    let promote =
        |target: Value| json!({"action":"giga_promote","candidate_id":candidate,"target":target});
    let commands = [
        json!({"action":"giga_candidate_list"}),
        json!({"action":"giga_health"}),
        json!({"action":"giga_queue_maintenance","operation":"check"}),
        json!({"action":"giga_queue_maintenance","operation":"purge"}),
        promote(json!({"kind":"memory","title":"Tide","body":"Turned"})),
        promote(json!({"kind":"coding_lesson","slug":"a","title":"A","body":"B"})),
        promote(json!({"kind":"project_lesson","project":"p","slug":"a","title":"A","body":"B"})),
        json!({"action":"orihon_read","mode":"range","start":0}),
        json!({"action":"orihon_read","mode":"unfold","level":1,"first":0}),
        json!({"action":"orihon_read","mode":"view"}),
        json!({"action":"orihon_read","mode":"search","query":"one"}),
        json!({"action":"orihon_status"}),
        json!({"action":"orihon_record","text":"not allowed"}),
        json!({"action":"orihon_fold_view","budget_bytes":1024,"target_bytes":512,"tail_units":2}),
    ];

    for command in &commands {
        assert_eq!(
            refusal(&intruder, "east", command.clone()).await?,
            FailureClass::Forbidden,
            "{command}"
        );
    }
    sqlx::query("UPDATE spirits SET status='retired', retired_at=now() WHERE room='east'")
        .execute(&pool)
        .await?;
    for command in &commands {
        assert_eq!(
            refusal(&east, "east", command.clone()).await?,
            FailureClass::Forbidden,
            "{command}"
        );
    }

    let state: String = sqlx::query_scalar("SELECT review_state FROM giga_candidates")
        .fetch_one(&pool)
        .await?;
    assert_eq!(
        GigaReviewState::Pending,
        serde_json::from_value(json!(state))?
    );
    let kept: bool = sqlx::query_scalar("SELECT EXISTS(SELECT FROM giga_events WHERE event_id=$1)")
        .bind(event)
        .fetch_one(&pool)
        .await?;
    assert!(kept);
    let written: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM memories) + (SELECT count(*) FROM lessons)",
    )
    .fetch_one(&pool)
    .await?;
    assert_eq!(written, 0);
    Ok(())
}
