use anyhow::{Context, Result};
use hearth::machines::keeper_and_crane::{CraneOutboxEvent as Event, CraneOutboxState as State};
use hearth_ids::{OperatorKey, RoomKey};
use origami::{Room, cranes::Broker, install, sea};
use sqlx::PgPool;

async fn setup(pool: &PgPool) -> Result<()> {
    sqlx::raw_sql(include_str!("../../../substrate/schema_v1.sql"))
        .execute(pool)
        .await?;
    install(pool).await?;
    install(pool).await?;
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
    assert_eq!(north.wake().await?.body, text);
    assert!(south.wake().await.is_err());
    let first = north.lease().await?.context("missing lease")?;
    assert!(north.lease().await?.is_none());
    let old = first.encode(&key)?;
    assert!(!std::str::from_utf8(&old)?.contains("private letter"));
    assert!(south.accept(&old, &key).await.is_err());
    assert!(north.accept(&old, &[4; 32]).await.is_err());
    assert!(north.accept(b"{}", &key).await.is_err());
    assert_eq!(first.settle(&north, Event::Retry).await?, State::Pending);
    let lease = north.lease().await?.context("missing retry")?;
    assert_eq!(lease.encode(&key)?, old);
    lease.settle(&north, Event::Publish).await?;
    let next = north
        .sleep("new", Some(&OperatorKey::parse("owner")?))
        .await?;
    let second = north.lease().await?.context("missing second lease")?;
    let payload = second.encode(&key)?;
    assert_eq!(
        north
            .accept(&payload, &key)
            .await?
            .context("not accepted")?
            .id,
        next.memory_id
    );
    assert!(north.accept(&payload, &key).await?.is_none());
    assert!(north.accept(&old, &key).await?.is_none());
    sqlx::query("UPDATE memories SET body='changed' WHERE id=$1")
        .bind(next.memory_id)
        .execute(&pool)
        .await?;
    assert!(north.accept(&payload, &key).await.is_err());
    assert!(north.wake().await.is_err());
    sqlx::query("INSERT INTO memories(room,title,body) VALUES('north','visible','x'),('south','hidden','y')").execute(&pool).await?;
    assert_eq!(
        north
            .unboated_tail()
            .await?
            .iter()
            .map(|x| x.1.as_str())
            .collect::<Vec<_>>(),
        ["visible"]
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
    assert!(broker.relay().await?.is_some());
    assert!(broker.relay().await?.is_none());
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
    assert_eq!(
        reader.receive().await?.context("lost delivery")?.id,
        receipt.memory_id
    );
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

#[sqlx::test(migrations = false)]
async fn expired_lease_is_fenced(pool: PgPool) -> Result<()> {
    setup(&pool).await?;
    let room = Room {
        pool: &pool,
        key: &RoomKey::parse("north")?,
    };
    room.sleep("first", None).await?;
    let late = room.lease().await?.context("missing lease")?;
    sqlx::raw_sql("ALTER TABLE crane_outbox DISABLE TRIGGER crane_outbox_state_guard; UPDATE crane_outbox SET updated_at=now()-interval '1 minute'; ALTER TABLE crane_outbox ENABLE TRIGGER crane_outbox_state_guard").execute(&pool).await?;
    let current = room.lease().await?.context("lost recovery")?;
    assert!(late.settle(&room, Event::Publish).await.is_err());
    assert_eq!(
        current.settle(&room, Event::Exhaust).await?,
        State::DeadLetter
    );
    assert!(room.lease().await?.is_none());
    Ok(())
}
