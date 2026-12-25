use akasha::Actor;
use anamnesis::{Error, Notes, Shelf, install, read, write};
use hearth_ids::{CalendarDate, CommonsOrRoomKey, NonEmptyText, OperatorKey, RoomKey};
use presence::anamnesis::{
    Activation, Drawer, Fidelity, Kind, Read, ReadMode, Repetition, Write, WritePlan,
};
use sqlx::PgPool;
use std::num::NonZeroU32;

fn actor(room: &str, operator: &str) -> Actor {
    Actor {
        room: RoomKey::parse(room).unwrap(),
        operator: OperatorKey::parse(operator).unwrap(),
    }
}

fn owned(actor: &Actor) -> CommonsOrRoomKey {
    CommonsOrRoomKey::Room(actor.room.clone())
}

fn rep(number: u32, day: Option<&str>, how: &str) -> Repetition {
    Repetition {
        number: NonZeroU32::new(number).unwrap(),
        occurred_on: day.map(|day| CalendarDate::parse(day).unwrap()),
        how_it_went: NonEmptyText::parse(how).unwrap(),
        portal_pull: NonEmptyText::parse("the charcoal demon").unwrap(),
        lighter: NonEmptyText::parse("asleep in ten").unwrap(),
    }
}

fn pillar(ramp: &str) -> Write<'_> {
    Write::Add(Drawer {
        kind: Kind::Pillar,
        activation: Activation::Wake,
        fidelity: Fidelity::RawMaterial,
        ramp,
        verify_note: None,
        seed: None,
        allow_empty_cycle: false,
    })
}

fn cycle(seed: &Repetition) -> Write<'_> {
    Write::Add(Drawer {
        kind: Kind::Cycle,
        activation: Activation::Wake,
        fidelity: Fidelity::Record,
        ramp: "The black sea at 4am.",
        verify_note: Some("Only if it is 4am."),
        seed: Some(seed),
        allow_empty_cycle: false,
    })
}

fn plan<'a>(owner: &'a CommonsOrRoomKey, title: &'a str, operation: Write<'a>) -> WritePlan<'a> {
    WritePlan {
        owner,
        title,
        source_paths: &[],
        operation,
    }
}

async fn wake(pool: &PgPool, actor: &Actor) -> Result<Shelf, Error> {
    read(
        pool,
        actor,
        &Read::new(&actor.room, ReadMode::Wake, None, 10).unwrap(),
    )
    .await
}

async fn consult(pool: &PgPool, actor: &Actor, query: &str) -> Vec<String> {
    let request = Read::new(&actor.room, ReadMode::Consult, Some(query), 10).unwrap();
    titles(&read(pool, actor, &request).await.unwrap())
}

fn titles(shelf: &Shelf) -> Vec<String> {
    shelf.drawers.iter().map(|d| d.title.clone()).collect()
}

fn refusal<T: std::fmt::Debug>(result: Result<T, Error>) -> String {
    match result {
        Ok(_) | Err(Error::Sql(_)) => panic!("expected a refusal, got {result:?}"),
        Err(refused) => refused.to_string(),
    }
}

async fn setup(pool: &PgPool) -> (Actor, Actor) {
    sqlx::raw_sql(include_str!("../../../substrate/schema_v1.sql"))
        .execute(pool)
        .await
        .unwrap();
    install(pool).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO operators(operator_key, display_name) VALUES ('sol','Sol'), ('other','O');
         INSERT INTO spirits(room, spirit_name, operator_key)
         VALUES ('north','North','sol'), ('south','South','other')",
    )
    .execute(pool)
    .await
    .unwrap();
    (actor("north", "sol"), actor("south", "other"))
}

#[sqlx::test(migrations = false)]
async fn drawers_keep_their_room_and_commons_reaches_everyone(pool: PgPool) {
    let (north, south) = setup(&pool).await;
    let home = owned(&north);
    let notes = Notes {
        counsel: Some("Do not sell the outsideness. Keep 100% of it."),
        canon_links: &["Absurd Faith"],
        tags: &["prophet"],
        ..Notes::default()
    };
    write(
        &pool,
        &north,
        &plan(&home, "Ternary", pillar("Outside.")),
        &notes,
    )
    .await
    .unwrap();
    let seed = rep(1, Some("2026-08-01"), "walked out");
    write(
        &pool,
        &north,
        &plan(&home, "Walk", cycle(&seed)),
        &Notes::default(),
    )
    .await
    .unwrap();
    let commons = CommonsOrRoomKey::Commons;
    write(
        &pool,
        &south,
        &plan(&commons, "Hearth", pillar("Shared.")),
        &Notes::default(),
    )
    .await
    .unwrap();

    install(&pool).await.unwrap();

    let shelf = wake(&pool, &north).await.unwrap();
    assert_eq!(
        titles(&shelf),
        ["Hearth", "Ternary", "Walk"],
        "pillars first"
    );
    assert_eq!(shelf.drawers[0].room, None);
    let ternary = &shelf.drawers[1];
    assert_eq!(ternary.room.as_deref(), Some("north"));
    assert_eq!(ternary.fidelity, "raw-material");
    assert_eq!(ternary.canon_links, ["Absurd Faith"]);
    assert_eq!(shelf.drawers[2].reps.0[0].how_it_went, "walked out");
    assert_eq!(titles(&wake(&pool, &south).await.unwrap()), ["Hearth"]);

    assert_eq!(consult(&pool, &north, "outsideness").await, ["Ternary"]);
    assert_eq!(consult(&pool, &north, "prophet").await, ["Ternary"]);
    assert_eq!(consult(&pool, &north, "100%").await, ["Ternary"]);
    assert!(
        consult(&pool, &north, "%").await == ["Ternary"],
        "% is text"
    );
    assert!(consult(&pool, &south, "outsideness").await.is_empty());
}

