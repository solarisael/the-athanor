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
        reply_to: None,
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
        reply_to: None,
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

#[path = "hallways/knocks.rs"]
mod knocks;
#[path = "hallways/receipts.rs"]
mod receipts;
