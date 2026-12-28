use akasha::{Actor, spirits};
use anyhow::{Context, Result};
use hearth::machines::spirits::SpiritEvent;
use hearth_ids::{NonEmptyText, OperatorKey, RoomKey};
use house_runtime::{Config, House, Mode, RoomSource};
use protocol::{HouseMode, commands::runtime::SpiritStep};
use sqlx::PgPool;
use std::{sync::Arc, time::Duration};
use tokio::time::timeout;

const LIMIT: Duration = Duration::from_secs(5);

#[tokio::test]
async fn shutdown_fences_all_vault_rooms_before_joining_outstanding_work() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let east = RoomKey::parse("east")?;
    let west = RoomKey::parse("west")?;
    let config = |rooms| Config {
        state_dir: dir.path().join("state"),
        secret: [0; 32],
        mode: Mode::Vault {
            root: dir.path().join("vault"),
            rooms,
        },
    };
    assert!(
        House::start(config(vec![east.clone(), east.clone()]))
            .await
            .is_err()
    );

    let house = House::start(config(vec![east.clone(), west.clone()])).await?;
    assert_eq!(house.mode(), HouseMode::Vault);
    let one = house.room(&east).await.context("east missing")?;
    let two = house.room(&west).await.context("west missing")?;
    assert_eq!(one.backend.identity().operator, None);
    let busy = one.tasks.token();
    let owner = house.clone();
    let shutdown = tokio::spawn(async move { owner.shutdown().await });
    timeout(LIMIT, two.cancel.cancelled()).await?;
    assert!(one.cancel.is_cancelled());
    assert!(house.rooms().await.is_empty());
    assert!(!shutdown.is_finished());

    drop(busy);
    timeout(LIMIT, shutdown).await??;
    assert!(one.tasks.is_closed() && two.tasks.is_closed());
    Ok(())
}

async fn summon(pool: &PgPool) -> Result<Actor> {
    let actor = Actor {
        room: RoomKey::parse(format!("test-{}", uuid::Uuid::new_v4().simple()))?,
        operator: OperatorKey::parse("reader")?,
    };
    spirits::begin_summon(pool, &actor, &NonEmptyText::parse("Spirit")?)
        .await?
        .commit()
        .await?;
    Ok(actor)
}

async fn step(pool: &PgPool, actor: &Actor, event: SpiritEvent) -> Result<()> {
    let command = SpiritStep {
        target_room: actor.room.clone(),
        event,
    };
    spirits::begin_step(pool, actor, &command)
        .await?
        .commit()
        .await?;
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn retiring_room_fences_its_replacement_without_blocking_its_sibling(
    pool: PgPool,
) -> Result<()> {
    sqlx::raw_sql(include_str!("../../../substrate/schema_v1.sql"))
        .execute(&pool)
        .await?;
    docket::install(&pool).await?;
    restart::install(&pool).await?;
    origami::install(&pool).await?;
    giga::Store::new(pool.clone()).install().await?;
    insula::install(&pool).await?;
    sqlx::raw_sql(proof_receipts::INSTALL_SQL)
        .execute(&pool)
        .await?;
    sqlx::query("INSERT INTO operators(operator_key,display_name) VALUES ('reader','Reader')")
        .execute(&pool)
        .await?;
    let first = summon(&pool).await?;
    let second = summon(&pool).await?;

    // Preserve the isolated server's socket query, but target SQLx's disposable database.
    let mut url = url::Url::parse(&std::env::var("DATABASE_URL")?)?;
    url.set_path(
        pool.connect_options()
            .get_database()
            .context("missing test database")?,
    );
    let dir = tempfile::tempdir()?;
    let house = House::start(Config {
        state_dir: dir.path().to_owned(),
        secret: [17; 32],
        mode: Mode::Postgres {
            database_url: url.into(),
            nats_url: std::env::var("NATS_URL")?,
            source: RoomSource::Spirits,
            embed_client: None,
            jev_client: None,
        },
    })
    .await?;
    let old = house
        .room(&first.room)
        .await
        .context("first room missing")?;
    let sibling = house
        .room(&second.room)
        .await
        .context("second room missing")?;
    assert_eq!(
        old.backend.identity().operator.as_ref(),
        Some(&first.operator)
    );
    let busy = old.tasks.token();

    step(&pool, &first, SpiritEvent::Retire).await?;
    timeout(LIMIT, old.cancel.cancelled()).await?;
    assert_eq!(house.rooms().await, std::slice::from_ref(&second.room));
    assert!(!sibling.cancel.is_cancelled());

    step(&pool, &first, SpiritEvent::Reopen).await?;
    step(&pool, &second, SpiritEvent::Retire).await?;
    timeout(LIMIT, sibling.cancel.cancelled()).await?;
    assert!(house.room(&first.room).await.is_none());

    drop(busy);
    let reopened = timeout(LIMIT, async {
        loop {
            if let Some(room) = house.room(&first.room).await {
                break room;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await?;
    assert!(!Arc::ptr_eq(&old, &reopened));
    assert!(!reopened.cancel.is_cancelled());
    step(&pool, &first, SpiritEvent::Retire).await?;
    timeout(LIMIT, reopened.tasks.wait()).await?;
    timeout(LIMIT, sibling.tasks.wait()).await?;
    timeout(LIMIT, house.shutdown()).await?;
    Ok(())
}
