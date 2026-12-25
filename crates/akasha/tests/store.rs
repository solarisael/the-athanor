use akasha::{
    Actor, Error,
    canon::{self, Authority, Lookup},
    designs,
    documents::*,
    remember,
    spirits::*,
};
use hearth::machines::spirits::SpiritEvent;
use hearth_ids::*;
use protocol::commands::{
    library::{DesignDocRead, DesignDocWrite},
    memory::{AmendMemory, CanonWrite, RememberWrite},
    runtime::SpiritStep,
};
use sqlx::PgPool;

fn actor(operator: &str) -> Actor {
    Actor {
        room: RoomKey::parse("north").unwrap(),
        operator: OperatorKey::parse(operator).unwrap(),
    }
}
fn id(n: i64) -> PositiveId {
    PositiveId::parse(n).unwrap()
}
fn text<const N: usize>(s: &str) -> NonEmptyText<N> {
    NonEmptyText::parse(s).unwrap()
}
async fn setup(pool: &PgPool) -> Result<Actor, Error> {
    sqlx::raw_sql(include_str!("../../../substrate/schema_v1.sql"))
        .execute(pool)
        .await?;
    akasha::install(pool).await?;
    akasha::install(pool).await?;
    sqlx::raw_sql("INSERT INTO units(unit_key,path,label) VALUES('root','a','A'),('child','a.b','B'); INSERT INTO operators(operator_key,display_name,unit_key,elevation) VALUES ('writer','W','child',1),('reader','R','root',4)").execute(pool).await?;
    Ok(actor("writer"))
}

