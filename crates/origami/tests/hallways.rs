use anyhow::{Context, Result};
use hearth::machines::hallway_knock::KnockEvent;
use hearth_ids::{NonEmptyText, RoomKey, Slug, UuidLower};
use origami::{
    Room,
    channels::{self, create, inbox, join, read, set_knock_admission},
    hallways::*,
};
use protocol::commands::{
    commons::{HallwayCreate, HallwayRead},
    hallway::{HallwayKnockCreate, HallwayKnockStep, HallwayPost},
};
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

fn unread(hallway: &Slug) -> HallwayRead {
    HallwayRead {
        hallway: hallway.clone(),
        thread: None,
        after: None,
        limit: None,
        acknowledge: false,
    }
}

#[sqlx::test(migrations = false)]
async fn invitations_admit_once_and_threads_are_acknowledged_apart(pool: PgPool) -> Result<()> {
    setup(&pool).await?;
    let keys = [RoomKey::parse("sender")?, RoomKey::parse("recipient")?];
    let [sender, recipient] = [&keys[0], &keys[1]].map(|key| Room { pool: &pool, key });
    let outsider = Room {
        pool: &pool,
        key: &RoomKey::parse("outsider")?,
    };
    let bridge = HallwayCreate {
        hallway: Slug::parse("bridge")?,
        allowed_rooms: keys.to_vec(),
    };
    create(&sender, &bridge).await?;
    create(&sender, &bridge).await?;
    assert!(matches!(
        create(&recipient, &bridge).await,
        Err(channels::Error::NameTaken)
    ));

    let mut other = HallwayCreate {
        hallway: bridge.hallway.clone(),
        allowed_rooms: vec![outsider.key.clone()],
    };
    assert!(matches!(
        create(&sender, &other).await,
        Err(channels::Error::NameTaken)
    ));

    let mut message = HallwayPost {
        hallway: bridge.hallway.clone(),
        body: NonEmptyText::parse("hello")?,
        thread: Some(Slug::parse("first")?),
    };
    assert!(denied(read(&recipient, &unread(&message.hallway)).await));
    assert!(post(&recipient, id(9)?, &message).await.is_err());
    assert!(!inbox(&recipient).await?[0].joined);
    join(&recipient, &message.hallway).await?;
    join(&recipient, &message.hallway).await?;

    let first = post(&sender, id(1)?, &message).await?;
    message.thread = None;
    let loose = post(&sender, id(2)?, &message).await?;
    message.thread = Some(Slug::parse("first")?);
    let last = post(&sender, id(3)?, &message).await?;
    assert_eq!(inbox(&recipient).await?[0].unread, 3);
    assert_eq!(inbox(&sender).await?[0].unread, 0);

    // An active room's invitation to another hallway doesn't open the bridge.
    other.hallway = Slug::parse("attic")?;
    create(&sender, &other).await?;
    join(&outsider, &other.hallway).await?;
    assert!(denied(join(&outsider, &bridge.hallway).await));
    assert!(denied(read(&outsider, &unread(&bridge.hallway)).await));
    let doors = inbox(&outsider).await?;
    assert!(
        matches!(doors.as_slice(), [door] if door.joined && door.hallway == other.hallway.as_str())
    );

    // The first thread now ends past the loose message, which must stay unread.
    let mut request = unread(&message.hallway);
    request.thread = Some(NonEmptyText::parse("first")?);
    request.acknowledge = true;
    let page = read(&recipient, &request).await?;
    assert_eq!(
        page.messages.iter().map(|m| m.sequence).collect::<Vec<_>>(),
        [first.sequence, last.sequence]
    );
    let rest = read(&recipient, &unread(&message.hallway)).await?;
    assert_eq!(
        rest.messages.iter().map(|m| m.sequence).collect::<Vec<_>>(),
        [loose.sequence]
    );
    let summary = &inbox(&recipient).await?[0];
    assert_eq!(
        (summary.unread, summary.latest_sequence),
        (1, Some(last.sequence))
    );
    Ok(())
}

