use anyhow::{Result, bail};
use dispatch::{HouseBackend, PgHouse, RoomIdentity, VaultHouse};
use hearth::machines::{spirits::SpiritLifecycle, worker_lifecycle::InstancePhase};
use hearth_ids::{OperatorKey, RoomKey, Slug};
use protocol::{ClientEnvelope, FailureClass as Class, ServerResponse as R};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

fn frame(room: &str, command: Value) -> Result<ClientEnvelope> {
    Ok(serde_json::from_value(
        json!({"meta":{"room":room,"request_id":Uuid::new_v4()},"command":command}),
    )?)
}

fn worker(room: &str, id: Uuid, event: &str) -> Result<ClientEnvelope> {
    frame(
        room,
        json!({"type":"worker_step","instance_id":id,"event":event}),
    )
}

async fn memory(backend: &HouseBackend) -> Result<String> {
    let write = frame(
        "north",
        json!({"type":"remember_write","kind":"memory","scope":{"scope":"private"},"title":"Lighthouse","body":"lighthouse beacon lit"}),
    )?;
    let mut wrong = write.clone();
    wrong.meta.operator = Some(OperatorKey::parse("stranger")?);
    assert_eq!(
        backend.execute(&wrong).await.unwrap_err().class(),
        Class::Forbidden
    );
    wrong.meta.operator = None;
    wrong.meta.room = RoomKey::parse("south")?;
    assert_eq!(
        backend.execute(&wrong).await.unwrap_err().class(),
        Class::Forbidden
    );

    let R::RememberWrite { id } = backend.execute(&write).await? else {
        bail!("missing write receipt")
    };
    let query = frame("north", json!({"type":"recall_query","query":"lighthouse"}))?;
    let R::Recall { hits } = backend.execute(&query).await? else {
        bail!("missing recall")
    };
    assert!(hits.iter().any(|hit| hit.excerpt.contains("beacon lit")));
    let context = frame(
        "north",
        json!({"type":"prepare_context","query":"lighthouse","max_bytes":512}),
    )?;
    let R::ContextPrepared { text } = backend.execute(&context).await? else {
        bail!("missing context")
    };
    assert!(text.contains("beacon lit") && text.len() <= 512, "{text}");

    Ok(id)
}

async fn race_mode(backend: &HouseBackend) -> Result<ClientEnvelope> {
    let log = frame("north", json!({"type":"orihon_mode_set","mode":"log"}))?;
    let (left, right) = tokio::join!(backend.execute(&log), backend.execute(&log));
    let error = match (left, right) {
        (Ok(R::OrihonModeSet { .. }), Err(e)) | (Err(e), Ok(R::OrihonModeSet { .. })) => e,
        pair => bail!("expected one mode change, got {pair:?}"),
    };
    assert_eq!(error.class(), Class::IllegalTransition);

    Ok(log)
}

