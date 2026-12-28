use anyhow::{Result, bail};
use dispatch::{HouseBackend, PgHouse, RoomIdentity};
use hearth_ids::{CommonsOrRoomKey, OperatorKey, PositiveId, RoomKey, Slug};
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
    let denied = north
        .execute(&frame("north", knock.clone())?)
        .await
        .unwrap_err();
    let queued: i64 = sqlx::query_scalar("SELECT count(*) FROM hallway_knocks")
        .fetch_one(&pool)
        .await?;
    assert_eq!(queued, 0);
    let policy =
        |allow| json!({"action":"hallway_knock_policy_set","from_room":"north","allow":allow});
    send(&south, "south", policy(true)).await?;
    let ServerResponse::HallwayKnockCreate { knock_id } =
        north.execute(&frame("north", knock.clone())?).await?
    else {
        bail!("missing knock receipt");
    };

    let inbox = json!({"action":"hallway_inbox"});
    let Reply::HallwayInbox { hallways, knocks } = send(&south, "south", inbox.clone()).await?
    else {
        bail!("missing inbox")
    };
    assert_eq!((hallways[0].joined, hallways[0].unread), (true, 1));
    assert_eq!(knocks.len(), 1);
    assert_eq!(knocks[0].knock_id, knock_id);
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
    let revoked = north.execute(&frame("north", knock)?).await.unwrap_err();
    assert_eq!(revoked.code(), denied.code());
    let queued: Vec<Uuid> = sqlx::query_scalar("SELECT knock_id FROM hallway_knocks")
        .fetch_all(&pool)
        .await?;
    assert_eq!(queued, [knock_id.into_inner()]);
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
    let mut ids: Vec<i64> = sqlx::query_scalar(
        "INSERT INTO lessons(scope,family,slug,title,body)
         SELECT 'north','coding','care-'||i,'Care','Lens' FROM generate_series(1,102) i RETURNING id",
    ).fetch_all(&pool).await?;
    ids.sort_unstable();
    sqlx::raw_sql(
        "INSERT INTO hallway_channels(hallway) VALUES ('bridge');
         INSERT INTO hallway_members(hallway,room) VALUES ('bridge','north'),('bridge','south')",
    )
    .execute(&pool)
    .await?;
    let mut sequences: Vec<i64> = sqlx::query_scalar(
        "INSERT INTO hallway_messages(hallway,from_room,request_id,body)
         SELECT 'bridge','south',gen_random_uuid(),'Lens' FROM generate_series(1,102)
         RETURNING sequence",
    )
    .fetch_all(&pool)
    .await?;
    sequences.sort_unstable();
    for (limit, offset, lesson_end, message_end, more) in [
        (None, 0, 12, 50, true),
        (Some(101), 0, 101, 101, true),
        (Some(101), 101, 102, 102, false),
        (Some(u16::MAX), 0, 102, 102, false),
    ] {
        let query =
            json!({"action":"lessons_query","family":"coding","limit":limit,"offset":offset});
        let Reply::LessonsQuery {
            lessons,
            more: next,
        } = send(&north, "north", query).await?
        else {
            bail!("missing lessons")
        };
        assert_eq!(next, more);
        assert_eq!(
            lessons.iter().map(|l| l.id.get()).collect::<Vec<_>>(),
            &ids[offset..lesson_end]
        );
        let after = sequences[..offset].last().copied().unwrap_or(0);
        let read = json!({"action":"hallway_read","hallway":"bridge","after":after,"limit":limit});
        let Reply::HallwayRead {
            messages,
            more: next,
        } = send(&north, "north", read).await?
        else {
            bail!("missing messages")
        };
        assert_eq!(next, more);
        assert_eq!(
            messages.iter().map(|m| m.sequence).collect::<Vec<_>>(),
            &sequences[offset..message_end]
        );
    }
    let selected: Vec<_> = ids.into_iter().skip(1).step_by(2).collect();
    let exact = json!({"action":"lessons_query","family":"coding","ids":selected});
    let Reply::LessonsQuery { lessons, more } = send(&north, "north", exact).await? else {
        bail!("missing exact lessons")
    };
    assert!(!more);
    assert_eq!(
        lessons.iter().map(|l| l.id.get()).collect::<Vec<_>>(),
        selected
    );
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn legacy_ids_resolve_once_before_stage_filtering_and_paging(pool: PgPool) -> Result<()> {
    setup(&pool).await?;
    let north = open(&pool, "north", "reader")?;
    sqlx::raw_sql(
        r#"INSERT INTO lessons(id,family,scope,project,slug,title,body,trigger_spec) VALUES
           (1,'project','house','demo','first','First','Old',NULL),
           (2,'project','house','demo','second','Second','Old',NULL),
           (3,'project','house','demo','live','Live','Current','{"stage":"build","tags":["stage-prove"]}'),
           (4,'project','south','demo','private','Private','Old',NULL),
           (5,'project','house','other','other','Other','Old',NULL);
           UPDATE lessons SET authority_state='superseded', superseded_by=2 WHERE id IN (1,4,5);
           UPDATE lessons SET authority_state='superseded', superseded_by=3 WHERE id=2"#,
    )
    .execute(&pool)
    .await?;

    let query = |ids: &[i64], stage: &str| json!({"action":"lessons_query","family":"project","ids":ids,"stage":stage,"limit":1});
    for (request, origins) in [
        (query(&[1], "build"), &[1_i64][..]),
        (query(&[3, 2, 1, 1, 4, 5], "prove"), &[1, 2]),
    ] {
        let Reply::LessonsQuery { lessons, more } = send(&north, "north", request).await? else {
            bail!("missing redirected lessons")
        };
        assert!(!more);
        assert_eq!(lessons.len(), 1);
        assert_eq!(lessons[0].id.get(), 3);
        assert_eq!(lessons[0].redirected_from, origins);
    }

    let wrong_stage = query(&[1], "ship");
    let Reply::LessonsQuery { lessons, .. } = send(&north, "north", wrong_stage).await? else {
        bail!("missing stage query")
    };
    assert!(lessons.is_empty());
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
    let left: Vec<(String, String)> =
        sqlx::query_as("SELECT scope,body FROM lessons ORDER BY scope")
            .fetch_all(&pool)
            .await?;
    assert_eq!(
        left,
        [
            ("house".into(), "new care".into()),
            ("north".into(), "polish both lenses".into()),
            ("south".into(), "never leak this lens".into()),
        ]
    );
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
    let trigger = serde_json::from_value(json!({"condition":["danger"]}))?;
    let mut protected = Vec::new();
    for room in ["north", "east"] {
        let scope = CommonsOrRoomKey::parse(room)?;
        let lesson = lessons::store::write(&pool, &scope, &shared).await?;
        lessons::store::set_trigger(&pool, &scope, PositiveId::parse(lesson.id)?, Some(&trigger))
            .await?;
        protected.push((lesson.id, room.to_owned(), lesson.title));
    }
    // Both rooms are inside, so only the authority check can refuse them.
    sqlx::raw_sql(
        "INSERT INTO hallway_channels VALUES ('bridge');
         INSERT INTO hallway_members VALUES ('bridge','north'),('bridge','east');
         UPDATE spirits SET status='retired', retired_at=now() WHERE room='east'",
    )
    .execute(&pool)
    .await?;

    let evaluate = json!({"action":"lessons_evaluate","session_id":"watch",
        "surfaces":[{"surface":"prose","text":"danger"}]});
    for (backend, (id, room, _)) in [&impostor, &retired].into_iter().zip(&protected) {
        let target = json!({"family":"coding","id":id,"expected_title":"Care"});
        for command in [
            json!({"action":"hallway_create","hallway":"attic","allowed_rooms":["south"]}),
            json!({"action":"hallway_join","hallway":"bridge"}),
            json!({"action":"hallway_read","hallway":"bridge"}),
            json!({"action":"hallway_inbox"}),
            json!({"action":"hallway_knock_policy_set","from_room":"south","allow":true}),
            json!({"action":"active_project"}),
            json!({"action":"set_active_project","project":null}),
            json!({"action":"lessons_query","family":"coding"}),
            evaluate.clone(),
            json!({"action":"lesson_update","target":target,"patch":{"title":"Taken"}}),
            json!({"action":"lesson_delete","family":"coding","id":id,"expected_title":"Care"}),
        ] {
            let class = refusal(backend, room, command.clone()).await?;
            assert_eq!(class, Class::Forbidden, "{room} {command}");
        }
    }

    let lessons: Vec<(i64, String, String)> =
        sqlx::query_as("SELECT id,scope,title FROM lessons ORDER BY id")
            .fetch_all(&pool)
            .await?;
    assert_eq!(lessons, protected);
    let channels: Vec<String> = sqlx::query_scalar("SELECT hallway FROM hallway_channels")
        .fetch_all(&pool)
        .await?;
    assert_eq!(channels, ["bridge"]);
    let (grants, fires): (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM hallway_knock_admission),
                (SELECT count(*) FROM lesson_trigger_events)",
    )
    .fetch_one(&pool)
    .await?;
    assert_eq!((grants, fires), (0, 0));

    let north = open(&pool, "north", "reader")?;
    let Reply::LessonsEvaluate { fired, .. } = send(&north, "north", evaluate).await? else {
        bail!("missing evaluation");
    };
    assert_eq!(fired.len(), 1);
    assert_eq!(fired[0].lesson_id.get(), protected[0].0);
    Ok(())
}