#[test]
fn storage_errors_display_without_driver_text() {
    let secret = "postgresql://owner:hunter2@db/house SELECT body FROM memories";
    let error = channels::Error::Storage(sqlx::Error::Protocol(secret.into()));

    let message = error.to_string();
    assert!(!message.trim().is_empty());
    for private in ["postgresql://", "hunter2", "SELECT", "memories"] {
        assert!(!message.contains(private), "{message}");
    }
}

fn denied<T>(outcome: Result<T, channels::Error>) -> bool {
    matches!(outcome, Err(channels::Error::AccessDenied))
}

#[sqlx::test(migrations = false)]
async fn only_active_spirits_open_join_or_list_hallways(pool: PgPool) -> Result<()> {
    setup(&pool).await?;
    let keys = [
        RoomKey::parse("sender")?,
        RoomKey::parse("recipient")?,
        RoomKey::parse("ghost")?,
    ];
    let [sender, recipient, ghost] =
        [&keys[0], &keys[1], &keys[2]].map(|key| Room { pool: &pool, key });

    let bridge = HallwayCreate {
        hallway: Slug::parse("bridge")?,
        allowed_rooms: vec![recipient.key.clone()],
    };
    let attic = HallwayCreate {
        hallway: Slug::parse("attic")?,
        allowed_rooms: vec![sender.key.clone()],
    };
    create(&sender, &bridge).await?;

    sqlx::query("UPDATE spirits SET status='retired', retired_at=now() WHERE room='recipient'")
        .execute(&pool)
        .await?;

    // The retired room still holds its invitation; the ghost was never a room.
    for room in [&recipient, &ghost] {
        assert!(denied(create(room, &attic).await), "{}", room.key.as_str());
        assert!(
            denied(join(room, &bridge.hallway).await),
            "{}",
            room.key.as_str()
        );
        assert!(denied(inbox(room).await), "{}", room.key.as_str());
    }

    let doors: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM hallway_channels), (SELECT count(*) FROM hallway_members)",
    )
    .fetch_one(&pool)
    .await?;
    assert_eq!(doors, (1, 1));

    // Reactivation restores the standing invitation.
    sqlx::query("UPDATE spirits SET status='active', retired_at=NULL WHERE room='recipient'")
        .execute(&pool)
        .await?;
    join(&recipient, &bridge.hallway).await?;
    assert!(inbox(&recipient).await?[0].joined);

    // A member's exact create retry and repeat join are refused after retirement too.
    sqlx::query("UPDATE spirits SET status='retired', retired_at=now()")
        .execute(&pool)
        .await?;
    assert!(denied(create(&sender, &bridge).await));
    assert!(denied(join(&recipient, &bridge.hallway).await));
    Ok(())
}

/// Commit the recipient's retirement only once `request` is waiting on it.
async fn refused_by_concurrent_retirement<T>(
    pool: &PgPool,
    request: impl Future<Output = Result<T, channels::Error>>,
) -> Result<bool> {
    let mut retirement = pool.begin().await?;
    sqlx::query("UPDATE spirits SET status='retired', retired_at=now() WHERE room='recipient'")
        .execute(&mut *retirement)
        .await?;

    let retire = async {
        let mut waited = false;
        for _ in 0..500 {
            waited = sqlx::query_scalar(
                "SELECT EXISTS (SELECT FROM pg_stat_activity
                 WHERE datname=current_database() AND wait_event_type='Lock')",
            )
            .fetch_one(pool)
            .await?;
            if waited {
                break;
            }
            sqlx::query("SELECT pg_sleep(0.01)").execute(pool).await?;
        }
        retirement.commit().await?;
        anyhow::Ok(waited)
    };
    let (outcome, waited) = tokio::join!(request, retire);

    sqlx::query("UPDATE spirits SET status='active', retired_at=NULL WHERE room='recipient'")
        .execute(pool)
        .await?;
    Ok(waited? && denied(outcome))
}