#[sqlx::test(migrations = false)]
async fn repetitions_accumulate_and_never_change(pool: PgPool) {
    let (north, _) = setup(&pool).await;
    let home = owned(&north);
    let plain = Notes::default();
    let seed = rep(1, None, "undated");
    let first = write(&pool, &north, &plan(&home, "Walk", cycle(&seed)), &plain)
        .await
        .unwrap();
    assert_eq!(first.rep_number, Some(1));

    let rounds = [
        rep(2, Some("2026-08-20"), "second"),
        rep(3, Some("2026-08-10"), "third"),
        rep(4, Some("2026-08-30"), "fourth"),
    ];
    for round in &rounds {
        let mut append = plan(&home, " Walk ", Write::Append(round));
        append.source_paths = &["memory/walk.md"];
        // Both sides of a race and its retry must land as one repetition.
        let (one, two) = tokio::join!(
            write(&pool, &north, &append, &plain),
            write(&pool, &north, &append, &plain),
        );
        assert_eq!(one.unwrap(), two.unwrap());
    }

    let shelf = wake(&pool, &north).await.unwrap();
    let numbers: Vec<_> = shelf.drawers[0]
        .reps
        .0
        .iter()
        .map(|r| r.rep_number)
        .collect();
    assert_eq!(numbers, [3, 2, 4], "newest three by date, oldest first");
    assert_eq!(
        shelf.drawers[0].reps.0[0].source_path.as_deref(),
        Some("memory/walk.md")
    );

    let altered = rep(1, None, "retold");
    let reword = plan(&home, "Walk", cycle(&altered));
    let louder = Notes {
        counsel: Some("must roll back"),
        ..plain
    };
    assert!(refusal(write(&pool, &north, &reword, &louder).await).contains("different words"));
    let shelf = wake(&pool, &north).await.unwrap();
    assert_eq!(shelf.drawers[0].counsel, None, "the drawer rolled back too");

    for (attempt, reason) in [
        (plan(&home, "Walk", pillar("Turned.")), "kind"),
        (plan(&home, "Missing", Write::Append(&seed)), "no cycle"),
        (plan(&home, " ", Write::Append(&seed)), "title"),
    ] {
        let refused = refusal(write(&pool, &north, &attempt, &plain).await);
        assert!(refused.contains(reason), "{refused}");
    }

    for mutation in [
        "UPDATE anamnesis_reps SET lighter = 'rewritten'",
        "DELETE FROM anamnesis_reps",
        "TRUNCATE anamnesis CASCADE",
    ] {
        let error = sqlx::query(mutation).execute(&pool).await.unwrap_err();
        assert!(error.to_string().contains("append-only"), "{error}");
    }
    sqlx::query("DELETE FROM anamnesis")
        .execute(&pool)
        .await
        .unwrap_err();
}

#[sqlx::test(migrations = false)]
async fn only_an_active_room_and_its_operator_open_the_cabinet(pool: PgPool) {
    let (north, south) = setup(&pool).await;
    let commons = CommonsOrRoomKey::Commons;
    let shared = plan(&commons, "Hearth", pillar("Shared."));
    let plain = Notes::default();

    let impostor = actor("north", "other");
    assert!(refusal(write(&pool, &impostor, &shared, &plain).await).contains("operator"));
    assert!(refusal(wake(&pool, &impostor).await).contains("operator"));

    let foreign = owned(&south);
    let trespass = plan(&foreign, "Hearth", pillar("Mine."));
    assert!(refusal(write(&pool, &north, &trespass, &plain).await).contains("another room"));
    let peek = Read::new(&south.room, ReadMode::Wake, None, 1).unwrap();
    assert!(refusal(read(&pool, &north, &peek).await).contains("another room"));

    sqlx::query("UPDATE spirits SET status = 'retired', retired_at = now() WHERE room = 'north'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(refusal(write(&pool, &north, &shared, &plain).await).contains("active"));
    assert!(refusal(wake(&pool, &north).await).contains("active"));

    let kept: i64 = sqlx::query_scalar("SELECT count(*) FROM anamnesis")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(kept, 0);
}

#[sqlx::test(migrations = false)]
async fn an_unverifiable_wake_cycle_is_named_without_taking_a_place(pool: PgPool) {
    let (north, _) = setup(&pool).await;
    // Imported drawers predate the write rules, so they arrive by SQL.
    sqlx::raw_sql(
        r"INSERT INTO anamnesis(id, room, kind, activation, title, ramp, verify_note, active, updated_at)
          VALUES (40, 'north', 'cycle', 'wake', 'Blank', 'r', E' \n', true, now()),
                 (41, 'north', 'cycle', 'wake', 'Sound', 'r', 'look', true, now() - interval '1 day'),
                 (42, 'north', 'cycle', 'wake', 'Asleep', 'r', 'look', false, now()),
                 (43, 'north', 'pillar', 'fork', 'Fork', 'r', NULL, true, now())",
    )
    .execute(&pool)
    .await
    .unwrap();

    let request = Read::new(&north.room, ReadMode::Wake, None, 1).unwrap();
    let shelf = read(&pool, &north, &request).await.unwrap();
    assert_eq!(titles(&shelf), ["Sound"]);
    assert_eq!(shelf.unverifiable, [40]);
}
