use anyhow::{Result, bail};
use dispatch::{HouseBackend, PgHouse, RoomIdentity};
use hearth_ids::{CommonsOrRoomKey, OperatorKey, RoomKey, Slug};
use protocol::{
    ClientEnvelope, Failure, FailureClass as Class, ServerResponse, commands::commons::Reply,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

fn open(pool: &PgPool, room: &str, operator: &str) -> Result<HouseBackend> {
    let identity = RoomIdentity {
        room: RoomKey::parse(room)?,
        operator: Some(OperatorKey::parse(operator)?),
    };
    Ok(HouseBackend::Postgres(PgHouse::new(
        pool.clone(),
        identity,
        Slug::parse("port")?,
        [3; 32],
    )))
}

async fn setup(pool: &PgPool) -> Result<()> {
    sqlx::raw_sql(include_str!("../../../substrate/schema_v1.sql"))
        .execute(pool)
        .await?;
    insula::install(pool).await?;
    lessons::install(pool).await?;
    origami::install(pool).await?;
    sqlx::raw_sql(
        "INSERT INTO operators(operator_key,display_name) VALUES ('reader','Reader'),('rival','Rival');
         INSERT INTO spirits(room,operator_key,spirit_name)
         VALUES ('north','reader','North'),('south','rival','South'),('east','reader','East')",
    )
    .execute(pool)
    .await?;
    Ok(())
}

fn frame(room: &str, command: Value) -> Result<ClientEnvelope> {
    Ok(serde_json::from_value(
        json!({"meta":{"room":room,"request_id":Uuid::new_v4()},"command":command}),
    )?)
}

async fn send(backend: &HouseBackend, room: &str, mut command: Value) -> Result<Reply> {
    command["type"] = "commons".into();
    match backend.execute(&frame(room, command)?).await? {
        ServerResponse::Commons(reply) => Ok(reply),
        other => bail!("unexpected reply {other:?}"),
    }
}

async fn refusal(backend: &HouseBackend, room: &str, command: Value) -> Result<Class> {
    match send(backend, room, command).await {
        Ok(reply) => bail!("expected a refusal, got {reply:?}"),
        Err(error) => Ok(error.downcast::<Failure>()?.class()),
    }
}

fn write_lesson(slug: &str, body: &str) -> Value {
    json!({"type":"remember_write","kind":"lesson","family":"coding","slug":slug,"title":"Care","body":body})
}

#[sqlx::test(migrations = false)]
async fn hallway_access_needs_an_invitation_and_reading_clears_it(pool: PgPool) -> Result<()> {
    setup(&pool).await?;
    let north = open(&pool, "north", "reader")?;
    let south = open(&pool, "south", "rival")?;
    let east = open(&pool, "east", "reader")?;
    let create = json!({"action":"hallway_create","hallway":"bridge","allowed_rooms":["south"]});
    let join = json!({"action":"hallway_join","hallway":"bridge"});
    let read = json!({"action":"hallway_read","hallway":"bridge","acknowledge":true});

    send(&north, "north", create.clone()).await?;
    send(&north, "north", create.clone()).await?;
    assert_eq!(refusal(&east, "east", create).await?, Class::Conflict);
    assert_eq!(
        refusal(&east, "east", join.clone()).await?,
        Class::Forbidden
    );
    assert_eq!(
        refusal(&south, "south", read.clone()).await?,
        Class::Forbidden
    );
    let ghost = json!({"action":"hallway_create","hallway":"attic","allowed_rooms":["ghost"]});
    assert_eq!(refusal(&north, "north", ghost).await?, Class::NotFound);
    let empty = json!({"action":"hallway_create","hallway":"attic","allowed_rooms":[]});
    assert_eq!(refusal(&north, "north", empty).await?, Class::InvalidInput);
    let leftovers: i64 =
        sqlx::query_scalar("SELECT count(*) FROM hallway_channels WHERE hallway='attic'")
            .fetch_one(&pool)
            .await?;
    assert_eq!(leftovers, 0);

    send(&south, "south", join).await?;
    let post = json!({"type":"hallway_post","hallway":"bridge","body":"tide is in"});
    north.execute(&frame("north", post)?).await?;
    let knock =
        json!({"type":"hallway_knock_create","target_room":"south","prompt":"open","ttl_secs":60});
    assert!(
        north
            .execute(&frame("north", knock.clone())?)
            .await
            .is_err()
    );
    let policy =
        |allow| json!({"action":"hallway_knock_policy_set","from_room":"north","allow":allow});
    send(&south, "south", policy(true)).await?;
    north.execute(&frame("north", knock.clone())?).await?;

    let inbox = json!({"action":"hallway_inbox"});
    let Reply::HallwayInbox { hallways, knocks } = send(&south, "south", inbox.clone()).await?
    else {
        bail!("missing inbox")
    };
    assert_eq!((hallways[0].joined, hallways[0].unread), (true, 1));
    assert_eq!(knocks[0].from_room.as_str(), "north");

    let mut history = read.clone();
    history["after"] = 0.into();
    assert_eq!(
        refusal(&south, "south", history).await?,
        Class::InvalidInput
    );
    let Reply::HallwayRead { messages, more } = send(&south, "south", read.clone()).await? else {
        bail!("missing page")
    };
    assert_eq!((messages[0].body.as_str(), more), ("tide is in", false));
    let Reply::HallwayRead { messages, .. } = send(&south, "south", read).await? else {
        bail!("missing page")
    };
    assert!(messages.is_empty());

    send(&south, "south", policy(false)).await?;
    assert!(north.execute(&frame("north", knock)?).await.is_err());
    let Reply::HallwayInbox { hallways, knocks } = send(&south, "south", inbox).await? else {
        bail!("missing inbox")
    };
    assert_eq!((hallways[0].unread, knocks.len()), (0, 0));
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn manual_pages_keep_lookahead_and_exact_ids(pool: PgPool) -> Result<()> {
    setup(&pool).await?;
    let north = open(&pool, "north", "reader")?;
    let ids: Vec<i64> = sqlx::query_scalar(
        "INSERT INTO lessons(scope,family,slug,title,body)
         SELECT 'north','coding','care-'||i,'Care','Lens' FROM generate_series(1,102) i RETURNING id",
    ).fetch_all(&pool).await?;
    sqlx::raw_sql(
        "INSERT INTO hallway_channels(hallway) VALUES ('bridge');
         INSERT INTO hallway_members(hallway,room) VALUES ('bridge','north'),('bridge','south');
         INSERT INTO hallway_messages(hallway,from_room,request_id,body)
         SELECT 'bridge','south',gen_random_uuid(),'Lens' FROM generate_series(1,102)",
    )
    .execute(&pool)
    .await?;
    for (limit, count, more) in [
        (None, 12, true),
        (Some(101), 101, true),
        (Some(u16::MAX), 102, false),
    ] {
        let query = json!({"action":"lessons_query","family":"coding","limit":limit});
        let Reply::LessonsQuery {
            lessons,
            more: next,
        } = send(&north, "north", query).await?
        else {
            bail!("missing lessons")
        };
        assert_eq!((lessons.len(), next), (count, more));
        let read = json!({"action":"hallway_read","hallway":"bridge","after":0,"limit":limit});
        let Reply::HallwayRead {
            messages,
            more: next,
        } = send(&north, "north", read).await?
        else {
            bail!("missing messages")
        };
        assert_eq!((messages.len(), next), (limit.map_or(50, |_| count), more));
    }
    let exact = json!({"action":"lessons_query","family":"coding","ids":ids});
    let Reply::LessonsQuery { lessons, more } = send(&north, "north", exact).await? else {
        bail!("missing exact lessons")
    };
    assert_eq!((lessons.len(), more), (ids.len(), false));
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn rooms_edit_commons_lessons_but_delete_only_their_own(pool: PgPool) -> Result<()> {
    setup(&pool).await?;
    let north = open(&pool, "north", "reader")?;
    let south = open(&pool, "south", "rival")?;
    let shared = serde_json::from_value(
        json!({"family":"coding","slug":"shared","title":"Care","body":"trim every lantern"}),
    )?;
    let shared = lessons::store::write(&pool, &CommonsOrRoomKey::Commons, &shared).await?;
    north
        .execute(&frame("north", write_lesson("own", "polish the lens"))?)
        .await?;
    south
        .execute(&frame(
            "south",
            write_lesson("own", "never leak this lens"),
        )?)
        .await?;

    let query = json!({"action":"lessons_query","family":"coding"});
    let Reply::LessonsQuery { lessons, more } = send(&north, "north", query).await? else {
        bail!("missing lessons")
    };
    assert!(!more);
    assert_eq!(
        lessons.iter().map(|l| l.body.as_str()).collect::<Vec<_>>(),
        ["trim every lantern", "polish the lens"]
    );
    let own = lessons[1].id.get();
    let project = json!({"action":"lessons_query","family":"project"});
    assert_eq!(
        refusal(&north, "north", project).await?,
        Class::InvalidInput
    );

    let target = |id: i64, title: &str| json!({"family":"coding","id":id,"expected_title":title});
    let update = |target: Value, patch: Value| json!({"action":"lesson_update","target":target,"patch":patch});
    let delete = |id: i64, title: &str| json!({"action":"lesson_delete","family":"coding","id":id,"expected_title":title});
    let body = json!({"body":"polish both lenses"});
    for (backend, room, id, title) in [
        (&north, "north", shared.id, "Stale"),
        (&south, "south", own, "Care"),
        (&north, "north", own, "Stale"),
    ] {
        let edit = update(target(id, title), body.clone());
        assert_eq!(refusal(backend, room, edit).await?, Class::NotFound);
        assert_eq!(
            refusal(backend, room, delete(id, title)).await?,
            Class::NotFound
        );
    }
    let shared_target = target(shared.id, "Care");
    let arm = update(
        shared_target.clone(),
        json!({"trigger":{"condition":["lens"]}}),
    );
    let Reply::LessonUpdate { lesson } = send(&north, "north", arm).await? else {
        bail!("missing armed commons lesson");
    };
    assert_eq!(lesson.scope, CommonsOrRoomKey::Commons);
    assert!(lesson.trigger.is_some());
    let disarm = update(shared_target, json!({"body":"new care","trigger":{}}));
    let Reply::LessonUpdate { lesson } = send(&south, "south", disarm).await? else {
        bail!("missing disarmed commons lesson");
    };
    assert_eq!(lesson.id.get(), shared.id);
    assert_eq!(lesson.body, "new care");
    assert!(lesson.trigger.is_none());
    assert_eq!(
        refusal(&north, "north", delete(shared.id, "Care")).await?,
        Class::NotFound
    );

    for patch in [json!({}), json!({"trigger":{"condition":["["]}})] {
        let edit = update(target(own, "Care"), patch);
        assert_eq!(refusal(&north, "north", edit).await?, Class::InvalidInput);
    }

    let Reply::LessonUpdate { lesson } =
        send(&north, "north", update(target(own, "Care"), body)).await?
    else {
        bail!("missing lesson")
    };
    assert_eq!(
        (lesson.id.get(), lesson.body.as_str()),
        (own, "polish both lenses")
    );

    sqlx::query(
        "INSERT INTO lesson_trigger_events
             (lesson_id,room,session_id,surface,pattern_kind,matched_pattern,urgency)
         VALUES ($1,'north','watch','prose','regex','lens','remind')",
    )
    .bind(own)
    .execute(&pool)
    .await?;
    assert_eq!(
        refusal(&north, "north", delete(own, "Care")).await?,
        Class::PreconditionFailed
    );

    north
        .execute(&frame("north", write_lesson("spare", "coil the rope"))?)
        .await?;
    let spare: i64 = sqlx::query_scalar("SELECT id FROM lessons WHERE slug='spare'")
        .fetch_one(&pool)
        .await?;
    send(&north, "north", delete(spare, "Care")).await?;
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM lessons")
        .fetch_one(&pool)
        .await?;
    assert_eq!(left, 3);
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn every_action_refuses_a_wrong_operator_and_a_retired_room(pool: PgPool) -> Result<()> {
    setup(&pool).await?;
    let impostor = open(&pool, "north", "rival")?;
    let retired = open(&pool, "east", "reader")?;
    let shared = serde_json::from_value(
        json!({"family":"coding","slug":"own","title":"Care","body":"coil the rope"}),
    )?;
    for room in ["north", "east"] {
        let scope = CommonsOrRoomKey::parse(room)?;
        lessons::store::write(&pool, &scope, &shared).await?;
    }
    // Both rooms are inside, so only the authority check can refuse them.
    sqlx::raw_sql(
        "INSERT INTO hallway_channels VALUES ('bridge');
         INSERT INTO hallway_members VALUES ('bridge','north'),('bridge','east');
         UPDATE spirits SET status='retired', retired_at=now() WHERE room='east'",
    )
    .execute(&pool)
    .await?;

    for (backend, room) in [(&impostor, "north"), (&retired, "east")] {
        let id: i64 = sqlx::query_scalar("SELECT id FROM lessons WHERE scope=$1")
            .bind(room)
            .fetch_one(&pool)
            .await?;
        let target = json!({"family":"coding","id":id,"expected_title":"Care"});
        for command in [
            json!({"action":"hallway_create","hallway":"attic","allowed_rooms":["south"]}),
            json!({"action":"hallway_join","hallway":"bridge"}),
            json!({"action":"hallway_read","hallway":"bridge"}),
            json!({"action":"hallway_inbox"}),
            json!({"action":"hallway_knock_policy_set","from_room":"south","allow":true}),
            json!({"action":"lessons_query","family":"coding"}),
            json!({"action":"lessons_evaluate","session_id":"watch","surfaces":[{"surface":"prose","text":"danger"}]}),
            json!({"action":"lesson_update","target":target,"patch":{"title":"Taken"}}),
            json!({"action":"lesson_delete","family":"coding","id":id,"expected_title":"Care"}),
        ] {
            let class = refusal(backend, room, command.clone()).await?;
            assert_eq!(class, Class::Forbidden, "{room} {command}");
        }
    }

    let untouched: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM lessons WHERE title='Care')
              + (SELECT count(*) FROM hallway_channels)
              + (SELECT count(*) FROM hallway_knock_admission)",
    )
    .fetch_one(&pool)
    .await?;
    assert_eq!(untouched, 3);
    Ok(())
}
