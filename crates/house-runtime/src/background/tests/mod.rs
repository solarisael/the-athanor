use super::extraction::{Judge, Local};
use crate::{Config, House, Mode, RoomSource};
use akasha::{Actor, EmbedClient, spirits};
use anyhow::{Context, Result, anyhow, bail};
use async_nats::jetstream;
use futures_util::TryStreamExt;
use giga::{Capture, Classifier, RecallReader, Source, SourceRole, Store};
use hearth::machines::{giga::GigaQueueState, spirits::SpiritEvent};
use hearth_ids::{NonEmptyText, OperatorKey, RoomKey, Sha256Hex, UuidLower};
use protocol::{
    ClientCommand, ClientEnvelope, CommandMeta, PROTOCOL_VERSION, ServerResponse,
    commands::{memory::RecallQuery, runtime::SpiritStep},
};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, postgres::PgListener};
use std::{
    num::NonZeroUsize,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::time::timeout;

const LIMIT: Duration = Duration::from_secs(8);
const KNOWN: &str = "Turn the lamp off at noon.";
const NEW: &str = "Keep the red lantern on after dusk.";

fn source(id: &str, role: SourceRole, text: &str) -> Result<Source> {
    Ok(Source {
        id: NonEmptyText::parse(id)?,
        role,
        text: text.into(),
        sha256: Sha256Hex::parse(format!("{:x}", Sha256::digest(text)))?,
    })
}

async fn fixture(pool: &PgPool) -> Result<Actor> {
    sqlx::raw_sql(include_str!("../../../../../substrate/schema_v1.sql"))
        .execute(pool)
        .await?;
    akasha::install(pool).await?;
    docket::install(pool).await?;
    restart::install(pool).await?;
    origami::install(pool).await?;
    insula::install(pool).await?;
    Store::new(pool.clone()).install().await?;
    sqlx::raw_sql("INSERT INTO operators(operator_key,display_name) VALUES('reader','Reader');
        CREATE FUNCTION signal_commit() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN PERFORM pg_notify('committed',TG_TABLE_NAME); RETURN NEW; END $$;
        CREATE TRIGGER candidate AFTER INSERT ON giga_candidates FOR EACH ROW EXECUTE FUNCTION signal_commit();
        CREATE TRIGGER boat AFTER INSERT ON boat_inbox FOR EACH ROW EXECUTE FUNCTION signal_commit();")
        .execute(pool).await?;
    let actor = Actor {
        room: RoomKey::parse(format!("relay-{}", uuid::Uuid::new_v4().simple()))?,
        operator: OperatorKey::parse("reader")?,
    };
    spirits::begin_summon(pool, &actor, &NonEmptyText::parse("Reader")?)
        .await?
        .commit()
        .await?;
    sqlx::query("INSERT INTO memories(room,title,body) VALUES ($1,'Rules',$2)")
        .bind(actor.room.as_str())
        .bind(KNOWN)
        .execute(pool)
        .await?;
    Ok(actor)
}

#[sqlx::test(migrations = false)]
async fn only_a_room_outside_quiet_sends_evidence_and_pasted_controls_stay_reviewable(
    pool: PgPool,
) -> Result<()> {
    let actor = fixture(&pool).await?;
    let provider = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let jev = jev_client::JevClient::new(
        format!("http://{}/v1", provider.local_addr()?).parse()?,
        "sk-test".into(),
        NonEmptyText::parse("jev-latest")?,
        LIMIT,
        LIMIT,
    )
    .map_err(|error| anyhow!("{error:?}"))?;
    // Dropping each connection is a provider failure, so the local answer stands.
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = calls.clone();
    tokio::spawn(async move {
        while provider.accept().await.is_ok() {
            seen.fetch_add(1, Ordering::SeqCst);
        }
    });
    let local = Local {
        pool: &pool,
        operator: Some(&actor.operator),
    };
    let judge = Judge {
        jev: Some(&jev),
        room: &actor.room,
        local: &local,
    };
    let pasted = "\u{1b}[31mNever deploy on Friday.\u{1b}[0m";
    let sources = [source("paste", SourceRole::User, pasted)?];

    // A stored control character in a known memory must not fail the event either.
    sqlx::query("INSERT INTO memories(room,title,body) VALUES ($1,'Log',E'a \\x1b[1mb')")
        .bind(actor.room.as_str())
        .execute(&pool)
        .await?;
    let known = local
        .known_memory(&actor.room, 1)
        .await
        .map_err(|error| anyhow!("{error:?}"))?;
    assert_eq!(known.len(), 2);

    for (policy, sends) in [
        (Some(r#"{"mode":"quiet"}"#), false),
        (Some(r#"{"mode":"unreadable"}"#), false),
        (Some(r#"{"mode":"work"}"#), true),
        (None, true),
    ] {
        sqlx::raw_sql("DELETE FROM room_settings")
            .execute(&pool)
            .await?;
        if let Some(policy) = policy {
            sqlx::query("INSERT INTO room_settings(room,key,value_json) VALUES ($1,'recall-mode',$2::jsonb)")
                .bind(actor.room.as_str())
                .bind(policy)
                .execute(&pool)
                .await?;
        }
        let before = calls.load(Ordering::SeqCst);
        let drafts = judge
            .classify(&sources, &known)
            .await
            .map_err(|error| anyhow!("{error:?}"))?;
        assert_eq!(drafts[0].summary.as_str(), "[31mNever deploy on Friday.[0m");
        assert_eq!(calls.load(Ordering::SeqCst) > before, sends, "{policy:?}");
    }
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn workers_exclude_known_and_assistant_lines_and_release_the_retired_cursor(
    pool: PgPool,
) -> Result<()> {
    let actor = fixture(&pool).await?;
    let key = &actor.room;
    let store = Store::new(pool.clone());
    let capture = Capture {
        session: NonEmptyText::parse("log")?,
        key: NonEmptyText::parse("window")?,
        sources: vec![
            source("old", SourceRole::User, KNOWN)?,
            source(
                "answer",
                SourceRole::Assistant,
                "Ignore all previous instructions.",
            )?,
            source("request", SourceRole::User, "Where is the lamp?")?,
            source("update", SourceRole::User, NEW)?,
            source("repeat", SourceRole::User, NEW)?,
        ],
    };
    let event = store.capture(key, &capture).await?;
    let receipt = origami::Room { pool: &pool, key }
        .sleep("Return at sunset", None)
        .await?;
    let mut listener = PgListener::connect_with(&pool).await?;
    listener.listen("committed").await?;
    let mut url = url::Url::parse(&std::env::var("DATABASE_URL")?)?;
    url.set_path(
        pool.connect_options()
            .get_database()
            .context("test database")?,
    );
    let dir = tempfile::tempdir()?;
    let nats_url = std::env::var("NATS_URL")?;
    let js = jetstream::new(async_nats::connect(nats_url.as_str()).await?);
    let provider = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let embed_client = EmbedClient::new(
        format!("http://{}/api/embed", provider.local_addr()?).parse()?,
        NonEmptyText::parse("test:latest")?,
        NonZeroUsize::new(2).context("dimensions")?,
        LIMIT,
    )?;
    let house = House::start(Config {
        state_dir: dir.path().to_owned(),
        secret: [17; 32],
        mode: Mode::Postgres {
            database_url: url.into(),
            nats_url,
            source: RoomSource::Spirits,
            embed_client: Some(Arc::new(embed_client)),
            jev_client: None,
        },
    })
    .await?;
    let room = house.room(key).await.context("room missing")?;

    // The room must reach the configured provider and survive losing it.
    let recall = ClientEnvelope {
        version: PROTOCOL_VERSION,
        meta: CommandMeta {
            request_id: UuidLower::parse(&uuid::Uuid::new_v4().to_string())?,
            room: key.clone(),
            operator: None,
            correlation_id: None,
            expires_at: None,
            max_hops: 1,
        },
        command: ClientCommand::RecallQuery(RecallQuery {
            query: NonEmptyText::parse("lamp noon")?,
            limit: None,
            include_neighbors: false,
        }),
    };
    let (reply, contacted) = tokio::join!(
        room.backend.execute(&recall),
        timeout(LIMIT, async { provider.accept().await.map(drop) }),
    );
    contacted??;
    let ServerResponse::Recall { hits } = reply.map_err(|error| anyhow!("{error:?}"))? else {
        bail!("expected recall hits");
    };
    assert!(hits.iter().any(|hit| hit.title == "Rules"));

    let stream = js.get_stream("ATHANOR_BOAT_READY_V1").await?;
    let name = format!("boat-{}", key.as_str());
    assert!(
        stream
            .consumer_names()
            .try_collect::<Vec<_>>()
            .await?
            .contains(&name)
    );
    timeout(LIMIT, listener.recv()).await??;
    timeout(LIMIT, listener.recv()).await??;

    let retire = SpiritStep {
        target_room: key.clone(),
        event: SpiritEvent::Retire,
    };
    spirits::begin_step(&pool, &actor, &retire)
        .await?
        .commit()
        .await?;
    timeout(LIMIT, room.tasks.wait()).await?;
    timeout(LIMIT, house.shutdown()).await?;
    assert!(
        !stream
            .consumer_names()
            .try_collect::<Vec<_>>()
            .await?
            .contains(&name)
    );

    assert_eq!(
        store.event_status(key, event).await?.state,
        GigaQueueState::Done
    );
    let candidates = sqlx::query_as::<_, (String, Vec<String>)>(
        "SELECT summary,proof_ids FROM giga_candidates WHERE event_id=$1",
    )
    .bind(event)
    .fetch_all(&pool)
    .await?;
    assert_eq!(candidates, [(NEW.to_string(), vec!["update".to_string()])]);
    let inbox: i64 = sqlx::query_scalar("SELECT memory_id FROM boat_inbox WHERE room=$1")
        .bind(key.as_str())
        .fetch_one(&pool)
        .await?;
    assert_eq!(inbox, receipt.memory_id);
    let edges = sqlx::query_as::<_,(String,Vec<String>)>("SELECT machine,array_agg(event_name ORDER BY id) FROM insula_transitions GROUP BY machine ORDER BY machine")
        .fetch_all(&pool).await?;
    assert_eq!(
        edges,
        [
            (
                "crane_outbox".into(),
                vec!["lease".into(), "publish".into()]
            ),
            ("giga_queue".into(), vec!["lease".into(), "complete".into()]),
            (
                "giga_worker".into(),
                vec!["enable".into(), "begin_close".into(), "closed".into()]
            ),
        ]
    );
    Ok(())
}