#[tokio::test]
async fn vault_reads_only_the_bound_archive_not_its_mode_log() -> Result<()> {
    use orihon::{Archive, Entry, FileArchive, Key};
    use protocol::commands::{
        library,
        research::{OrihonEntry, Reply},
    };
    let dir = tempfile::tempdir()?;
    let room = RoomKey::parse("north")?;
    let house = HouseBackend::Vault(VaultHouse::open(
        dir.path(),
        RoomIdentity {
            room: room.clone(),
            operator: None,
        },
    )?);
    let state = frame(
        "north",
        json!({"type":"library","action":"room_state_read"}),
    )?;
    let R::Library(library::Reply::RoomStateRead { state }) = house.execute(&state).await? else {
        bail!("missing Vault state");
    };
    assert_eq!(state.room, room);
    assert_eq!(state.operator, None);
    let read = frame(
        "north",
        json!({"type":"research","action":"orihon_read","mode":"range","start":0}),
    )?;
    house
        .execute(&frame(
            "north",
            json!({"type":"orihon_mode_set","mode":"log"}),
        )?)
        .await?;
    FileArchive::new(dir.path(), &RoomKey::parse("south")?)
        .save(&Entry::new(Key::Unit(0), "other")?)
        .await?;
    assert_eq!(
        house.execute(&read).await?,
        R::Research(Reply::OrihonRead {
            entries: vec![],
            end: 0,
            next: None
        })
    );
    FileArchive::new(dir.path(), &room)
        .save(&Entry::new(Key::Unit(0), "north page")?)
        .await?;
    let R::Research(Reply::OrihonRead {
        entries, end: 1, ..
    }) = house.execute(&read).await?
    else {
        bail!("missing page")
    };
    assert!(matches!(
        entries.as_slice(),
        [OrihonEntry::Unit { seq: 0, text, origin: None, recorded_at: Some(_) }] if text == "north page"
    ));
    Ok(())
}
#[tokio::test]
async fn vault_recovers_controls_and_refuses_remote_authority() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let open = || -> Result<HouseBackend> {
        Ok(HouseBackend::Vault(VaultHouse::open(
            dir.path(),
            RoomIdentity {
                room: RoomKey::parse("north")?,
                operator: None,
            },
        )?))
    };
    let backend = open()?;
    let id = memory(&backend).await?;
    assert!(std::fs::read_to_string(dir.path().join("north").join(id))?.contains("beacon lit"));
    assert!(
        familiar_context(&backend, "worker-alpha", Some("harbour"), 8192)
            .await?
            .is_empty()
    );
    let log = race_mode(&backend).await?;
    let instance = Uuid::new_v4();
    backend
        .execute(&worker("north", instance, "bind_session")?)
        .await?;
    drop(backend);
    let backend = open()?;
    assert_eq!(
        backend.execute(&log).await.unwrap_err().class(),
        Class::IllegalTransition
    );
    assert!(matches!(
        backend
            .execute(&worker("north", instance, "begin_work")?)
            .await?,
        R::WorkerStep {
            phase: InstancePhase::Working
        }
    ));
    assert_eq!(
        backend
            .execute(&worker("north", instance, "begin_work")?)
            .await
            .unwrap_err()
            .class(),
        Class::IllegalTransition
    );

    for command in [
        json!({"type":"hallway_post","hallway":"bridge","body":"message"}),
        json!({"type":"hallway_knock_create","target_room":"south","prompt":"open","ttl_secs":10}),
        json!({"type":"hallway_knock_step","knock_id":instance,"event":"claim"}),
        json!({"type":"docket","action":"claim","quest_id":1}),
        json!({"type":"restart","action":"request","reason":"test","capability_digest":"a".repeat(64)}),
        json!({"type":"giga_review","candidate_id":1,"event":"dismiss"}),
        json!({"type":"spell_cast_record","cast_id":instance,"spell_id":"spark","honesty":"primary","phase":"delivered","bounces":0,"target_digest":"a".repeat(64)}),
        json!({"type":"spirit_step","target_room":"north","event":"retire"}),
        json!({"type":"remember_write","kind":"memory","scope":{"scope":"private"},"title":"Other","body":"text","supersedes":1}),
    ] {
        let error = backend
            .execute(&frame("north", command)?)
            .await
            .unwrap_err();
        assert_eq!(error.class(), Class::Configuration);
    }
    Ok(())
}

