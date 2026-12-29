use anyhow::{Context, Result, bail};
use dispatch::{HouseBackend, PgHouse, RoomIdentity};
use hearth_ids::{OperatorKey, RoomKey, Slug};
use protocol::{
    ClientEnvelope, FailureClass, ServerResponse,
    commands::continuity::{AnamnesisKind, Command, Reply},
};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

#[path = "continuity/cabinet_budget.rs"]
mod cabinet_budget;

async fn setup(pool: &PgPool) -> Result<()> {
    sqlx::raw_sql(include_str!("../../../substrate/schema_v1.sql"))
        .execute(pool)
        .await?;
    akasha::install(pool).await?;
    insula::install(pool).await?;
    origami::install(pool).await?;
    anamnesis::install(pool).await?;
    memory_threads::install(pool).await?;
    sqlx::raw_sql(
        "INSERT INTO operators(operator_key,display_name) VALUES ('reader','Reader'),('other','Other');
         INSERT INTO spirits(room,spirit_name,operator_key) VALUES ('north','North','reader'),('south','South','reader');",
    )
    .execute(pool)
    .await?;
    Ok(())
}

fn open(pool: &PgPool, room: &str, operator: &str) -> Result<HouseBackend> {
    let identity = RoomIdentity {
        room: RoomKey::parse(room)?,
        operator: Some(OperatorKey::parse(operator)?),
    };
    Ok(HouseBackend::Postgres(PgHouse::new(
        pool.clone(),
        identity,
        Slug::parse("study")?,
        [23; 32],
    )))
}

fn frame(room: &str, mut command: Value) -> Result<ClientEnvelope> {
    command["type"] = json!("continuity");
    Ok(serde_json::from_value(json!({
        "meta": {"room": room, "request_id": Uuid::new_v4()},
        "command": command,
    }))?)
}

async fn ask(house: &HouseBackend, command: Value) -> Result<Reply> {
    let room = house.identity().room.clone();
    match house.execute(&frame(room.as_str(), command)?).await? {
        ServerResponse::Continuity(reply) => Ok(reply),
        other => bail!("wrong reply family: {other:?}"),
    }
}

async fn refusal(house: &HouseBackend, command: Value) -> Result<FailureClass> {
    let room = house.identity().room.clone();
    match house.execute(&frame(room.as_str(), command)?).await {
        Err(failure) => Ok(failure.class()),
        Ok(reply) => bail!("expected a refusal, got {reply:?}"),
    }
}

async fn memory(pool: &PgPool, room: &str, title: &str, day: &str) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "INSERT INTO memories(room,operator_key,title,body,event_date)
         VALUES ($1,'reader',$2,'body',$3::text::date) RETURNING id",
    )
    .bind(room)
    .bind(title)
    .bind(day)
    .fetch_one(pool)
    .await?)
}

fn rep(number: u32, account: &str) -> Value {
    json!({"number": number, "occurred_on": "2026-02-03", "how_it_went": account,
        "portal_pull": "late light", "lighter": "a walk"})
}

fn cycle(title: &str, verify_note: Option<&str>) -> Value {
    json!({"action": "anamnesis_write", "operation": "add", "title": title, "kind": "cycle",
        "fidelity": "raw_material", "activation": if verify_note.is_some() { "wake" } else { "fork" },
        "ramp": "the harbour goes quiet", "counsel": "name the tide", "verify_note": verify_note,
        "tags": ["harbour"], "canon": ["Beacon"], "seed_rep": rep(1, "first tide")})
}

#[sqlx::test(migrations = false)]
async fn boats_carry_one_letter_and_the_memories_after_it(pool: PgPool) -> Result<()> {
    setup(&pool).await?;
    let north = open(&pool, "north", "reader")?;
    let south = open(&pool, "south", "reader")?;

    let empty = ask(&north, json!({"action": "wake"})).await?;
    assert!(matches!(empty, Reply::Wake { boat: None, .. }), "{empty:?}");

    memory(&pool, "north", "Before", "2026-01-01").await?;
    let cast = json!({"action": "sleep", "body": "the lamp is trimmed"});
    let first = ask(&north, cast.clone()).await?;
    assert_eq!(first, ask(&north, cast).await?);
    let Reply::Sleep { memory_id, .. } = first else {
        bail!("missing boat receipt");
    };
    memory(&pool, "north", "After", "2026-01-02").await?;

    let Reply::Wake {
        boat,
        unboated,
        unboated_truncated,
        recent,
    } = ask(&north, json!({"action": "wake"})).await?
    else {
        bail!("missing wake");
    };
    let boat = boat.context("missing boat")?;
    assert_eq!(boat.id, memory_id);
    assert_eq!(boat.body, "the lamp is trimmed");
    assert_eq!(boat.operator, Some(OperatorKey::parse("reader")?));
    assert_eq!(
        unboated
            .iter()
            .map(|m| m.title.as_str())
            .collect::<Vec<_>>(),
        ["After"]
    );
    assert!(!unboated_truncated);
    // The room never switched Orihon on.
    assert_eq!(recent, []);

    let other = ask(&south, json!({"action": "wake"})).await?;
    assert!(matches!(other, Reply::Wake { boat: None, .. }), "{other:?}");

    // 40,000 characters pass the wire type and still overflow the byte hold.
    let heavy = json!({"action": "sleep", "body": "é".repeat(40_000)});
    assert_eq!(refusal(&north, heavy).await?, FailureClass::InvalidInput);
    Ok(())
}

