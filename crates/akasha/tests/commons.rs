use akasha::{
    Actor, Error,
    recall::{RankingProfile, search},
    remember, spirits,
};
use hearth::machines::spirits::SpiritEvent;
use hearth_ids::*;
use protocol::commands::{
    memory::{AmendMemory, RecallQuery, RememberWrite},
    runtime::SpiritStep,
};
use sqlx::PgPool;
use std::time::Duration;

fn actor(room: &str, operator: &str) -> Actor {
    Actor {
        room: RoomKey::parse(room).unwrap(),
        operator: OperatorKey::parse(operator).unwrap(),
    }
}

fn note(title: &str, room: Option<&str>, scope: VisibilityScope) -> RememberWrite {
    RememberWrite::Memory {
        room: room.map(|room| CommonsOrRoomKey::parse(room).unwrap()),
        title: NonEmptyText::parse(title).unwrap(),
        body: NonEmptyText::parse("lantern").unwrap(),
        scope,
        event_date: None,
        supersedes: None,
    }
}

fn replacing(old: i64, room: Option<&str>) -> RememberWrite {
    let mut request = note("replacement", room, VisibilityScope::Company {});

    if let RememberWrite::Memory { supersedes, .. } = &mut request {
        *supersedes = Some(PositiveId::parse(old).unwrap());
    }

    request
}

async fn write(pool: &PgPool, actor: &Actor, request: &RememberWrite) -> Result<i64, Error> {
    let mut tx = pool.begin().await?;
    let (id, _) = remember::write(&mut tx, actor, request, None).await?;
    tx.commit().await?;
    Ok(id)
}

async fn titles(pool: &PgPool, actor: &Actor) -> Result<Vec<String>, Error> {
    Ok(
        sqlx::query_scalar("SELECT title FROM akasha_recallable($1,$2) ORDER BY title")
            .bind(actor.room.as_str())
            .bind(actor.operator.as_str())
            .fetch_all(pool)
            .await?,
    )
}

async fn setup(pool: &PgPool) -> Result<(Actor, Actor), Error> {
    sqlx::raw_sql(include_str!("../../../substrate/schema_v1.sql"))
        .execute(pool)
        .await?;
    akasha::install(pool).await?;
    akasha::install(pool).await?;
    sqlx::raw_sql(
        "INSERT INTO operators(operator_key,display_name) VALUES ('ann','Ann'),('bea','Bea');
         INSERT INTO spirits(room,spirit_name,operator_key)
         VALUES ('north','North','ann'),('south','South','bea')",
    )
    .execute(pool)
    .await?;
    Ok((actor("north", "ann"), actor("south", "bea")))
}

