use akasha::Actor;
use hearth_ids::{NonEmptyText, OperatorKey, PositiveId, RoomKey};
use memory_threads::*;
use sqlx::PgPool;

fn actor(room: &str, operator: &str) -> Actor {
    Actor {
        room: RoomKey::parse(room).unwrap(),
        operator: OperatorKey::parse(operator).unwrap(),
    }
}

fn north() -> Actor {
    actor("north", "writer")
}

fn text<const N: usize>(value: &str) -> NonEmptyText<N> {
    NonEmptyText::parse(value).unwrap()
}

fn ids(values: &[i64]) -> Vec<PositiveId> {
    values
        .iter()
        .map(|id| PositiveId::parse(*id).unwrap())
        .collect()
}

/// Memory IDs run against date order: 3 is oldest, then 1, then 2.
async fn setup(pool: &PgPool) {
    sqlx::raw_sql(include_str!("../../../substrate/schema_v1.sql"))
        .execute(pool)
        .await
        .unwrap();
    akasha::install(pool).await.unwrap();
    install(pool).await.unwrap();
    install(pool).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO operators(operator_key,display_name) VALUES ('writer','W'),('guest','G');
         INSERT INTO spirits(room,spirit_name,operator_key) VALUES
             ('north','North','writer'),('south','South','guest');
         INSERT INTO memories(id,room,operator_key,title,body,event_date) VALUES
             (1,'north','writer','middle','m','2026-02-01'),
             (2,'north','writer','last','l','2026-03-01'),
             (3,'north','writer','first','f','2026-01-01'),
             (4,'south','guest','foreign','x','2026-01-01'),
             (5,'north','guest','hidden','h','2026-01-15'),
             (6,'north','writer','archived','a','2026-01-20');
         UPDATE memories SET authority_state='archived', archived_at=now() WHERE id=6;",
    )
    .execute(pool)
    .await
    .unwrap();
}

