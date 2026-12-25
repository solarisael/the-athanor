use anyhow::{Context, Result};
use hearth::machines::hallway_knock::KnockEvent;
use hearth_ids::{NonEmptyText, RoomKey, Slug, UuidLower};
use origami::{Room, hallways::*};
use protocol::commands::hallway::{HallwayKnockCreate, HallwayKnockStep, HallwayPost};
use sqlx::PgPool;
use std::num::NonZeroU32;
use uuid::Uuid;

async fn setup(pool: &PgPool) -> Result<()> {
    sqlx::raw_sql(include_str!("../../../substrate/schema_v1.sql"))
        .execute(pool)
        .await?;
    origami::install(pool).await?;
    origami::install(pool).await?;
    sqlx::raw_sql(
        "INSERT INTO operators (operator_key, display_name) VALUES ('operator','Operator');
         INSERT INTO spirits (room, spirit_name, operator_key) VALUES
            ('sender','Sender','operator'), ('recipient','Recipient','operator'),
            ('outsider','Outsider','operator');",
    )
    .execute(pool)
    .await?;
    Ok(())
}

fn id(n: u128) -> Result<UuidLower> {
    Ok(UuidLower::parse(&Uuid::from_u128(n).to_string())?)
}

#[sqlx::test(migrations = false)]
async fn hallways_keep_ordered_thread_history_without_granting_outsiders_access(
    pool: PgPool,
) -> Result<()> {
    setup(&pool).await?;
    sqlx::raw_sql(
        "INSERT INTO hallway_channels VALUES ('shared'), ('private');
         INSERT INTO hallway_members VALUES ('shared','sender'), ('shared','recipient'),
           ('private','sender'), ('private','outsider');",
    )
    .execute(&pool)
    .await?;
    let sender = Room {
        pool: &pool,
        key: &RoomKey::parse("sender")?,
    };
    let recipient = Room {
        pool: &pool,
        key: &RoomKey::parse("recipient")?,
    };
    let outsider = Room {
        pool: &pool,
        key: &RoomKey::parse("outsider")?,
    };
    let mut command = HallwayPost {
        hallway: Slug::parse("shared")?,
        body: NonEmptyText::parse("quote '); -- remains prose")?,
        thread: Some(Slug::parse("first")?),
    };
    let first = post(&sender, id(1)?, &command).await?;
    assert_eq!(
        post(&sender, id(1)?, &command).await?.sequence,
        first.sequence
    );
    assert!(post(&outsider, id(2)?, &command).await.is_err());
    assert!(read(&outsider, &command.hallway, None, 0).await.is_err());

    command.thread = Some(Slug::parse("second")?);
    assert!(post(&sender, id(1)?, &command).await.is_err());
    let second = post(&sender, id(2)?, &command).await?;
    let page = read(&recipient, &command.hallway, None, first.sequence).await?;
    assert_eq!(
        page.iter().map(|m| m.sequence).collect::<Vec<_>>(),
        vec![second.sequence]
    );
    let page = read(
        &recipient,
        &command.hallway,
        Some(&Slug::parse("first")?),
        0,
    )
    .await?;
    assert_eq!(
        page.iter()
            .map(|m| (m.sequence, m.body.as_str()))
            .collect::<Vec<_>>(),
        vec![(first.sequence, "quote '); -- remains prose")]
    );
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn knocks_recover_unstarted_claims_without_allowing_stale_or_cross_room_settlement(
    pool: PgPool,
) -> Result<()> {
    setup(&pool).await?;
    let sender = Room {
        pool: &pool,
        key: &RoomKey::parse("sender")?,
    };
    let recipient = Room {
        pool: &pool,
        key: &RoomKey::parse("recipient")?,
    };
    let outsider = Room {
        pool: &pool,
        key: &RoomKey::parse("outsider")?,
    };
    let mut command = HallwayKnockCreate {
        target_room: recipient.key.clone(),
        prompt: NonEmptyText::parse("Can you review?")?,
        ttl_secs: NonZeroU32::new(300).context("fixture TTL")?,
    };
    let knock = id(1)?;
    assert!(create_knock(&sender, knock, &command).await.is_err());
    set_knock_admission(&recipient, sender.key, true).await?;
    assert_eq!(create_knock(&sender, knock, &command).await?, knock);
    assert_eq!(create_knock(&sender, knock, &command).await?, knock);
    command.prompt = NonEmptyText::parse("different request")?;
    assert!(create_knock(&sender, knock, &command).await.is_err());
    set_knock_admission(&recipient, sender.key, false).await?;
    assert!(claim_knock(&recipient, None).await?.is_none());
    set_knock_admission(&recipient, sender.key, true).await?;
    assert!(claim_knock(&outsider, Some(knock)).await?.is_none());

    let (left, right) = tokio::join!(
        claim_knock(&recipient, None),
        claim_knock(&recipient, Some(knock))
    );
    let first = match (left?, right?) {
        (Some(lease), None) | (None, Some(lease)) => lease,
        _ => anyhow::bail!("exactly one claimant must receive this knock"),
    };
    assert_eq!(first.prompt, "Can you review?");
    assert_eq!(first.from_room, "sender");
    sqlx::query("UPDATE hallway_knocks SET claim_until=clock_timestamp()-interval '1 second' WHERE knock_id=$1")
        .bind(knock.into_inner())
        .execute(&pool)
        .await?;
    let mut advance = HallwayKnockStep {
        knock_id: knock,
        event: KnockEvent::SettleStarted,
    };
    assert!(
        settle_knock(&recipient, first.claim_token, &advance)
            .await
            .is_err()
    );
    let recovered = claim_knock(&recipient, None)
        .await?
        .context("expired lease should redeliver")?;
    assert_eq!(recovered.knock_id, knock);
    assert_ne!(recovered.claim_token, first.claim_token);
    assert!(
        settle_knock(&recipient, first.claim_token, &advance)
            .await
            .is_err()
    );
    assert!(
        settle_knock(&outsider, recovered.claim_token, &advance)
            .await
            .is_err()
    );
    advance.event = KnockEvent::SettleCompleted;
    assert!(
        settle_knock(&recipient, recovered.claim_token, &advance)
            .await
            .is_err()
    );
    advance.event = KnockEvent::SettleStarted;
    settle_knock(&recipient, recovered.claim_token, &advance).await?;
    assert!(claim_knock(&recipient, Some(knock)).await?.is_none());
    advance.event = KnockEvent::SettleCompleted;
    settle_knock(&recipient, recovered.claim_token, &advance).await?;
    advance.event = KnockEvent::SettleFailed;
    assert!(
        settle_knock(&recipient, recovered.claim_token, &advance)
            .await
            .is_err()
    );

    let pending = create_knock(&sender, id(2)?, &command).await?;
    let started = create_knock(&sender, id(3)?, &command).await?;
    let lease = claim_knock(&recipient, Some(started))
        .await?
        .context("second knock")?;
    let mut advance = HallwayKnockStep {
        knock_id: started,
        event: KnockEvent::SettleStarted,
    };
    settle_knock(&recipient, lease.claim_token, &advance).await?;
    sqlx::query("UPDATE hallway_knocks SET created_at=now()-interval '2 seconds', expires_at=now()-interval '1 second' WHERE knock_id=ANY($1)")
        .bind(vec![pending.into_inner(),started.into_inner()])
        .execute(&pool)
        .await?;
    assert_eq!(expire_overdue(&pool).await?.len(), 2);
    advance.event = KnockEvent::SettleCompleted;
    assert!(
        settle_knock(&recipient, lease.claim_token, &advance)
            .await
            .is_err()
    );
    let states: Vec<String> =
        sqlx::query_scalar("SELECT status FROM hallway_knocks ORDER BY knock_id")
            .fetch_all(&pool)
            .await?;
    assert_eq!(states, ["completed", "expired", "failed"]);

    sqlx::query("UPDATE spirits SET status='retired', retired_at=now() WHERE room='recipient'")
        .execute(&pool)
        .await?;
    assert!(
        set_knock_admission(&recipient, outsider.key, true)
            .await
            .is_err()
    );
    assert!(create_knock(&sender, id(4)?, &command).await.is_err());
    Ok(())
}