fn postgres(pool: &PgPool, room: &str) -> Result<HouseBackend> {
    let identity = RoomIdentity {
        room: RoomKey::parse(room)?,
        operator: Some(OperatorKey::parse("reader")?),
    };
    Ok(HouseBackend::Postgres(PgHouse::new(
        pool.clone(),
        identity,
        Slug::parse("study")?,
        [19; 32],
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
    sqlx::raw_sql("INSERT INTO operators(operator_key,display_name) VALUES ('reader','Reader');
                   INSERT INTO spirits(room,operator_key,spirit_name) VALUES ('north','reader','North'),('south','reader','South')").execute(pool).await?;
    postgres(pool, "north")
}

async fn familiar_context(
    backend: &HouseBackend,
    name: &str,
    project: Option<&str>,
    budget: u16,
) -> Result<String> {
    let request = frame(
        "north",
        json!({
            "type":"prepare_context","query":"lighthouse","max_bytes":budget,
            "familiar":name,"project":project
        }),
    )?;
    let R::ContextPrepared { text } = backend.execute(&request).await? else {
        bail!("missing familiar context")
    };
    assert!(text.len() <= usize::from(budget));
    Ok(text)
}

#[sqlx::test(migrations = false)]
async fn familiar_context_replaces_memory_and_archive_with_scoped_lessons(
    pool: PgPool,
) -> Result<()> {
    use orihon::{Archive, Entry, Key, PgArchive};
    let north = setup(&pool).await?;
    memory(&north).await?;
    let key = RoomKey::parse("north")?;
    PgArchive::new(&pool, &key)
        .save(&Entry::new(Key::Unit(0), "lighthouse private transcript")?)
        .await?;
    sqlx::raw_sql(
        r#"INSERT INTO lessons(family,scope,slug,title,body,trigger_spec) VALUES
        ('coding','house','common','Compass','Shared rule','{"tags":["familiar-role:shared"]}'),
        ('coding','north','map','Map','Hidden rule','{"tags":["familiar-role:scout"]}'),
        ('coding','house','forge','Forge','Lighthouse lens','{"tags":["familiar-role:builder"]}'),
        ('coding','south','private','Foreign','Hidden rule','{"tags":["familiar-role:shared"]}'),
        ('coding','north','local','Untagged','Check lighthouse optics',NULL),
        ('writing','north','writing','Lighthouse','Hidden rule',NULL);
        INSERT INTO lessons(family,scope,project,slug,title,body) VALUES
        ('project','house','harbour','pier','Pier','Harbour rule'),
        ('project','north','harbour','lamp','Lighthouse','Replace lamp'),
        ('project','north','other','other','Lighthouse','Hidden rule'),
        ('project','south','harbour','private','Lighthouse','Hidden rule')"#,
    )
    .execute(&pool)
    .await?;

    for (name, project) in [
        ("worker-alpha", Some("harbour")),
        ("explore", Some("harbour")),
        ("cisma-kitten", Some("harbour")),
        ("worker-alpha", None),
    ] {
        let text = familiar_context(&north, name, project, 8192).await?;

        assert!(text.contains("Shared rule"), "{text}");
        assert!(text.contains("Check lighthouse optics"), "{text}");
        assert!(text.contains("Lighthouse lens"), "{text}");
        assert_eq!(text.contains("Harbour rule"), project.is_some(), "{text}");
        assert_eq!(
            text.matches("Replace lamp").count(),
            usize::from(project.is_some())
        );
        assert!(
            !text.contains("Hidden rule")
                && !text.contains("beacon lit")
                && !text.contains("private transcript"),
            "{text}"
        );
    }
    assert!(
        familiar_context(&north, "worker-alpha", Some("harbour"), 8)
            .await?
            .is_empty()
    );
    north
        .execute(&frame(
            "north",
            json!({"type":"library","action":"recall_policy_set","mode":"quiet"}),
        )?)
        .await?;
    assert!(
        familiar_context(&north, "worker-alpha", Some("harbour"), 8192)
            .await?
            .is_empty()
    );
    Ok(())
}

// An identical archive retry at one coordinate is idempotent. Two real turns
// with the same text must still reserve two different coordinates.
async fn simultaneous_turns(a: &HouseBackend, b: &HouseBackend) -> Result<()> {
    use protocol::commands::research::Reply;
    a.execute(&frame(
        "north",
        json!({"type":"orihon_mode_set","mode":"fold"}),
    )?)
    .await?;
    let record = || {
        frame(
            "north",
            json!({"type":"research","action":"orihon_record","text":"again"}),
        )
    };
    let (first, second) = (record()?, record()?);
    let (left, right) = tokio::try_join!(a.execute(&first), b.execute(&second))?;
    let seq = |reply| match reply {
        R::Research(Reply::OrihonRecord { seq, .. }) => Ok(seq),
        other => bail!("missing recording receipt: {other:?}"),
    };
    let mut ids = [seq(left)?, seq(right)?];
    ids.sort_unstable();
    assert_eq!(ids, [0, 1]);
    let nodes = frame(
        "north",
        json!({"type":"research","action":"orihon_read","mode":"unfold","level":1,"first":0}),
    )?;
    let R::Research(Reply::OrihonRead { end, entries, .. }) = a.execute(&nodes).await? else {
        bail!("missing root")
    };
    assert_eq!((end, entries.len()), (2, 2));
    Ok(())
}

#[tokio::test]
async fn vault_sessions_serialize_turns() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let open = || -> Result<HouseBackend> {
        Ok(HouseBackend::Vault(VaultHouse::open(
            dir.path(),
            RoomIdentity {
                room: RoomKey::parse("north")?,
                operator: None,
            },
        )?))
    };
    simultaneous_turns(&open()?, &open()?).await
}

#[sqlx::test(migrations = false)]
async fn distinct_postgres_hosts_serialize_turns(pool: PgPool) -> Result<()> {
    let a = setup(&pool).await?;
    let b = postgres(&pool, "north")?;
    simultaneous_turns(&a, &b).await
}

#[sqlx::test(migrations = false)]
async fn worker_locks_scope_and_final_retirement(pool: PgPool) -> Result<()> {
    let north = setup(&pool).await?;
    let south = postgres(&pool, "south")?;
    let id = Uuid::new_v4();
    let bind = worker("north", id, "bind_session")?;
    let (a, b) = tokio::join!(north.execute(&bind), north.execute(&bind));
    assert_ne!(a.is_ok(), b.is_ok(), "{a:?} {b:?}");
    assert_eq!(
        south
            .execute(&worker("south", id, "begin_work")?)
            .await
            .unwrap_err()
            .class(),
        Class::NotFound
    );
    north.execute(&worker("north", id, "begin_work")?).await?;
    north
        .execute(&worker("north", id, "budget_exhausted")?)
        .await?;
    assert_eq!(
        north.execute(&bind).await.unwrap_err().class(),
        Class::IllegalTransition
    );
    let states:(String,String)=sqlx::query_as("SELECT state,phase FROM worker_swarms JOIN worker_instances USING(swarm_id) WHERE instance_id=$1").bind(id).fetch_one(&pool).await?;
    assert_eq!(states, ("disposed".into(), "retired".into()));
    let edges: Vec<String> = sqlx::query_scalar(
        "SELECT event_name FROM insula_transitions WHERE subject_id=$1 ORDER BY id",
    )
    .bind(id.to_string())
    .fetch_all(&pool)
    .await?;
    assert_eq!(
        edges,
        ["bind_session", "begin_work", "budget_exhausted", "dispose"]
    );
    assert!(matches!(
        north.status().await?,
        R::Insula { transitions: 4 }
    ));
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn amendments_reach_recall_and_bounded_context(pool: PgPool) -> Result<()> {
    let backend = setup(&pool).await?;
    let id = memory(&backend).await?;
    let changes = ["Lens replaced", "灯\nnow dark\u{2028}until dawn"];
    for changed in changes {
        let amend = json!({"type":"amend_memory","target_id":id.parse::<i64>()?,"changed":changed});
        backend.execute(&frame("north", amend)?).await?;
    }
    let query = frame("north", json!({"type":"recall_query","query":"lighthouse"}))?;
    let R::Recall { hits } = backend.execute(&query).await? else {
        bail!("missing recall")
    };
    let Some(hit) = hits.iter().find(|hit| hit.id == id) else {
        bail!("missing amended memory")
    };
    assert_eq!(hit.amendments, changes);
    let context = frame(
        "north",
        json!({"type":"prepare_context","query":"lighthouse","max_bytes":512}),
    )?;
    let R::ContextPrepared { text } = backend.execute(&context).await? else {
        bail!("missing context")
    };
    assert!(text.len() <= 512);
    assert!(
        text.contains("Correction: 灯 now dark until dawn | Correction: Lens replaced"),
        "{text}"
    );
    assert!(text.contains("beacon lit"));
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn authority_is_room_bound_and_transition_receipts_survive(pool: PgPool) -> Result<()> {
    let backend = setup(&pool).await?;
    let id = memory(&backend).await?.parse::<i64>()?;
    let amend = json!({"type":"amend_memory","target_id":id,"changed":"Lens changed"});
    assert_eq!(
        postgres(&pool, "south")?
            .execute(&frame("south", amend.clone())?)
            .await
            .unwrap_err()
            .class(),
        Class::NotFound
    );
    backend.execute(&frame("north", amend)?).await?;
    backend.execute(&frame("north",json!({"type":"remember_write","kind":"memory","title":"Harbor","body":"new","scope":{"scope":"private"},"supersedes":id}))?).await?;
    backend.execute(&frame("north",json!({"type":"remember_write","kind":"lesson","family":"coding","slug":"optics","title":"Care","body":"polish lenses"}))?).await?;
    let scope: String = sqlx::query_scalar("SELECT scope FROM lessons WHERE slug='optics'")
        .fetch_one(&pool)
        .await?;
    assert_eq!(scope, "north");
    for owner in ["house", "south", "north"] {
        let request = frame(
            "north",
            json!({"type":"canon_write","owner":owner,"name":"Beacon","entity_type":"landmark","summary":"visible","scope":{"scope":"private"}}),
        )?;
        assert_eq!(backend.execute(&request).await.is_ok(), owner == "north");
    }
    race_mode(&backend).await?;
    let mode: String = sqlx::query_scalar(
        "SELECT value_json->>'mode' FROM room_settings WHERE room='north' AND key='orihon_mode'",
    )
    .fetch_one(&pool)
    .await?;
    assert_eq!(mode, "log");
    let retire = |target: &str| {
        frame(
            "north",
            json!({"type":"spirit_step","target_room":target,"event":"retire"}),
        )
    };
    assert!(backend.execute(&retire("south")?).await.is_err());
    assert!(matches!(
        backend.execute(&retire("north")?).await?,
        R::SpiritStep {
            state: SpiritLifecycle::Retired,
            ..
        }
    ));
    assert!(matches!(
        backend.status().await?,
        R::Insula { transitions: 3 }
    ));
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn database_exception_never_reaches_wire(pool: PgPool) -> Result<()> {
    let backend = setup(&pool).await?;
    sqlx::raw_sql("CREATE FUNCTION fail_write() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'SELECT classified postgres://u:never-send@db/data'; END $$;
                   CREATE TRIGGER refusal BEFORE INSERT ON memories FOR EACH ROW EXECUTE FUNCTION fail_write()")
        .execute(&pool).await?;
    let write = frame(
        "north",
        json!({"type":"remember_write","kind":"memory","scope":{"scope":"private"},"title":"Shore","body":"beacon lit"}),
    )?;
    let error = backend.execute(&write).await.unwrap_err();
    assert_eq!(error.class(), Class::Internal);
    let wire = serde_json::to_string(&error)?;
    assert!(!wire.contains("classified") && !wire.contains("never-send"));
    assert_eq!(error.hop().layer, "dispatch");
    Ok(())
}