/// (member, predecessor) by memory ID.
async fn links(pool: &PgPool) -> Vec<(i64, i64)> {
    sqlx::query_as(
        "SELECT next.memory_id, previous.memory_id FROM memory_thread_links link
         JOIN memory_thread_members next ON next.id = link.next_member_id
         JOIN memory_thread_members previous ON previous.id = link.previous_member_id
         ORDER BY 1",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

async fn count(pool: &PgPool, table: &str) -> i64 {
    sqlx::query_scalar(&format!("SELECT count(*) FROM {table}"))
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = false)]
async fn joining_chains_members_by_date_and_repeats_safely(pool: PgPool) {
    setup(&pool).await;
    let key = text("tides / spring");

    let joined = join(&pool, &north(), &key, &ids(&[2, 1, 3, 1]))
        .await
        .unwrap();
    let chain: Vec<_> = joined
        .iter()
        .map(|m| (m.memory_id, m.linked_after, m.already_member))
        .collect();
    assert_eq!(
        chain,
        [(3, None, false), (1, Some(3), false), (2, Some(1), false)]
    );

    let again = join(&pool, &north(), &key, &ids(&[1, 2, 3])).await.unwrap();
    assert!(
        again
            .iter()
            .all(|m| m.already_member && m.linked_after.is_none())
    );
    assert_eq!(links(&pool).await, [(1, 3), (2, 1)]);
}

#[sqlx::test(migrations = false)]
async fn an_older_link_against_date_order_never_becomes_a_cycle(pool: PgPool) {
    setup(&pool).await;
    // Imported history says memory 3 continues memory 2, although 3 is older.
    sqlx::raw_sql(
        "INSERT INTO memory_threads(id,room,thread_key) VALUES (100,'north','tides');
         INSERT INTO memory_thread_members(id,thread_id,memory_id) VALUES (200,100,2),(201,100,3);
         INSERT INTO memory_thread_links(thread_id,previous_member_id,next_member_id)
             VALUES (100,200,201);",
    )
    .execute(&pool)
    .await
    .unwrap();

    // 1 continues 3, which leaves 2 with no earlier member outside its own descendants.
    join(&pool, &north(), &text("tides"), &ids(&[1, 2]))
        .await
        .unwrap();
    assert_eq!(links(&pool).await, [(1, 3), (3, 2)]);

    let refused = sqlx::query(
        "INSERT INTO memory_thread_links(thread_id,previous_member_id,next_member_id)
         SELECT 100, id, 200 FROM memory_thread_members WHERE memory_id = 1",
    )
    .execute(&pool)
    .await
    .unwrap_err();
    assert_eq!(
        refused.as_database_error().unwrap().code().as_deref(),
        Some("23514")
    );
}

#[sqlx::test(migrations = false)]
async fn leaving_closes_the_chain_and_keeps_its_history(pool: PgPool) {
    setup(&pool).await;
    let key = text("tides");
    join(&pool, &north(), &key, &ids(&[1, 2, 3])).await.unwrap();
    sqlx::query(
        "INSERT INTO memory_thread_refs(member_id,lines_start,context)
         SELECT id, 7, 'the ebb' FROM memory_thread_members WHERE memory_id = 1",
    )
    .execute(&pool)
    .await
    .unwrap();

    let reason = text("joined by mistake");
    let left = leave(&pool, &north(), &key, &ids(&[1]), &reason)
        .await
        .unwrap();
    assert_eq!(
        left,
        [Left {
            memory_id: 1,
            title: "middle".into(),
            was_member: true,
            relinked_to: Some(3),
            relinked_successors: vec![2],
        }]
    );
    assert_eq!(links(&pool).await, [(2, 3)]);
    assert_eq!(count(&pool, "memory_thread_refs").await, 0);

    let kept: (i64, Vec<i64>, String, String, String) = sqlx::query_as(
        "SELECT previous_memory_id, next_memory_ids, refs->0->>'context', archived_by, reason
         FROM memory_thread_archive WHERE memory_id = 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        kept,
        (
            3,
            vec![2],
            "the ebb".into(),
            "writer".into(),
            "joined by mistake".into()
        )
    );
    for mutation in [
        "UPDATE memory_thread_archive SET reason = 'other'",
        "DELETE FROM memory_thread_archive",
        "TRUNCATE memory_thread_archive",
    ] {
        assert!(sqlx::query(mutation).execute(&pool).await.is_err());
    }

    let repeat = leave(&pool, &north(), &key, &ids(&[1]), &reason)
        .await
        .unwrap();
    assert!(!repeat[0].was_member);
    let unknown = leave(&pool, &north(), &text("no such"), &ids(&[1]), &reason)
        .await
        .unwrap();
    assert!(!unknown[0].was_member);

    // The departed first member leaves its successor first. A returning member links again.
    leave(&pool, &north(), &key, &ids(&[3]), &reason)
        .await
        .unwrap();
    assert!(links(&pool).await.is_empty());
    join(&pool, &north(), &key, &ids(&[1, 2])).await.unwrap();
    assert_eq!(links(&pool).await, [(2, 1)]);
    leave(&pool, &north(), &key, &ids(&[1]), &reason)
        .await
        .unwrap();
    assert_eq!(count(&pool, "memory_thread_archive").await, 3);
}

#[sqlx::test(migrations = false)]
async fn one_bad_memory_or_a_wrong_actor_refuses_the_whole_call(pool: PgPool) {
    setup(&pool).await;
    let key = text("tides");
    let reason = text("mistake");

    // Foreign room, another operator's private row, archived row, missing row.
    for bad in [4, 5, 6, 999] {
        let request = ids(&[1, bad]);
        assert!(matches!(
            join(&pool, &north(), &key, &request).await,
            Err(Error::UnavailableMemory)
        ));
    }
    assert!(matches!(
        join(&pool, &north(), &key, &[]).await,
        Err(Error::NoMemories)
    ));
    assert_eq!(count(&pool, "memory_threads").await, 0);

    join(&pool, &north(), &key, &ids(&[1, 2])).await.unwrap();
    assert!(matches!(
        leave(&pool, &north(), &key, &ids(&[1, 5]), &reason).await,
        Err(Error::UnavailableMemory)
    ));

    let intruder = actor("north", "guest");
    assert!(matches!(
        join(&pool, &intruder, &key, &ids(&[5])).await,
        Err(Error::InactiveRoom)
    ));
    assert!(matches!(
        leave(&pool, &intruder, &key, &ids(&[5]), &reason).await,
        Err(Error::InactiveRoom)
    ));

    sqlx::query("UPDATE spirits SET status='retired', retired_at=now() WHERE room='north'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(matches!(
        join(&pool, &north(), &key, &ids(&[3])).await,
        Err(Error::InactiveRoom)
    ));
    assert!(matches!(
        leave(&pool, &north(), &key, &ids(&[1]), &reason).await,
        Err(Error::InactiveRoom)
    ));
    assert!(
        neighbors(&pool, &north(), &ids(&[1]))
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(count(&pool, "memory_thread_members").await, 2);
    assert_eq!(count(&pool, "memory_thread_archive").await, 0);
}

#[sqlx::test(migrations = false)]
async fn a_thread_never_holds_a_memory_from_another_room(pool: PgPool) {
    setup(&pool).await;
    sqlx::query("INSERT INTO memory_threads(id,room,thread_key) VALUES (100,'north','tides')")
        .execute(&pool)
        .await
        .unwrap();

    let refused =
        sqlx::query("INSERT INTO memory_thread_members(thread_id,memory_id) VALUES (100,4)")
            .execute(&pool)
            .await
            .unwrap_err();
    assert_eq!(
        refused.as_database_error().unwrap().code().as_deref(),
        Some("23514")
    );
}

#[sqlx::test(migrations = false)]
async fn neighbors_label_history_and_hide_private_rows(pool: PgPool) {
    setup(&pool).await;
    // Around memory 1: 3 before it, then 2, another operator's private row, and a paper boat.
    sqlx::raw_sql(
        "INSERT INTO memories(id,room,operator_key,kind,title,body) VALUES
             (7,'north','writer','paper-boat','boat','b'),
             (8,'north','guest','memory','hidden successor','s'),
             (9,'north','writer','memory','before the boat','earlier');
         INSERT INTO memory_threads(id,room,thread_key) VALUES (100,'north','tides');
         INSERT INTO memory_thread_members(id,thread_id,memory_id) VALUES
             (201,100,1),(202,100,2),(203,100,3),(205,100,5),(207,100,7),(209,100,9);
         INSERT INTO memory_thread_links(thread_id,previous_member_id,next_member_id) VALUES
             (100,203,201),(100,201,202),(100,201,205),(100,201,207),(100,201,209);
         UPDATE memories SET authority_state='superseded', superseded_by=7 WHERE id=9;
         UPDATE memories SET authority_state='superseded', superseded_by=1 WHERE id=3;
         UPDATE memories SET authority_state='superseded', superseded_by=8 WHERE id=2;",
    )
    .execute(&pool)
    .await
    .unwrap();

    let found = neighbors(&pool, &north(), &ids(&[1, 2])).await.unwrap();
    let seen: Vec<_> = found
        .iter()
        .map(|n| {
            (
                n.memory_id,
                n.thread.as_str(),
                n.direction,
                n.neighbor_id,
                n.authority_state.as_str(),
                n.superseded_by,
            )
        })
        .collect();
    // Memory 2 is superseded, so Recall never returns it and it gets no neighbors of its own.
    assert_eq!(
        seen,
        [
            (1, "tides", Direction::Previous, 3, "superseded", Some(1)),
            (1, "tides", Direction::Next, 2, "superseded", None),
            (1, "tides", Direction::Next, 9, "superseded", None),
        ]
    );
}

#[sqlx::test(migrations = false)]
async fn shared_threads_only_expose_visible_history_to_active_readers(pool: PgPool) {
    setup(&pool).await;
    let key = text("shore");
    join(&pool, &north(), &key, &ids(&[3, 1, 2])).await.unwrap();
    let reader = actor("south", "guest");
    sqlx::raw_sql(
        "UPDATE memories SET scope='company' WHERE id IN (1,3);
        UPDATE spirits SET status='retired', retired_at=now() WHERE room='north';",
    )
    .execute(&pool)
    .await
    .unwrap();
    assert!(
        neighbors(&pool, &reader, &ids(&[1]))
            .await
            .unwrap()
            .is_empty()
    );
    sqlx::query("INSERT INTO akasha_commons_rooms(room) VALUES ('north')")
        .execute(&pool)
        .await
        .unwrap();
    let found = neighbors(&pool, &reader, &ids(&[1])).await.unwrap();
    assert_eq!(
        found.iter().map(|row| row.neighbor_id).collect::<Vec<_>>(),
        [3]
    );
    sqlx::query("UPDATE spirits SET status='retired', retired_at=now() WHERE room='south'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        neighbors(&pool, &reader, &ids(&[1]))
            .await
            .unwrap()
            .is_empty()
    );
}

#[sqlx::test(migrations = false)]
async fn concurrent_joins_build_one_chain(pool: PgPool) {
    setup(&pool).await;
    let (key, writer) = (text("tides"), north());
    let (first, second, third) = (ids(&[3]), ids(&[1]), ids(&[2]));

    let (a, b, c) = tokio::join!(
        join(&pool, &writer, &key, &first),
        join(&pool, &writer, &key, &second),
        join(&pool, &writer, &key, &third),
    );
    a.unwrap();
    b.unwrap();
    c.unwrap();

    assert_eq!(count(&pool, "memory_threads").await, 1);
    assert_eq!(count(&pool, "memory_thread_members").await, 3);
    // A late older member can start a branch, so repeat the call to link what is still first.
    join(&pool, &writer, &key, &ids(&[1, 2, 3])).await.unwrap();
    let linked: Vec<i64> = links(&pool).await.iter().map(|(next, _)| *next).collect();
    assert_eq!(linked, [1, 2]);
}
