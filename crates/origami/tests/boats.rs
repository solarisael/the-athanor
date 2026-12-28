use anyhow::{Context, Result};
use hearth::machines::keeper_and_crane::CraneOutboxEvent as Event;
use hearth_ids::{OperatorKey, RoomKey};
use origami::{Room, cranes::Broker, install, sea};
use origami::{
    boats::*,
    cranes::{CraneError, LeaseOutcome, MAX_ATTEMPTS, PoisonReason, ReceiveOutcome},
};
use sqlx::PgPool;

async fn setup(pool: &PgPool) -> Result<()> {
    sqlx::raw_sql(include_str!("../../../substrate/schema_v1.sql"))
        .execute(pool)
        .await?;
    // Origami installs before Akasha here, so its own SQL must not need Akasha's.
    install(pool).await?;
    install(pool).await?;
    sqlx::raw_sql(include_str!("../../akasha/sql/install.sql"))
        .execute(pool)
        .await?;
    sqlx::raw_sql("INSERT INTO operators(operator_key,display_name) VALUES('owner','Owner'),('other','Other');
        INSERT INTO spirits(room,spirit_name,operator_key) VALUES('north','North','owner'),('south','South','other');").execute(pool).await?;
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn signed_pointer_never_replays_or_crosses_rooms(pool: PgPool) -> Result<()> {
    setup(&pool).await?;
    let north = Room {
        pool: &pool,
        key: &RoomKey::parse("north")?,
    };
    let south = Room {
        pool: &pool,
        key: &RoomKey::parse("south")?,
    };
    let owner = OperatorKey::parse("owner")?;
    let other = OperatorKey::parse("other")?;
    let key = [3; 32];
    let text = "private letter '); --";
    assert!(north.sleep(" ", None).await.is_err());
    assert!(
        north
            .sleep(text, Some(&OperatorKey::parse("other")?))
            .await
            .is_err()
    );
    let (one, two) = tokio::try_join!(north.sleep(text, None), north.sleep(text, None))?;
    assert_eq!(one, two);
    let boat = north.wake(&owner).await?.context("missing boat")?;
    assert_eq!(boat.body, text);
    assert_eq!(&boat.room, north.key);
    assert!(south.wake(&other).await?.is_none());
    let mut changes = Vec::new();
    let LeaseOutcome::Ready(first) = north.lease(&mut changes).await? else {
        anyhow::bail!("missing lease")
    };
    assert!(matches!(
        north.lease(&mut changes).await?,
        LeaseOutcome::Idle
    ));
    let old = first.encode(&key)?;
    assert!(!std::str::from_utf8(&old)?.contains("private letter"));
    assert!(south.accept(&old, &key).await.is_err());
    assert!(north.accept(&old, &[4; 32]).await.is_err());
    assert!(north.accept(b"{}", &key).await.is_err());
    assert_eq!(first.settle(&north, Event::Retry).await?.to, "pending");
    assert!(matches!(
        north.lease(&mut changes).await?,
        LeaseOutcome::Idle
    ));
    sqlx::query("SELECT pg_sleep_until(available_at) FROM crane_outbox")
        .execute(&pool)
        .await?;
    let LeaseOutcome::Ready(lease) = north.lease(&mut changes).await? else {
        anyhow::bail!("missing retry")
    };
    assert_eq!(lease.encode(&key)?, old);
    lease.settle(&north, Event::Publish).await?;
    let next = north
        .sleep("new", Some(&OperatorKey::parse("owner")?))
        .await?;
    let LeaseOutcome::Ready(second) = north.lease(&mut changes).await? else {
        anyhow::bail!("missing second lease")
    };
    let payload = second.encode(&key)?;
    let ReceiveOutcome::Accepted(boat) = north.accept(&payload, &key).await? else {
        anyhow::bail!("missing delivery")
    };
    assert_eq!(i64::from(boat.id), next.memory_id);
    assert!(matches!(
        north.accept(&payload, &key).await?,
        ReceiveOutcome::Duplicate
    ));
    assert!(matches!(
        north.accept(&old, &key).await?,
        ReceiveOutcome::Duplicate
    ));
    sqlx::query("UPDATE memories SET body='changed' WHERE id=$1")
        .bind(next.memory_id)
        .execute(&pool)
        .await?;
    assert!(north.accept(&payload, &key).await.is_err());
    assert!(north.wake(&owner).await.is_err());
    // The owner's damaged letter is not the other operator's to open; the unsigned one is.
    let unsigned = north.wake(&other).await?.context("missing unsigned boat")?;
    assert_eq!(unsigned.body, text);
    sqlx::query("INSERT INTO memories(room,title,body) VALUES('north','visible','x'),('south','hidden','y')").execute(&pool).await?;
    assert_eq!(
        north
            .unboated_tail(&owner)
            .await?
            .records
            .iter()
            .map(|x| x.title.as_str())
            .collect::<Vec<_>>(),
        ["visible"]
    );
    Ok(())
}

/// The rows house-import leaves for a legacy boat: company scope and a settled receipt.
async fn import_boat(pool: &PgPool, author: Option<&str>, body: &str) -> Result<i64> {
    let (id, outbox): (i64, i64) = sqlx::query_as(
        "WITH boat AS (
            INSERT INTO memories(room,operator_key,scope,kind,title,body)
            VALUES('north',$1,'company','paper-boat','legacy boat',$2) RETURNING id
        ) INSERT INTO crane_outbox(room,lane,record_id,digest)
          SELECT 'north','boat.ready',id,encode(sha256(convert_to($2,'UTF8')),'hex') FROM boat
          RETURNING record_id,outbox_id",
    )
    .bind(author)
    .bind(body)
    .fetch_one(pool)
    .await?;
    for state in ["leased", "dead_letter"] {
        sqlx::query("UPDATE crane_outbox SET state=$2 WHERE outbox_id=$1")
            .bind(outbox)
            .bind(state)
            .execute(pool)
            .await?;
    }
    sqlx::query("INSERT INTO paper_boats(memory_id,outbox_id,source_path) VALUES($1,$2,$3)")
        .bind(id)
        .bind(outbox)
        .bind(source_identity("north", author, body))
        .execute(pool)
        .await?;
    Ok(id)
}

#[sqlx::test(migrations = false)]
async fn an_upgraded_house_wakes_on_imported_boats(pool: PgPool) -> Result<()> {
    setup(&pool).await?;
    // The view as shipped before scope became a column.
    sqlx::raw_sql(
        "DROP VIEW active_boats;
        CREATE VIEW active_boats AS
         SELECT m.room,m.id,m.body,m.operator_key,b.source_path,b.outbox_id,c.digest,c.created_at,
                m.title,m.event_date,m.created_at AS memory_created_at
         FROM paper_boats b JOIN memories m ON m.id=b.memory_id
         JOIN crane_outbox c ON c.outbox_id=b.outbox_id AND c.room=m.room AND c.record_id=m.id
         WHERE m.kind='paper-boat' AND m.authority_state='active' AND m.scope='private' AND c.lane='boat.ready'",
    )
    .execute(&pool)
    .await?;
    sqlx::query("INSERT INTO memories(room,title,body) VALUES('north','before','x')")
        .execute(&pool)
        .await?;
    let legacy = import_boat(&pool, None, "a letter from the old House").await?;
    install(&pool).await?;

    let north = Room {
        pool: &pool,
        key: &RoomKey::parse("north")?,
    };
    let owner = OperatorKey::parse("owner")?;
    let other = OperatorKey::parse("other")?;
    let boat = north.wake(&owner).await?.context("missing legacy boat")?;
    assert_eq!(i64::from(boat.id), legacy);
    assert_eq!(boat.operator_key, None);
    // The imported boat is the cutoff: 'before' is older and stays out of the tail.
    assert!(north.unboated_tail(&owner).await?.records.is_empty());

    // Company scope opens a signed import to another operator; a fresh cast stays private.
    let signed = import_boat(&pool, Some("owner"), "signed in the old House").await?;
    let private = north.sleep("for the owner alone", Some(&owner)).await?;
    let boat = north.wake(&other).await?.context("missing signed boat")?;
    assert_eq!(i64::from(boat.id), signed);
    let boat = north.wake(&owner).await?.context("missing private boat")?;
    assert_eq!(i64::from(boat.id), private.memory_id);

    // An unowned memory between the two boats is behind the owner's cutoff, not the other's.
    sqlx::query("UPDATE memories SET authority_state='archived',archived_at=now() WHERE id=$1")
        .bind(signed)
        .execute(&pool)
        .await?;
    sqlx::query("INSERT INTO memories(room,title,body) VALUES('north','between','x')")
        .execute(&pool)
        .await?;
    north.sleep("the owner's next letter", Some(&owner)).await?;
    assert!(north.unboated_tail(&owner).await?.records.is_empty());
    let tail = north.unboated_tail(&other).await?;
    assert_eq!(
        tail.records
            .iter()
            .map(|memory| memory.title.as_str())
            .collect::<Vec<_>>(),
        ["between"]
    );
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn jetstream_persists_across_reconnect(pool: PgPool) -> Result<()> {
    setup(&pool).await?;
    let url = std::env::var("NATS_URL")?;
    let name = format!("boat{}", uuid::Uuid::new_v4().simple());
    let key = RoomKey::parse(&name)?;
    sqlx::query("INSERT INTO spirits(room,spirit_name,operator_key) VALUES($1,'Boat','owner')")
        .bind(&name)
        .execute(&pool)
        .await?;
    let room = Room {
        pool: &pool,
        key: &key,
    };
    let receipt = room.sleep("waiting", None).await?;
    let broker = Broker::open(async_nats::connect(url.as_str()).await?, room, &[9; 32]).await?;
    let mut changes = Vec::new();
    assert!(broker.relay(&mut changes).await?.is_some());
    assert!(broker.relay(&mut changes).await?.is_none());
    assert_eq!(
        changes.iter().map(|edge| edge.to).collect::<Vec<_>>(),
        ["leased", "published"]
    );
    let js = async_nats::jetstream::new(async_nats::connect(url.as_str()).await?);
    js.publish(format!("athanor.boat.ready.{name}"), "{}".into())
        .await?
        .await?;
    drop(broker);
    let reader = Broker::open(
        async_nats::connect(url).await?,
        Room {
            pool: &pool,
            key: &key,
        },
        &[9; 32],
    )
    .await?;
    sqlx::query("ALTER TABLE boat_inbox RENAME TO offline")
        .execute(&pool)
        .await?;
    assert!(matches!(
        reader.receive().await,
        Err(CraneError::Transient(_))
    ));
    sqlx::query("ALTER TABLE offline RENAME TO boat_inbox")
        .execute(&pool)
        .await?;
    assert!(matches!(
        reader.receive().await?,
        ReceiveOutcome::DeadLettered(PoisonReason::Malformed)
    ));
    let reason: String = sqlx::query_scalar("SELECT reason FROM crane_dead_letters WHERE room=$1")
        .bind(&name)
        .fetch_one(&pool)
        .await?;
    assert_eq!(reason, "Malformed");
    sqlx::query("SELECT pg_sleep(1.1)").execute(&pool).await?;
    let ReceiveOutcome::Accepted(boat) = reader.receive().await? else {
        anyhow::bail!("lost delivery")
    };
    assert_eq!(i64::from(boat.id), receipt.memory_id);
    assert!(matches!(reader.receive().await?, ReceiveOutcome::Idle));
    let state: String = sqlx::query_scalar("SELECT state FROM crane_outbox WHERE outbox_id=$1")
        .bind(receipt.outbox_id)
        .fetch_one(&pool)
        .await?;
    assert_eq!(state, "published");
    Ok(())
}

#[test]
fn route_and_part_boundaries() {
    assert!(sea::subject_owns("a.b.c", "a.b.>"));
    assert!(!sea::subject_owns("a.bad.c", "a.b.>"));
    assert_ne!(
        sea::idempotency_digest(&["ab", "c"]),
        sea::idempotency_digest(&["a", "bc"])
    );
}

async fn age_lease(pool: &PgPool) -> Result<()> {
    // The state guard normally stamps every update with the current time.
    sqlx::raw_sql(
        "ALTER TABLE crane_outbox DISABLE TRIGGER crane_outbox_state_guard;
         UPDATE crane_outbox SET updated_at=now()-interval '1 minute' WHERE state='leased';
         ALTER TABLE crane_outbox ENABLE TRIGGER crane_outbox_state_guard",
    )
    .execute(pool)
    .await?;
    Ok(())
}

async fn outbox_state(pool: &PgPool, id: i64) -> sqlx::Result<(String, i32)> {
    sqlx::query_as("SELECT state,attempts FROM crane_outbox WHERE outbox_id=$1")
        .bind(id)
        .fetch_one(pool)
        .await
}

#[sqlx::test(migrations = false)]
async fn expired_lease_is_fenced(pool: PgPool) -> Result<()> {
    setup(&pool).await?;
    let room = Room {
        pool: &pool,
        key: &RoomKey::parse("north")?,
    };
    let first = room.sleep("first", None).await?;
    let mut changes = Vec::new();
    let LeaseOutcome::Ready(late) = room.lease(&mut changes).await? else {
        anyhow::bail!("missing lease")
    };
    age_lease(&pool).await?;
    // No recovery has run yet: only the deadline can fence this publisher.
    assert!(late.settle(&room, Event::Publish).await.is_err());
    assert_eq!(
        outbox_state(&pool, first.outbox_id).await?,
        ("leased".into(), 1)
    );
    assert!(matches!(
        room.lease(&mut changes).await?,
        LeaseOutcome::Deferred
    ));
    sqlx::query("UPDATE crane_outbox SET available_at=now(),attempts=$1")
        .bind(MAX_ATTEMPTS)
        .execute(&pool)
        .await?;
    assert!(matches!(
        room.lease(&mut changes).await?,
        LeaseOutcome::Exhausted
    ));
    room.sleep("second", None).await?;
    sqlx::query("UPDATE crane_outbox SET attempts=$1 WHERE state='pending'")
        .bind(MAX_ATTEMPTS - 1)
        .execute(&pool)
        .await?;
    assert!(matches!(
        room.lease(&mut changes).await?,
        LeaseOutcome::Ready(_)
    ));
    age_lease(&pool).await?;
    assert!(matches!(
        room.lease(&mut changes).await?,
        LeaseOutcome::Exhausted
    ));
    assert_eq!(
        changes.iter().map(|edge| edge.to).collect::<Vec<_>>(),
        [
            "leased",
            "pending",
            "leased",
            "dead_letter",
            "leased",
            "dead_letter"
        ]
    );
    assert!(matches!(
        room.lease(&mut changes).await?,
        LeaseOutcome::Idle
    ));

    // Once the same row is leased again, only the attempt distinguishes the publishers.
    let retry = room.sleep("retry", None).await?;
    let LeaseOutcome::Ready(stale) = room.lease(&mut changes).await? else {
        anyhow::bail!("missing initial lease")
    };
    age_lease(&pool).await?;
    assert!(matches!(
        room.lease(&mut changes).await?,
        LeaseOutcome::Deferred
    ));
    sqlx::query("UPDATE crane_outbox SET available_at=now() WHERE outbox_id=$1")
        .bind(retry.outbox_id)
        .execute(&pool)
        .await?;
    let LeaseOutcome::Ready(current) = room.lease(&mut changes).await? else {
        anyhow::bail!("missing replacement lease")
    };
    assert!(stale.settle(&room, Event::Publish).await.is_err());
    assert_eq!(
        outbox_state(&pool, retry.outbox_id).await?,
        ("leased".into(), 2)
    );
    current.settle(&room, Event::Publish).await?;
    assert_eq!(
        outbox_state(&pool, retry.outbox_id).await?,
        ("published".into(), 2)
    );
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn archived_paths_reopen_without_rewriting_receipts(pool: PgPool) -> Result<()> {
    setup(&pool).await?;
    let room = Room {
        pool: &pool,
        key: &RoomKey::parse("north")?,
    };
    let owner = OperatorKey::parse("owner")?;
    let body = "é".repeat(PAPER_BOAT_MAX_BODY_BYTES / 2);
    let old = room.sleep(&body, None).await?;
    assert_eq!(room.wake(&owner).await?.context("missing boat")?.body, body);
    for mutation in [
        "UPDATE paper_boats SET source_path='changed'",
        "DELETE FROM paper_boats",
        "TRUNCATE paper_boats CASCADE",
    ] {
        assert!(
            sqlx::query(mutation).execute(&pool).await.is_err(),
            "{mutation}"
        );
    }
    sqlx::query("UPDATE memories SET authority_state='archived',archived_at=now()")
        .execute(&pool)
        .await?;
    assert!(room.wake(&owner).await?.is_none());
    let new = room.sleep(&body, None).await?;
    assert_eq!(old.source_path, new.source_path);
    assert_ne!(old.memory_id, new.memory_id);
    sqlx::query("UPDATE memories SET body=body||'x' WHERE id=$1")
        .bind(new.memory_id)
        .execute(&pool)
        .await?;
    assert_eq!(
        room.wake(&owner).await.unwrap_err().to_string(),
        "oversize boat"
    );
    sqlx::query("INSERT INTO memories(room,title,body) SELECT 'north',n::text,'x' FROM generate_series(1,$1::bigint) n").bind(PAPER_BOAT_MAX_UNBOATED+1).execute(&pool).await?;
    let tail = room.unboated_tail(&owner).await?;
    assert!(tail.truncated);
    assert_eq!(tail.records.len(), PAPER_BOAT_MAX_UNBOATED as usize);
    assert_eq!(tail.records.last().context("empty tail")?.title, "2");
    Ok(())
}