/// The importer's shape: a retired alias room with unowned company memories.
async fn import_legacy(pool: &PgPool) -> Result<(), Error> {
    sqlx::raw_sql(
        "INSERT INTO spirits(room,spirit_name,operator_key) VALUES ('legacy-house-1','House','bea');
         UPDATE spirits SET status='retired',retired_at=now() WHERE room='legacy-house-1';
         INSERT INTO akasha_commons_rooms(room) VALUES ('legacy-house-1');
         INSERT INTO memories(room,operator_key,scope,kind,title,body) VALUES
            ('legacy-house-1',NULL,'company','memory','imported','lantern'),
            ('legacy-house-1',NULL,'company','paper-boat','boat','lantern')",
    )
    .execute(pool)
    .await?;
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn active_rooms_share_the_commons_and_nothing_else(pool: PgPool) -> Result<(), Error> {
    let (north, south) = setup(&pool).await?;
    import_legacy(&pool).await?;
    let company = VisibilityScope::Company {};

    write(&pool, &north, &note("north own", Some("north"), company)).await?;
    write(&pool, &south, &note("south own", None, company)).await?;
    let shared = write(&pool, &north, &note("shared", Some("house"), company)).await?;
    let private = note("ann only", Some("house"), VisibilityScope::Private {});
    write(&pool, &north, &private).await?;

    assert_eq!(
        titles(&pool, &north).await?,
        ["ann only", "imported", "north own", "shared"]
    );
    assert_eq!(
        titles(&pool, &south).await?,
        ["imported", "shared", "south own"]
    );
    let query = RecallQuery {
        query: NonEmptyText::parse("lantern").unwrap(),
        include_neighbors: false,
        limit: None,
    };
    let recalled = search(&pool, &south, &query, RankingProfile::Flat).await?;
    assert_eq!(recalled.memories.len(), 3);

    let stored: (String, String, String) =
        sqlx::query_as("SELECT room,operator_key,scope FROM memories WHERE id=$1")
            .bind(shared)
            .fetch_one(&pool)
            .await?;
    assert_eq!(
        stored,
        ("house-commons".into(), "ann".into(), "company".into())
    );

    // A caller cannot name another room, nor the commons by its stored name.
    for room in ["south", "house-commons", "legacy-house-1"] {
        let request = note("stray", Some(room), company);
        assert!(matches!(
            write(&pool, &north, &request).await,
            Err(Error::Refused(_))
        ));
    }

    sqlx::query("UPDATE spirits SET status='retired',retired_at=now() WHERE room='south'")
        .execute(&pool)
        .await?;
    assert!(titles(&pool, &south).await?.is_empty());
    assert!(titles(&pool, &actor("nowhere", "ann")).await?.is_empty());
    assert!(
        write(&pool, &south, &note("late", Some("house"), company))
            .await
            .is_err()
    );
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn amendments_require_an_active_room_and_matching_commons_author(
    pool: PgPool,
) -> Result<(), Error> {
    let (north, south) = setup(&pool).await?;
    import_legacy(&pool).await?;
    sqlx::query("INSERT INTO spirits(room,spirit_name,operator_key) VALUES ('east','East','ann')")
        .execute(&pool)
        .await?;
    let east = actor("east", "ann");
    let company = VisibilityScope::Company {};
    let change = |id| AmendMemory {
        target_id: PositiveId::parse(id).unwrap(),
        changed: NonEmptyText::parse("corrected").unwrap(),
    };
    let up = VisibilityScope::Up {
        min_elevation: Elevation::parse(4).unwrap(),
    };
    let mut expected = Vec::new();
    for scope in [VisibilityScope::Private {}, up, company] {
        let local = write(&pool, &north, &note("local", None, scope)).await?;
        let shared = write(&pool, &north, &note("shared", Some("house"), scope)).await?;
        for caller in [&north, &east] {
            let amendment = remember::amend(&pool, caller, &change(shared)).await?;
            expected.push((amendment, shared, "corrected".to_owned()));
        }
        for (caller, id) in [(&east, local), (&south, shared)] {
            assert!(matches!(
                remember::amend(&pool, caller, &change(id)).await,
                Err(Error::Sql(sqlx::Error::RowNotFound))
            ));
        }
    }

    let imported = sqlx::query_scalar("SELECT id FROM memories WHERE title='imported'")
        .fetch_one(&pool)
        .await?;
    let shared = write(&pool, &north, &note("prior", Some("house"), company)).await?;
    sqlx::query("UPDATE spirits SET status='retired',retired_at=now() WHERE room='north'")
        .execute(&pool)
        .await?;
    for (caller, id) in [(&north, shared), (&east, imported)] {
        assert!(matches!(
            remember::amend(&pool, caller, &change(id)).await,
            Err(Error::Sql(sqlx::Error::RowNotFound))
        ));
    }
    write(&pool, &east, &replacing(shared, Some("house"))).await?;
    assert!(matches!(
        remember::amend(&pool, &east, &change(shared)).await,
        Err(Error::Sql(sqlx::Error::RowNotFound))
    ));
    let rows: Vec<(i64, i64, String)> =
        sqlx::query_as("SELECT id,memory_id,changed FROM memory_amendments ORDER BY id")
            .fetch_all(&pool)
            .await?;
    assert_eq!(rows, expected);
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn even_the_author_cannot_amend_boats_or_archived_notes(pool: PgPool) -> Result<(), Error> {
    let (north, _) = setup(&pool).await?;
    for target in [None, Some("house")] {
        let note = note("old", target, VisibilityScope::Private {});
        let archived = write(&pool, &north, &note).await?;
        let boat = sqlx::query_scalar(
            "INSERT INTO memories(room,operator_key,kind,title,body)
             SELECT room,operator_key,'paper-boat','handoff','lantern' FROM memories WHERE id=$1
             RETURNING id",
        )
        .bind(archived)
        .fetch_one(&pool)
        .await?;
        sqlx::query("UPDATE memories SET authority_state='archived',archived_at=now() WHERE id=$1")
            .bind(archived)
            .execute(&pool)
            .await?;
        for id in [boat, archived] {
            let change = AmendMemory {
                target_id: PositiveId::parse(id).unwrap(),
                changed: NonEmptyText::parse("denied").unwrap(),
            };
            assert!(matches!(
                remember::amend(&pool, &north, &change).await,
                Err(Error::Sql(sqlx::Error::RowNotFound))
            ));
        }
    }
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn only_the_author_replaces_a_commons_memory(pool: PgPool) -> Result<(), Error> {
    let (north, south) = setup(&pool).await?;
    import_legacy(&pool).await?;
    let company = VisibilityScope::Company {};
    let own = write(&pool, &north, &note("own", None, company)).await?;
    let shared = write(&pool, &north, &note("shared", Some("house"), company)).await?;
    let imported: i64 = sqlx::query_scalar("SELECT id FROM memories WHERE title='imported'")
        .fetch_one(&pool)
        .await?;

    // Rejected replacements share one transaction, which still commits.
    let mut tx = pool.begin().await?;
    for (caller, old, room) in [
        (&south, shared, Some("house")),
        (&north, imported, Some("house")),
        (&north, own, Some("house")),
        (&north, shared, None),
    ] {
        assert!(
            remember::write(&mut tx, caller, &replacing(old, room), None)
                .await
                .is_err()
        );
    }
    tx.commit().await?;
    assert_eq!(titles(&pool, &north).await?, ["imported", "own", "shared"]);

    let replacement = replacing(shared, Some("house"));
    let mut tx = pool.begin().await?;
    let (new, receipt) = remember::write(&mut tx, &north, &replacement, None).await?;
    tx.commit().await?;
    assert_eq!(receipt.unwrap().subject_id, shared.to_string());
    assert_eq!(
        sqlx::query_scalar::<_, Option<i64>>("SELECT superseded_by FROM memories WHERE id=$1")
            .bind(shared)
            .fetch_one(&pool)
            .await?,
        Some(new)
    );
    assert_eq!(titles(&pool, &south).await?, ["imported", "replacement"]);
    assert!(write(&pool, &north, &replacement).await.is_err());
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn first_writers_race_past_taken_names_to_one_commons(pool: PgPool) -> Result<(), Error> {
    let (north, south) = setup(&pool).await?;
    sqlx::raw_sql(
        "INSERT INTO operators(operator_key,display_name) VALUES ('system:house-commons','Taken');
         INSERT INTO spirits(room,spirit_name,operator_key) VALUES ('house-commons','Real','ann')",
    )
    .execute(&pool)
    .await?;
    let company = VisibilityScope::Company {};
    let real = actor("house-commons", "ann");
    write(&pool, &real, &note("real room", None, company)).await?;

    // Hold the first creation open until the second writer is queued behind it.
    let mut tx = pool.begin().await?;
    let first = note("first", Some("house"), company);
    remember::write(&mut tx, &north, &first, None).await?;
    let second = note("second", Some("house"), company);
    let release = async {
        loop {
            let waiting: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT FROM pg_locks WHERE locktype='advisory' AND NOT granted
                 AND database=(SELECT oid FROM pg_database WHERE datname=current_database()))",
            )
            .fetch_one(&pool)
            .await?;

            if waiting {
                break;
            }

            tokio::time::sleep(Duration::from_millis(5)).await;
        }

        tx.commit().await?;
        Ok::<_, Error>(())
    };
    let race = async { tokio::join!(write(&pool, &south, &second), release) };
    let (written, released) = tokio::time::timeout(Duration::from_secs(10), race)
        .await
        .expect("the second writer must queue, then finish");
    written?;
    released?;

    let commons: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT room,operator_key,status FROM akasha_commons_rooms JOIN spirits USING(room)",
    )
    .fetch_all(&pool)
    .await?;
    assert_eq!(
        commons,
        [(
            "house-commons-2".into(),
            "system:house-commons-2".into(),
            "retired".into()
        )]
    );
    assert_eq!(titles(&pool, &south).await?, ["first", "second"]);
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn no_commons_room_can_be_embodied(pool: PgPool) -> Result<(), Error> {
    let (north, _) = setup(&pool).await?;
    import_legacy(&pool).await?;
    let request = note("shared", Some("house"), VisibilityScope::Company {});

    // An abandoned first write leaves no half-made commons behind.
    let mut tx = pool.begin().await?;
    remember::write(&mut tx, &north, &request, None).await?;
    tx.rollback().await?;
    let created: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT FROM spirits WHERE room='house-commons')")
            .fetch_one(&pool)
            .await?;
    assert!(!created);
    write(&pool, &north, &request).await?;

    let keeper: String =
        sqlx::query_scalar("SELECT operator_key FROM spirits WHERE room='house-commons'")
            .fetch_one(&pool)
            .await?;
    assert!(OperatorKey::parse(keeper).is_err());

    // The imported alias has a real operator, so only the guard keeps it closed.
    let alias = actor("legacy-house-1", "bea");
    assert!(spirits::profile(&pool, &alias).await.is_err());
    let reopen = SpiritStep {
        target_room: alias.room.clone(),
        event: SpiritEvent::Reopen,
    };
    assert!(spirits::begin_step(&pool, &alias, &reopen).await.is_err());

    for attempt in [
        "UPDATE spirits SET status='active',retired_at=NULL WHERE room='house-commons'",
        "UPDATE spirits SET room='open',status='active',retired_at=NULL WHERE room='house-commons'",
        "DELETE FROM akasha_commons_rooms",
        "TRUNCATE akasha_commons_rooms",
        "UPDATE akasha_commons_rooms SET writable=false WHERE writable",
        "INSERT INTO akasha_commons_rooms(room) VALUES ('north')",
    ] {
        let error = sqlx::query(attempt).execute(&pool).await.unwrap_err();
        let code = error.as_database_error().and_then(|error| error.code());
        assert_eq!(code.as_deref(), Some("P0001"), "{attempt}: {error}");
    }
    let active: Vec<String> = spirits::active_spirits(&pool)
        .await?
        .into_iter()
        .map(|spirit| spirit.room)
        .collect();
    assert_eq!(active, ["north", "south"]);
    Ok(())
}