async fn reassign(pool: &PgPool, room: &str, operator: &str) -> Result<()> {
    sqlx::query("UPDATE spirits SET operator_key=$2 WHERE room=$1")
        .bind(room)
        .bind(operator)
        .execute(pool)
        .await?;
    Ok(())
}

async fn wake_summary(house: &HouseBackend) -> Result<(Option<String>, Vec<String>)> {
    let Reply::Wake { boat, unboated, .. } = ask(house, json!({"action": "wake"})).await? else {
        bail!("missing wake");
    };
    let titles = unboated.into_iter().map(|memory| memory.title).collect();
    Ok((boat.map(|boat| boat.body), titles))
}

#[sqlx::test(migrations = false)]
async fn a_reassigned_room_keeps_each_operators_wake_private(pool: PgPool) -> Result<()> {
    setup(&pool).await?;
    sqlx::query("INSERT INTO operators(operator_key,display_name) VALUES ('rival','Rival')")
        .execute(&pool)
        .await?;
    let reader = open(&pool, "north", "reader")?;
    let rival = open(&pool, "north", "rival")?;

    sqlx::query("INSERT INTO memories(room,title,body) VALUES ('north','Unowned','body')")
        .execute(&pool)
        .await?;
    ask(
        &reader,
        json!({"action": "sleep", "body": "reader's letter"}),
    )
    .await?;
    memory(&pool, "north", "Reader's memory", "2026-01-02").await?;

    reassign(&pool, "north", "rival").await?;
    // The hidden boat must not swallow the older memory the rival may read.
    assert_eq!(
        wake_summary(&rival).await?,
        (None, vec!["Unowned".to_owned()])
    );
    ask(&rival, json!({"action": "sleep", "body": "rival's letter"})).await?;
    assert_eq!(
        wake_summary(&rival).await?,
        (Some("rival's letter".to_owned()), vec![])
    );

    // The rival's newer boat neither replaces the reader's letter nor moves its cutoff.
    reassign(&pool, "north", "reader").await?;
    assert_eq!(
        wake_summary(&reader).await?,
        (
            Some("reader's letter".to_owned()),
            vec!["Reader's memory".to_owned()]
        )
    );
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn an_imported_boat_opens_for_any_holder_while_private_wakes_stay_shut(
    pool: PgPool,
) -> Result<()> {
    setup(&pool).await?;
    let reader = open(&pool, "north", "reader")?;
    let rival = open(&pool, "north", "other")?;
    let letter = "a letter from the old House";
    memory(&pool, "north", "Before", "2026-01-01").await?;
    sqlx::query(
        "WITH boat AS (
            INSERT INTO memories(room,scope,kind,title,body)
            VALUES ('north','company','paper-boat','legacy boat',$1) RETURNING id
        ), crane AS (
            INSERT INTO crane_outbox(room,lane,record_id,digest)
            SELECT 'north','boat.ready',id,encode(sha256(convert_to($1,'UTF8')),'hex') FROM boat
            RETURNING record_id,outbox_id
        ) INSERT INTO paper_boats(memory_id,outbox_id,source_path)
          SELECT record_id,outbox_id,$2 FROM crane",
    )
    .bind(letter)
    .bind(origami::boats::source_identity("north", None, letter))
    .execute(&pool)
    .await?;
    sqlx::query("INSERT INTO memories(room,title,body) VALUES ('north','Unowned','body')")
        .execute(&pool)
        .await?;

    // Recall reaches the commons, but its newer memories are not this room's tail.
    sqlx::raw_sql(
        "INSERT INTO spirits(room,spirit_name,operator_key) VALUES ('annex','Annex','reader');
         UPDATE spirits SET status='retired',retired_at=now() WHERE room='annex';
         INSERT INTO akasha_commons_rooms(room) VALUES ('annex');
         INSERT INTO memories(room,scope,title,body) VALUES ('annex','company','Commons','body');",
    )
    .execute(&pool)
    .await?;
    let recalled: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM akasha_recallable('north','reader') WHERE title='Commons')",
    )
    .fetch_one(&pool)
    .await?;
    assert!(recalled);
    assert_eq!(
        wake_summary(&reader).await?,
        (Some(letter.to_owned()), vec!["Unowned".to_owned()])
    );

    ask(
        &reader,
        json!({"action": "sleep", "body": "reader's letter"}),
    )
    .await?;
    memory(&pool, "north", "Reader's memory", "2026-01-02").await?;
    reassign(&pool, "north", "other").await?;
    assert_eq!(
        wake_summary(&rival).await?,
        (Some(letter.to_owned()), vec!["Unowned".to_owned()])
    );
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn cabinet_round_trips_drawers_and_repetitions(pool: PgPool) -> Result<()> {
    setup(&pool).await?;
    let north = open(&pool, "north", "reader")?;
    let south = open(&pool, "south", "reader")?;

    let Reply::AnamnesisWrite {
        drawer_id,
        rep_number,
        ..
    } = ask(&north, cycle("Low tide", Some("check the chart"))).await?
    else {
        bail!("missing drawer receipt");
    };
    assert_eq!(rep_number.map(u32::from), Some(1));

    let append = json!({"action": "anamnesis_write", "operation": "append_rep",
        "title": "Low tide", "rep": rep(2, "second tide"), "source_paths": ["log/tide.md"]});
    let Reply::AnamnesisWrite {
        drawer_id: appended,
        rep_number,
        ..
    } = ask(&north, append).await?
    else {
        bail!("missing repetition receipt");
    };
    assert_eq!((appended, rep_number.map(u32::from)), (drawer_id, Some(2)));

    for read in [
        json!({"action": "anamnesis_read", "mode": "wake"}),
        json!({"action": "anamnesis_read", "mode": "consult", "query": "harbour", "limit": 3}),
    ] {
        let Reply::AnamnesisRead {
            entries,
            unverifiable,
            ..
        } = ask(&north, read.clone()).await?
        else {
            bail!("missing counsel");
        };
        let [drawer] = entries.as_slice() else {
            bail!("expected one drawer, got {entries:?}");
        };
        assert_eq!(drawer.id, drawer_id);
        assert_eq!(drawer.owner.as_str(), "north");
        assert_eq!(drawer.kind, AnamnesisKind::Cycle);
        assert_eq!(drawer.canon, ["Beacon"]);
        assert_eq!(drawer.counsel.as_deref(), Some("name the tide"));
        assert_eq!(
            drawer
                .reps
                .iter()
                .map(|r| (r.number.get(), r.how_it_went.as_str()))
                .collect::<Vec<_>>(),
            [(1, "first tide"), (2, "second tide")]
        );
        assert_eq!(drawer.reps[1].source_path.as_deref(), Some("log/tide.md"));
        assert!(unverifiable.is_empty());

        let Reply::AnamnesisRead { entries, .. } = ask(&south, read).await? else {
            bail!("missing southern counsel");
        };
        assert!(entries.is_empty(), "{entries:?}");
    }

    let blank = json!({"action": "anamnesis_read", "mode": "consult"});
    assert_eq!(refusal(&north, blank).await?, FailureClass::InvalidInput);
    let mut unseeded = cycle("No seed", None);
    unseeded["seed_rep"] = Value::Null;
    assert_eq!(refusal(&north, unseeded).await?, FailureClass::InvalidInput);
    let lost = json!({"action": "anamnesis_write", "operation": "append_rep",
        "title": "No such tide", "rep": rep(1, "tide"), "source_paths": []});
    assert_eq!(refusal(&north, lost).await?, FailureClass::NotFound);
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn threads_link_by_date_and_close_over_a_removed_memory(pool: PgPool) -> Result<()> {
    setup(&pool).await?;
    let north = open(&pool, "north", "reader")?;
    let one = memory(&pool, "north", "One", "2026-01-01").await?;
    let two = memory(&pool, "north", "Two", "2026-01-02").await?;
    let three = memory(&pool, "north", "Three", "2026-01-03").await?;
    let foreign = memory(&pool, "south", "Foreign", "2026-01-02").await?;
    let join = |ids: &[i64]| json!({"action": "thread_memories", "thread": "harbour / lamp", "memory_ids": ids});

    // One unreadable ID refuses the whole call.
    assert_eq!(
        refusal(&north, join(&[one, foreign])).await?,
        FailureClass::NotFound
    );
    assert_eq!(
        refusal(&north, join(&[])).await?,
        FailureClass::InvalidInput
    );

    let Reply::ThreadMemories { memories, .. } = ask(&north, join(&[one, two, three])).await?
    else {
        bail!("missing thread receipt");
    };
    assert_eq!(
        memories
            .iter()
            .map(|m| (m.id.get(), m.already_member, m.linked_after.map(i64::from)))
            .collect::<Vec<_>>(),
        [
            (one, false, None),
            (two, false, Some(one)),
            (three, false, Some(two))
        ]
    );
    let Reply::ThreadMemories { memories, .. } = ask(&north, join(&[one])).await? else {
        bail!("missing repeat receipt");
    };
    assert!(memories[0].already_member);

    for include in [false, true] {
        let request: ClientEnvelope = serde_json::from_value(json!({
            "meta": {"room":"north", "request_id":Uuid::new_v4()},
            "command":{"type":"recall_query", "query":"Two", "include_neighbors":include}
        }))?;
        let ServerResponse::Recall { hits } = north.execute(&request).await? else {
            bail!("missing recall reply");
        };
        let middle = hits
            .iter()
            .find(|hit| hit.title == "Two")
            .context("missing linked hit")?;
        let adjacent: Vec<_> = middle
            .neighbors
            .iter()
            .map(|n| n.neighbor_id.get())
            .collect();
        assert_eq!(
            adjacent,
            if include {
                vec![one, three]
            } else {
                Vec::new()
            }
        );
    }

    let remove = json!({"action": "unthread_memories", "thread": "harbour / lamp",
        "reason": "joined by mistake", "memory_ids": [two]});
    for was_member in [true, false] {
        let Reply::UnthreadMemories {
            reason, memories, ..
        } = ask(&north, remove.clone()).await?
        else {
            bail!("missing unthread receipt");
        };
        assert_eq!(reason, "joined by mistake");
        assert_eq!(memories[0].was_member, was_member);
        assert_eq!(
            memories[0].relinked_to.map(i64::from),
            was_member.then_some(one)
        );
        assert_eq!(
            memories[0]
                .relinked_successors
                .iter()
                .map(|id| id.get())
                .collect::<Vec<_>>(),
            if was_member { vec![three] } else { vec![] }
        );
    }
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn every_door_refuses_wrong_operator_and_retired_room(pool: PgPool) -> Result<()> {
    setup(&pool).await?;
    let north = open(&pool, "north", "reader")?;
    let stranger = open(&pool, "north", "other")?;
    let id = memory(&pool, "north", "One", "2026-01-01").await?;
    ask(&north, cycle("Low tide", Some("check the chart"))).await?;
    ask(
        &north,
        json!({"action": "thread_memories", "thread": "lamp", "memory_ids": [id]}),
    )
    .await?;

    let doors = [
        json!({"action": "anamnesis_read", "mode": "wake"}),
        cycle("High tide", Some("check the chart")),
        json!({"action": "anamnesis_write", "operation": "append_rep", "title": "Low tide",
            "rep": rep(2, "second tide"), "source_paths": ["log/tide.md"]}),
        json!({"action": "thread_memories", "thread": "other", "memory_ids": [id]}),
        json!({"action": "unthread_memories", "thread": "lamp", "reason": "mistake", "memory_ids": [id]}),
        json!({"action": "wake"}),
        json!({"action": "sleep", "body": "the lamp is trimmed"}),
    ];
    for door in &doors {
        assert_eq!(
            refusal(&stranger, door.clone()).await?,
            FailureClass::Forbidden,
            "{door}"
        );
    }

    sqlx::query("UPDATE spirits SET status='retired', retired_at=now() WHERE room='north'")
        .execute(&pool)
        .await?;
    for door in &doors {
        assert_eq!(
            refusal(&north, door.clone()).await?,
            FailureClass::Forbidden,
            "{door}"
        );
    }

    let boats: i64 = sqlx::query_scalar("SELECT count(*) FROM paper_boats")
        .fetch_one(&pool)
        .await?;
    assert_eq!(boats, 0);
    Ok(())
}

#[test]
fn unknown_fields_never_cross_a_continuity_door() -> Result<()> {
    for command in [
        json!({"action": "wake", "room": "south"}),
        json!({"action": "sleep", "body": "text", "backup": true}),
        json!({"action": "anamnesis_write", "operation": "append_rep", "title": "Low tide",
            "rep": rep(1, "tide"), "source_paths": [], "room": "house"}),
    ] {
        assert!(
            serde_json::from_value::<Command>(command.clone()).is_err(),
            "{command}"
        );
    }
    Ok(())
}