#[sqlx::test(migrations = false)]
async fn retirement_fences_records_and_canon_requires_a_known_reader(
    pool: PgPool,
) -> Result<(), Error> {
    let a = setup(&pool).await?;
    begin_summon(&pool, &a, &text("North"))
        .await?
        .commit()
        .await?;
    let request = CanonWrite {
        owner: CommonsOrRoomKey::Room(a.room.clone()),
        name: text("River"),
        entity_type: Slug::parse("place").unwrap(),
        summary: text("shared"),
        scope: VisibilityScope::Company {},
        supersedes: None,
    };
    let entity = id(canon::write(&pool, Authority::Room(&a), &request).await?.0);
    let slug = Slug::parse("door").unwrap();
    let design_id = id(write_design(&pool, &a, &slug, &text("Door"), &[1], None)
        .await?
        .0);
    let mut db = pool.acquire().await?;
    let memory = remember::insert(
        &mut db,
        &a,
        &text("Title"),
        &text("Body"),
        VisibilityScope::Private {},
        None,
    )
    .await?;
    drop(db);
    let change = AmendMemory {
        target_id: memory,
        changed: text("revision"),
    };

    assert_eq!(
        canon::read(&pool, &actor("reader"), Lookup::Name(&request.name), false).await?[0].id,
        entity.get()
    );
    assert!(
        canon::read(&pool, &actor("unknown"), Lookup::Name(&request.name), false)
            .await?
            .is_empty()
    );

    let mut step = SpiritStep {
        target_room: a.room.clone(),
        event: SpiritEvent::Retire,
    };
    let (_, receipt) = begin_step(&pool, &a, &step).await?.commit().await?;
    assert_eq!(receipt.unwrap().to, "retired");
    assert!(
        canon::read(&pool, &a, Lookup::Id(entity), false)
            .await?
            .is_empty()
    );
    assert!(remember::amend(&pool, &a, &change).await.is_err());
    assert!(remember::archive(&pool, &a, memory).await.is_err());
    assert!(
        canon::archive(&pool, Authority::Room(&a), entity)
            .await
            .is_err()
    );
    assert!(archive_design(&pool, &a, design_id).await.is_err());

    step.event = SpiritEvent::Reopen;
    begin_step(&pool, &a, &step).await?.commit().await?;
    assert_eq!(
        canon::read(&pool, &a, Lookup::Id(entity), false).await?[0].id,
        entity.get()
    );
    remember::amend(&pool, &a, &change).await?;
    assert_eq!(remember::archive(&pool, &a, memory).await?.to, "archived");
    assert_eq!(
        canon::archive(&pool, Authority::Room(&a), entity).await?.to,
        "archived"
    );
    archive_design(&pool, &a, design_id).await?;
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn registry_rollback_and_retirement(pool: PgPool) -> Result<(), Error> {
    let a = setup(&pool).await?;
    drop(begin_summon(&pool, &a, &text("Abandoned")).await?);
    begin_summon(&pool, &a, &text("North"))
        .await?
        .commit()
        .await?;
    let key = Slug::parse("profile").unwrap();
    let hash = append_text(&pool, &a, &key, &text("abc")).await?;
    assert_eq!(
        hash,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    append_text(&pool, &a, &key, &text("revision")).await?;
    assert_eq!(
        latest_text(&pool, &a, &key).await?.as_deref(),
        Some("revision")
    );
    assert_eq!(latest_text(&pool, &actor("reader"), &key).await?, None);
    let mut step = SpiritStep {
        target_room: a.room.clone(),
        event: SpiritEvent::Retire,
    };
    assert!(begin_step(&pool, &actor("reader"), &step).await.is_err());
    drop(begin_step(&pool, &a, &step).await?);
    assert_eq!(active_spirits(&pool).await?[0].spirit_name, "North");
    begin_step(&pool, &a, &step).await?.commit().await?;
    assert!(active_spirits(&pool).await?.is_empty());
    assert!(matches!(
        begin_step(&pool, &a, &step).await,
        Err(Error::Refused(_))
    ));
    assert!(
        append_text(&pool, &a, &key, &text("illegal"))
            .await
            .is_err()
    );
    step.event = SpiritEvent::Reopen;
    assert_eq!(
        begin_step(&pool, &a, &step).await?.commit().await?.0.status,
        "active"
    );
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn rejected_replacements_leave_no_new_authority(pool: PgPool) -> Result<(), Error> {
    let a = setup(&pool).await?;
    begin_summon(&pool, &a, &text("North"))
        .await?
        .commit()
        .await?;
    let memory = |supersedes| RememberWrite::Memory {
        room: None,
        title: text("Test"),
        body: text("word ' --"),
        scope: VisibilityScope::Private {},
        event_date: Some(CalendarDate::parse("2024-02-29").unwrap()),
        supersedes,
    };
    let mut tx = pool.begin().await?;
    assert!(
        remember::write(&mut tx, &actor("reader"), &memory(None), None)
            .await
            .is_err()
    );
    let original = id(remember::write(&mut tx, &a, &memory(None), None).await?.0);
    tx.commit().await?;
    let change = AmendMemory {
        target_id: original,
        changed: text("correction"),
    };
    assert!(
        remember::amend(&pool, &actor("reader"), &change)
            .await
            .is_err()
    );
    remember::amend(&pool, &a, &change).await?;
    let mut tx = pool.begin().await?;
    let replace = memory(Some(original));
    assert!(
        remember::write(&mut tx, &actor("reader"), &replace, None)
            .await
            .is_err()
    );
    let (new, receipt) = remember::write(&mut tx, &a, &replace, None).await?;
    assert_eq!(receipt.unwrap().subject_id, original.get().to_string());
    let new = id(new);
    assert!(remember::write(&mut tx, &a, &replace, None).await.is_err());
    tx.commit().await?;
    assert!(remember::amend(&pool, &a, &change).await.is_err());
    remember::archive(&pool, &a, new).await?;
    assert!(remember::archive(&pool, &a, new).await.is_err());
    let rows: Vec<(String, Option<i64>, String)> = sqlx::query_as(
        "SELECT authority_state,superseded_by,event_date::text FROM memories ORDER BY id",
    )
    .fetch_all(&pool)
    .await?;
    assert_eq!(
        rows,
        vec![
            ("superseded".into(), Some(new.get()), "2024-02-29".into()),
            ("archived".into(), None, "2024-02-29".into())
        ]
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT changed FROM memory_amendments")
            .fetch_all(&pool)
            .await?,
        ["correction"]
    );
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn canon_hides_private_successors(pool: PgPool) -> Result<(), Error> {
    let a = setup(&pool).await?;
    begin_summon(&pool, &a, &text("North"))
        .await?
        .commit()
        .await?;
    let b = actor("reader");
    let mut request = CanonWrite {
        owner: CommonsOrRoomKey::Room(a.room.clone()),
        name: text("River"),
        entity_type: Slug::parse("place").unwrap(),
        summary: text("old"),
        scope: VisibilityScope::Up {
            min_elevation: Elevation::parse(4).unwrap(),
        },
        supersedes: None,
    };
    assert!(
        canon::write(&pool, Authority::Commons, &request)
            .await
            .is_err()
    );
    let old = id(canon::write(&pool, Authority::Room(&a), &request).await?.0);
    assert_eq!(
        canon::read(&pool, &b, Lookup::Name(&text("river")), false).await?[0].id,
        old.get()
    );
    request.name = text("RIVER");
    assert!(
        canon::write(&pool, Authority::Room(&a), &request)
            .await
            .is_err()
    );
    request.supersedes = Some(old);
    request.scope = VisibilityScope::Private {};
    let (new, receipt) = canon::write(&pool, Authority::Room(&a), &request).await?;
    assert_eq!(receipt.unwrap().to, "superseded");
    let new = id(new);
    assert!(matches!(
        canon::archive(&pool, Authority::Room(&a), old).await,
        Err(Error::Refused(_))
    ));
    assert_eq!(
        canon::read(&pool, &b, Lookup::Id(old), false).await?[0].superseded_by,
        None
    );
    assert_eq!(
        canon::read(&pool, &a, Lookup::Id(old), false).await?[0].superseded_by,
        Some(new.get())
    );
    assert!(
        canon::read(&pool, &b, Lookup::Id(new), false)
            .await?
            .is_empty()
    );
    assert!(
        canon::archive(&pool, Authority::Room(&b), new)
            .await
            .is_err()
    );
    canon::archive(&pool, Authority::Room(&a), new).await?;
    assert!(
        canon::read(&pool, &a, Lookup::Name(&request.name), false)
            .await?
            .is_empty()
    );
    Ok(())
}

fn design_draft(name: &str, supersedes: Option<i64>) -> DesignDocWrite {
    serde_json::from_value(serde_json::json!({
        "system":"coast","doc_type":"token","name":name,"supersedes":supersedes
    }))
    .unwrap()
}

async fn assert_catalogue_closed(pool: &PgPool, caller: &Actor, held: i64) {
    const CLOSED: &str = "active spirit required";
    let request: DesignDocRead =
        serde_json::from_value(serde_json::json!({"system":"coast","include_superseded":true}))
            .unwrap();
    let read = designs::read(pool, caller, &request, 12).await;
    assert!(
        matches!(read, Err(Error::Refused(CLOSED))),
        "read: {read:?}"
    );
    let counts = designs::taxonomy(pool, caller, &request).await;
    assert!(
        matches!(counts, Err(Error::Refused(CLOSED))),
        "taxonomy: {counts:?}"
    );

    // Same identity, other identity, absent predecessor and no predecessor must look alike.
    for (name, supersedes) in [
        ("Lantern", Some(held)),
        ("Fog horn", Some(held)),
        ("Lantern", Some(held + 1000)),
        ("Lantern", None),
    ] {
        let written = designs::write(pool, caller, &design_draft(name, supersedes)).await;
        assert!(
            matches!(written, Err(Error::Refused(CLOSED))),
            "write {name} over {supersedes:?}: {written:?}"
        );
    }
}

#[sqlx::test(migrations = false)]
async fn design_catalogue_opens_only_for_the_active_operator(pool: PgPool) -> Result<(), Error> {
    let a = setup(&pool).await?;
    begin_summon(&pool, &a, &text("North"))
        .await?
        .commit()
        .await?;
    let held = designs::write(&pool, &a, &design_draft("Lantern", None))
        .await?
        .0;
    let request: DesignDocRead =
        serde_json::from_value(serde_json::json!({"system":"coast"})).unwrap();

    // The bound operator does get the distinct answers that the others must not.
    assert_eq!(designs::read(&pool, &a, &request, 12).await?[0].id, held);
    assert_eq!(designs::taxonomy(&pool, &a, &request).await?[0].1, 1);
    assert!(matches!(
        designs::write(&pool, &a, &design_draft("Fog horn", Some(held))).await,
        Err(Error::Refused("design document identity would change"))
    ));
    assert!(matches!(
        designs::write(&pool, &a, &design_draft("Lantern", Some(held + 1000))).await,
        Err(Error::Sql(sqlx::Error::RowNotFound))
    ));

    assert_catalogue_closed(&pool, &actor("reader"), held).await;
    let nowhere = Actor {
        room: RoomKey::parse("nowhere").unwrap(),
        operator: a.operator.clone(),
    };
    assert_catalogue_closed(&pool, &nowhere, held).await;

    let retire = SpiritStep {
        target_room: a.room.clone(),
        event: SpiritEvent::Retire,
    };
    begin_step(&pool, &a, &retire).await?.commit().await?;
    assert_catalogue_closed(&pool, &a, held).await;

    let rows: Vec<(i64, String)> =
        sqlx::query_as("SELECT id,authority_state FROM design_documents")
            .fetch_all(&pool)
            .await?;
    assert_eq!(rows, [(held, "active".to_owned())]);
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn designs_and_settings_are_room_bound(pool: PgPool) -> Result<(), Error> {
    let a = setup(&pool).await?;
    begin_summon(&pool, &a, &text("North"))
        .await?
        .commit()
        .await?;
    let b = actor("reader");
    let slug = Slug::parse("door").unwrap();
    let title = text("Title");
    let old = id(write_design(&pool, &a, &slug, &title, &[1], None).await?.0);
    assert!(
        write_design(&pool, &a, &slug, &title, &[2], None)
            .await
            .is_err()
    );
    let (new, receipt) = write_design(&pool, &a, &slug, &title, &[3], Some(old)).await?;
    assert_eq!(receipt.unwrap().to, "superseded");
    let new = id(new);
    assert!(
        write_design(&pool, &a, &slug, &title, &[4], Some(old))
            .await
            .is_err()
    );
    assert_eq!(
        design::<Vec<i32>>(&pool, &a, &slug).await?.unwrap().2.0,
        [3]
    );
    assert!(archive_design(&pool, &b, new).await.is_err());
    assert_eq!(archive_design(&pool, &a, new).await?.to, "archived");
    assert!(matches!(
        archive_design(&pool, &a, new).await,
        Err(Error::Refused(_))
    ));
    assert!(design::<Vec<i32>>(&pool, &a, &slug).await?.is_none());
    let room = CommonsOrRoomKey::Room(a.room.clone());
    for n in [1, 2] {
        set_setting(&pool, &a, &slug, &n).await?;
        write_spellbook(&pool, &room, &n).await?;
    }
    assert!(set_setting(&pool, &b, &slug, &3).await.is_err());
    assert_eq!(setting::<i32>(&pool, &a, &slug).await?, Some(2));
    assert_eq!(setting::<i32>(&pool, &b, &slug).await?, None);
    assert_eq!(spellbook::<i32>(&pool, &room).await?, Some(2));
    assert_eq!(
        spellbook::<i32>(&pool, &CommonsOrRoomKey::Commons).await?,
        None
    );
    Ok(())
}