#[sqlx::test(migrations = false)]
async fn hallway_doors_wait_for_a_concurrent_retirement(pool: PgPool) -> Result<()> {
    setup(&pool).await?;
    let keys = [RoomKey::parse("sender")?, RoomKey::parse("recipient")?];
    let [sender, recipient] = [&keys[0], &keys[1]].map(|key| Room { pool: &pool, key });
    let bridge = HallwayCreate {
        hallway: Slug::parse("bridge")?,
        allowed_rooms: vec![recipient.key.clone()],
    };
    let attic = HallwayCreate {
        hallway: Slug::parse("attic")?,
        allowed_rooms: vec![sender.key.clone()],
    };
    create(&sender, &bridge).await?;

    assert!(refused_by_concurrent_retirement(&pool, create(&recipient, &attic)).await?);
    assert!(refused_by_concurrent_retirement(&pool, join(&recipient, &bridge.hallway)).await?);
    assert!(refused_by_concurrent_retirement(&pool, inbox(&recipient)).await?);
    Ok(())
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
    assert!(read(&outsider, &unread(&command.hallway)).await.is_err());

    let mut changed = command.clone();
    changed.body = NonEmptyText::parse("replacement")?;
    assert!(post(&sender, id(1)?, &changed).await.is_err());
    changed = command.clone();
    changed.hallway = Slug::parse("private")?;
    assert!(post(&sender, id(1)?, &changed).await.is_err());
    assert!(
        read(&outsider, &unread(&changed.hallway))
            .await?
            .messages
            .is_empty()
    );

    for mutation in [
        "UPDATE hallway_messages SET body='replacement'",
        "DELETE FROM hallway_messages",
        "TRUNCATE hallway_messages",
    ] {
        assert!(
            sqlx::query(mutation).execute(&pool).await.is_err(),
            "{mutation}"
        );
    }

    command.thread = Some(Slug::parse("second")?);
    assert!(post(&sender, id(1)?, &command).await.is_err());
    let second = post(&sender, id(2)?, &command).await?;
    let mut request = unread(&command.hallway);
    request.after = Some(first.sequence.try_into()?);
    let page = read(&recipient, &request).await?;
    assert_eq!(
        page.messages.iter().map(|m| m.sequence).collect::<Vec<_>>(),
        vec![second.sequence]
    );
    request.after = Some(0);
    request.thread = Some(NonEmptyText::parse("first")?);
    let page = read(&recipient, &request).await?;
    assert_eq!(
        page.messages
            .iter()
            .map(|m| (m.sequence, m.body.as_str()))
            .collect::<Vec<_>>(),
        vec![(first.sequence, "quote '); -- remains prose")]
    );
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn revocation_blocks_replay_and_start_but_not_finishing_an_open_turn(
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
    let mut command = HallwayKnockCreate {
        target_room: recipient.key.clone(),
        prompt: NonEmptyText::parse("Review this change")?,
        ttl_secs: NonZeroU32::new(300).context("fixture TTL")?,
    };
    set_knock_admission(&recipient, sender.key, true).await?;
    let knock_id = create_knock(&sender, id(1)?, &command, &mut Vec::new()).await?;
    let lease = claim_knock(&recipient, Some(knock_id), &mut Vec::new())
        .await?
        .context("claim")?;
    let mut step = HallwayKnockStep {
        knock_id,
        event: KnockEvent::SettleStarted,
    };

    set_knock_admission(&recipient, sender.key, false).await?;
    let replay = create_knock(&sender, knock_id, &command, &mut Vec::new()).await;
    let start = settle_knock(&recipient, lease.claim_token, &step, &mut Vec::new()).await;
    assert_eq!((replay.is_ok(), start.is_ok()), (false, false));

    set_knock_admission(&recipient, sender.key, true).await?;
    assert_eq!(
        create_knock(&sender, knock_id, &command, &mut Vec::new()).await?,
        knock_id
    );
    command.ttl_secs = NonZeroU32::new(301).context("changed TTL")?;
    assert!(
        create_knock(&sender, knock_id, &command, &mut Vec::new())
            .await
            .is_err()
    );

    sqlx::query("UPDATE spirits SET status='retired', retired_at=now() WHERE room='sender'")
        .execute(&pool)
        .await?;
    assert!(
        settle_knock(&recipient, lease.claim_token, &step, &mut Vec::new())
            .await
            .is_err()
    );
    sqlx::query("UPDATE spirits SET status='active', retired_at=NULL WHERE room='sender'")
        .execute(&pool)
        .await?;
    settle_knock(&recipient, lease.claim_token, &step, &mut Vec::new()).await?;
    assert!(
        settle_knock(&recipient, lease.claim_token, &step, &mut Vec::new())
            .await
            .is_err()
    );

    set_knock_admission(&recipient, sender.key, false).await?;
    step.event = KnockEvent::SettleCompleted;
    settle_knock(&recipient, lease.claim_token, &step, &mut Vec::new()).await?;
    assert!(
        settle_knock(&recipient, lease.claim_token, &step, &mut Vec::new())
            .await
            .is_err()
    );
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn a_refused_request_still_sweeps_every_overdue_knock(pool: PgPool) -> Result<()> {
    setup(&pool).await?;
    sqlx::query(
        "INSERT INTO hallway_knocks (knock_id,from_room,to_room,prompt,created_at,expires_at)
         SELECT gen_random_uuid(),'sender','recipient','late',now()-interval '2 minutes',
                now()-interval '1 minute' FROM generate_series(1,101)",
    )
    .execute(&pool)
    .await?;

    let outsider = Room {
        pool: &pool,
        key: &RoomKey::parse("outsider")?,
    };
    let command = HallwayKnockCreate {
        target_room: RoomKey::parse("recipient")?,
        prompt: NonEmptyText::parse("not admitted")?,
        ttl_secs: NonZeroU32::new(60).context("fixture TTL")?,
    };
    let mut swept = Vec::new();
    assert!(
        create_knock(&outsider, id(2)?, &command, &mut swept)
            .await
            .is_err()
    );
    assert_eq!(swept.len(), 101);
    assert!(swept.iter().all(|edge| edge.to == "expired"));
    let expired: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM hallway_knocks WHERE status='expired' AND claim_token IS NULL",
    )
    .fetch_one(&pool)
    .await?;
    assert_eq!(expired, 101);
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
    assert!(
        create_knock(&sender, knock, &command, &mut Vec::new())
            .await
            .is_err()
    );
    set_knock_admission(&recipient, sender.key, true).await?;
    assert_eq!(
        create_knock(&sender, knock, &command, &mut Vec::new()).await?,
        knock
    );
    assert_eq!(
        create_knock(&sender, knock, &command, &mut Vec::new()).await?,
        knock
    );
    command.prompt = NonEmptyText::parse("different request")?;
    assert!(
        create_knock(&sender, knock, &command, &mut Vec::new())
            .await
            .is_err()
    );
    set_knock_admission(&recipient, sender.key, false).await?;
    assert!(
        claim_knock(&recipient, None, &mut Vec::new())
            .await?
            .is_none()
    );
    set_knock_admission(&recipient, sender.key, true).await?;
    assert!(
        claim_knock(&outsider, Some(knock), &mut Vec::new())
            .await?
            .is_none()
    );

    let mut a = Vec::new();
    let mut b = Vec::new();
    let (left, right) = tokio::join!(
        claim_knock(&recipient, None, &mut a),
        claim_knock(&recipient, Some(knock), &mut b)
    );
    let first = match (left?, right?) {
        (Some(lease), None) | (None, Some(lease)) => lease,
        _ => anyhow::bail!("exactly one claimant must receive this knock"),
    };
    assert_eq!(first.prompt, "Can you review?");
    assert_eq!(first.from_room, "sender");

    for mutation in [
        "UPDATE hallway_knocks SET prompt='replacement'",
        "UPDATE hallway_knocks SET expires_at=expires_at+interval '1 minute'",
        "UPDATE hallway_knocks SET claim_token=gen_random_uuid()",
        "UPDATE hallway_knocks SET claim_until=claim_until+interval '1 minute'",
        "UPDATE hallway_knocks SET claim_token=NULL",
        "UPDATE hallway_knocks SET claim_until=NULL",
        "UPDATE hallway_knocks SET claim_until=clock_timestamp()-interval '1 second'",
    ] {
        assert!(
            sqlx::query(mutation).execute(&pool).await.is_err(),
            "{mutation}"
        );
    }

    let completed = HallwayKnockStep {
        knock_id: knock,
        event: KnockEvent::SettleFailed,
    };
    settle_knock(&recipient, first.claim_token, &completed, &mut Vec::new()).await?;
    let knock = id(5)?;
    sqlx::query("INSERT INTO hallway_knocks(knock_id,from_room,to_room,prompt,created_at,expires_at)
        VALUES($1,'sender','recipient','expired lease',now()-interval '1 minute',now()+interval '1 minute')")
        .bind(knock.into_inner()).execute(&pool).await?;
    sqlx::query("UPDATE hallway_knocks SET status='claimed',claim_token=$2,claim_until=now()-interval '1 second' WHERE knock_id=$1")
        .bind(knock.into_inner()).bind(first.claim_token.into_inner()).execute(&pool).await?;
    let mut advance = HallwayKnockStep {
        knock_id: knock,
        event: KnockEvent::SettleStarted,
    };
    assert!(
        settle_knock(&recipient, first.claim_token, &advance, &mut Vec::new())
            .await
            .is_err()
    );
    let recovered = claim_knock(&recipient, None, &mut Vec::new())
        .await?
        .context("expired lease should redeliver")?;
    assert_eq!(recovered.knock_id, knock);
    assert_ne!(recovered.claim_token, first.claim_token);
    assert!(
        settle_knock(&recipient, first.claim_token, &advance, &mut Vec::new())
            .await
            .is_err()
    );
    assert!(
        settle_knock(&outsider, recovered.claim_token, &advance, &mut Vec::new())
            .await
            .is_err()
    );
    advance.event = KnockEvent::SettleCompleted;
    assert!(
        settle_knock(&recipient, recovered.claim_token, &advance, &mut Vec::new())
            .await
            .is_err()
    );
    advance.event = KnockEvent::SettleStarted;
    settle_knock(&recipient, recovered.claim_token, &advance, &mut Vec::new()).await?;
    assert!(
        claim_knock(&recipient, Some(knock), &mut Vec::new())
            .await?
            .is_none()
    );
    advance.event = KnockEvent::SettleCompleted;
    settle_knock(&recipient, recovered.claim_token, &advance, &mut Vec::new()).await?;
    advance.event = KnockEvent::SettleFailed;
    assert!(
        settle_knock(&recipient, recovered.claim_token, &advance, &mut Vec::new())
            .await
            .is_err()
    );

    command.ttl_secs = NonZeroU32::new(1).context("short exchange")?;
    create_knock(&sender, id(2)?, &command, &mut Vec::new()).await?;
    let started = create_knock(&sender, id(3)?, &command, &mut Vec::new()).await?;
    let lease = claim_knock(&recipient, Some(started), &mut Vec::new())
        .await?
        .context("second knock")?;
    let mut advance = HallwayKnockStep {
        knock_id: started,
        event: KnockEvent::SettleStarted,
    };
    settle_knock(&recipient, lease.claim_token, &advance, &mut Vec::new()).await?;
    sqlx::query("SELECT pg_sleep_until(expires_at) FROM hallway_knocks WHERE knock_id=$1")
        .bind(started.into_inner())
        .execute(&pool)
        .await?;
    assert_eq!(expire_overdue(&pool).await?.len(), 2);
    advance.event = KnockEvent::SettleCompleted;
    assert!(
        settle_knock(&recipient, lease.claim_token, &advance, &mut Vec::new())
            .await
            .is_err()
    );
    let states: Vec<String> =
        sqlx::query_scalar("SELECT status FROM hallway_knocks ORDER BY knock_id")
            .fetch_all(&pool)
            .await?;
    assert_eq!(states, ["failed", "expired", "failed", "completed"]);

    sqlx::query("UPDATE spirits SET status='retired', retired_at=now() WHERE room='recipient'")
        .execute(&pool)
        .await?;
    assert!(
        set_knock_admission(&recipient, outsider.key, true)
            .await
            .is_err()
    );
    assert!(
        create_knock(&sender, id(4)?, &command, &mut Vec::new())
            .await
            .is_err()
    );
    Ok(())
}
