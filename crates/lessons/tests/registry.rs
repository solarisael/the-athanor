use hearth_ids::{CommonsOrRoomKey, LessonTag, PositiveId, Slug, ToolName};
use lessons::store::{self, Family};
use lessons::triggers::{Match, Outcome, Surface, TriggerScope, TriggerSpec};
use protocol::commands::{
    commons::{LessonFamily, LessonGuard, LessonPatch, LessonUpdate, LessonsQuery},
    memory::LessonWrite,
};
use serde_json::{Value, json};
use sqlx::PgPool;

fn guard(family: LessonFamily, id: PositiveId) -> LessonGuard {
    LessonGuard {
        family,
        id,
        expected_title: hearth_ids::NonEmptyText::parse("Lesson").unwrap(),
    }
}

fn command(family: &str, extra: Value) -> LessonWrite {
    let mut value =
        json!({"family":family,"slug":"same-id","title":"Lesson","body":"' -- still data"});
    value
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    serde_json::from_value(value).unwrap()
}

async fn schema(pool: &PgPool) {
    sqlx::raw_sql(include_str!("../../../substrate/schema_v1.sql"))
        .execute(pool)
        .await
        .unwrap();
}

#[sqlx::test(migrations = false)]
async fn upgrade_recovers_imported_role_tags_once_without_reviving_removed_tags(
    pool: PgPool,
) -> Result<(), lessons::Error> {
    schema(&pool).await;
    sqlx::raw_sql(r#"CREATE TABLE import_source(rel text, doc jsonb);
        INSERT INTO import_source VALUES ('lessons',
          '{"lesson_key":"coding","id":7,"created_at":"2026-01-01T00:00:00Z","tags":["rust","familiar-role:shared","familiar-role:unknown"]}');
        INSERT INTO lessons(family,scope,slug,title,body,created_at,trigger_spec)
        VALUES ('coding','house','legacy-coding-7','Lesson','Edited body','2026-01-01T00:00:00Z','{"tags":["rust"]}')"#)
        .execute(&pool).await?;
    lessons::install(&pool).await?;
    let room = hearth_ids::RoomKey::parse("north").unwrap();
    let query =
        serde_json::from_value(json!({"family":"coding","tag":"familiar-role:shared"})).unwrap();
    let page = store::search(&pool, &room, &query).await?;
    assert_eq!(page.lessons[0].body, "Edited body");
    assert_eq!(
        page.lessons[0].trigger_spec.as_ref().unwrap().tags[0].as_str(),
        "rust"
    );
    sqlx::query("UPDATE lessons SET trigger_spec=NULL")
        .execute(&pool)
        .await?;
    lessons::install(&pool).await?;
    assert!(
        store::search(&pool, &room, &query)
            .await?
            .lessons
            .is_empty()
    );
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn firing_is_project_bound_and_serializes_same_session(
    pool: PgPool,
) -> Result<(), lessons::Error> {
    use lessons::firing::match_and_record;
    schema(&pool).await;
    lessons::install(&pool).await?;
    sqlx::raw_sql("INSERT INTO operators(operator_key,display_name) VALUES ('op','Operator');
        INSERT INTO spirits(room,spirit_name,operator_key) VALUES ('alpha','Alpha','op'),('beta','Beta','op')")
        .execute(&pool).await?;
    let alpha = hearth_ids::RoomKey::parse("alpha").unwrap();
    let beta = hearth_ids::RoomKey::parse("beta").unwrap();
    let project = Slug::parse("demo").unwrap();
    let house = CommonsOrRoomKey::Commons;
    let spec = TriggerSpec {
        condition: vec!["forbidden".into()],
        ast_condition: vec!["danger($A)".into()],
        ..Default::default()
    };
    let mut ids = Vec::new();
    for (scope, input) in [
        (house.clone(), command("coding", json!({}))),
        (house.clone(), command("project", json!({"project":"demo"}))),
        (
            CommonsOrRoomKey::Room(beta.clone()),
            command("coding", json!({})),
        ),
    ] {
        let id = store::write(&pool, &scope, &input).await?.id;
        store::set_trigger(&pool, &scope, PositiveId::parse(id).unwrap(), Some(&spec)).await?;
        ids.push(id);
    }
    let surfaces = [
        Surface::Tool {
            name: "edit",
            path: Some("a.ts"),
            text: "danger(resource);",
        },
        Surface::Prose("forbidden"),
    ];
    let (one, two) = tokio::try_join!(
        match_and_record(&pool, &alpha, "shared", None, &surfaces),
        match_and_record(&pool, &alpha, "shared", None, &surfaces)
    )?;
    let fired: Vec<_> = one.fired.into_iter().chain(two.fired).collect();
    assert_eq!(fired.len(), 1);
    assert_eq!(fired[0].lesson.id, ids[0]);
    assert_eq!(fired[0].pattern_kind, "ast");
    assert_eq!(fired[0].surface_index, 0);

    lessons::install(&pool).await?;
    let specific = match_and_record(&pool, &alpha, "shared", Some(&project), &surfaces).await?;
    assert_eq!(specific.fired.len(), 1);
    assert_eq!(specific.fired[0].lesson.id, ids[1]);
    let next = match_and_record(&pool, &alpha, "new", None, &surfaces[1..]).await?;
    assert_eq!(next.fired[0].fires, 2);
    let mut reader = pool.begin().await?;
    sqlx::query("SELECT id FROM lessons WHERE id = $1 FOR SHARE")
        .bind(ids[0])
        .execute(&mut *reader)
        .await?;
    let other = tokio::time::timeout(
        std::time::Duration::from_secs(3),
        match_and_record(&pool, &beta, "shared", None, &surfaces),
    )
    .await
    .expect("a shared lesson reader must not block another room")?;
    reader.rollback().await?;
    assert_eq!(
        other
            .fired
            .iter()
            .map(|f| (f.lesson.id, f.fires))
            .collect::<Vec<_>>(),
        [(ids[0], 1), (ids[2], 1)]
    );

    let id = PositiveId::parse(ids[0]).unwrap();
    let timed = TriggerSpec {
        repeat_cooldown_secs: std::num::NonZeroU32::new(60),
        ..spec
    };
    let revision = || {
        sqlx::query_scalar::<_, i64>("SELECT revision FROM lessons WHERE id = $1").bind(id.get())
    };
    let previous = revision().fetch_one(&pool).await?;
    store::set_trigger(&pool, &house, id, Some(&timed)).await?;
    assert!(revision().fetch_one(&pool).await? > previous);
    assert!(
        match_and_record(&pool, &alpha, "new", None, &surfaces)
            .await?
            .fired
            .is_empty()
    );
    sqlx::query(
        "INSERT INTO lesson_trigger_events
            (lesson_id, room, session_id, fired_at, surface, pattern_kind, matched_pattern, urgency)
         VALUES ($1, 'alpha', 'elapsed', clock_timestamp() - interval '2 minutes',
                 'prose', 'regex', 'forbidden', 'block')",
    )
    .bind(id.get())
    .execute(&pool)
    .await?;
    let repeat = match_and_record(&pool, &alpha, "elapsed", None, &surfaces).await?;
    assert_eq!(repeat.fired[0].fires, 4);

    for mutation in [
        "UPDATE lesson_trigger_events SET urgency = 'remind'",
        "DELETE FROM lesson_trigger_events",
        "TRUNCATE lesson_trigger_events",
    ] {
        let err = sqlx::query(mutation).execute(&pool).await.unwrap_err();
        assert!(err.to_string().contains("append-only"), "{err}");
    }
    let err = store::delete(&pool, &house, &guard(LessonFamily::Coding, id))
        .await
        .unwrap_err();
    assert_eq!(
        err.as_database_error().unwrap().constraint(),
        Some("lesson_trigger_events_lesson_id_fkey"),
        "{err}"
    );
    let remaining: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM lesson_trigger_events WHERE lesson_id = $1 AND room = 'alpha'",
    )
    .bind(id.get())
    .fetch_one(&pool)
    .await?;
    assert_eq!(remaining, 4);

    assert!(matches!(
        match_and_record(&pool, &alpha, " ", None, &surfaces).await,
        Err(lessons::Error::InvalidInput(_))
    ));
    // A trigger that rotted in storage is not the caller's bad input.
    sqlx::query(
        "UPDATE lessons SET trigger_spec = jsonb_set(trigger_spec, '{trigger,condition}', '[\"[\"]')
         WHERE id = $1",
    )
    .bind(id.get())
    .execute(&pool)
    .await?;
    assert!(matches!(
        match_and_record(&pool, &alpha, "rotten", None, &surfaces).await,
        Err(lessons::Error::Storage(_))
    ));
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn typed_write_preserves_family_identity_and_scope(
    pool: PgPool,
) -> Result<(), lessons::Error> {
    schema(&pool).await;
    let scope = CommonsOrRoomKey::parse("alpha").unwrap();
    let other = CommonsOrRoomKey::parse("beta").unwrap();
    for (name, family, extra) in [
        ("coding", Family::Coding, json!({"tags":["rust"]})),
        ("project", Family::Project, json!({"project":"demo"})),
        ("writing", Family::Writing, json!({})),
        ("design", Family::Design, json!({})),
        ("audio", Family::Audio, json!({"stage":"mix"})),
    ] {
        let input = command(name, extra);
        let row = store::write(&pool, &scope, &input).await?;
        let id = PositiveId::parse(row.id).unwrap();
        let read = store::get(&pool, &scope, id).await?.unwrap();
        assert_eq!(
            (read.family, read.body.as_str()),
            (family, "' -- still data")
        );
        assert_eq!(store::write(&pool, &scope, &input).await?.id, row.id);
        assert_ne!(store::write(&pool, &other, &input).await?.id, row.id);
        assert!(store::get(&pool, &other, id).await?.is_none());
        match family {
            Family::Coding => assert_eq!(
                read.trigger_spec.unwrap().tags,
                [LessonTag::try_from("rust".to_owned()).unwrap()]
            ),
            Family::Project => assert_eq!(read.project.as_deref(), Some("demo")),
            Family::Audio => assert_eq!(
                read.trigger_spec.unwrap().stage,
                Some(Slug::parse("mix").unwrap())
            ),
            _ => assert!(read.trigger_spec.is_none()),
        }
    }

    let wrong = command("project", json!({"project":"impostor"}));
    assert!(matches!(
        store::write(&pool, &scope, &wrong).await,
        Err(sqlx::Error::RowNotFound)
    ));
    let alpha = hearth_ids::RoomKey::parse("alpha").unwrap();
    let query = |value| serde_json::from_value::<LessonsQuery>(value).unwrap();
    let demo = query(json!({"family":"project","project":"demo"}));
    let first = store::search(&pool, &alpha, &demo).await?.lessons;
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].project.as_deref(), Some("demo"));
    let other_project = query(json!({"family":"project","project":"impostor"}));
    assert!(
        store::search(&pool, &alpha, &other_project)
            .await?
            .lessons
            .is_empty()
    );
    assert!(matches!(
        store::search(&pool, &alpha, &query(json!({"family":"project"}))).await,
        Err(lessons::Error::InvalidInput(_))
    ));
    let id = PositiveId::parse(first[0].id).unwrap();
    let target = guard(LessonFamily::Project, id);
    assert!(!store::delete(&pool, &other, &target).await?);
    assert!(!store::delete(&pool, &scope, &guard(LessonFamily::Coding, id)).await?);
    assert!(store::delete(&pool, &scope, &target).await?);
    assert!(store::get(&pool, &scope, id).await?.is_none());
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn search_ranks_and_pages_and_updates_keep_the_other_metadata(
    pool: PgPool,
) -> Result<(), lessons::Error> {
    schema(&pool).await;
    let alpha = hearth_ids::RoomKey::parse("alpha").unwrap();
    let scope = CommonsOrRoomKey::Room(alpha.clone());
    let lesson = |slug: &str, body: &str, tags: Value| {
        command("coding", json!({"slug":slug,"body":body,"tags":tags}))
    };
    let weak = "one lantern among many other unrelated words about harbors and ropes";
    store::write(&pool, &scope, &lesson("weak", weak, json!([]))).await?;
    let strong = lesson("strong", "lanterns, lantern, lantern", json!(["light"]));
    let strong = store::write(&pool, &scope, &strong).await?;
    let house = lesson("house", "lantern", json!([]));
    store::write(&pool, &CommonsOrRoomKey::Commons, &house).await?;
    let other = CommonsOrRoomKey::parse("beta").unwrap();
    store::write(&pool, &other, &lesson("beta", "lantern", json!([]))).await?;

    let query = |value| serde_json::from_value::<LessonsQuery>(value).unwrap();
    let all = query(json!({"family":"coding","query":"lantern"}));
    let page = store::search(&pool, &alpha, &all).await?;
    assert_eq!((page.lessons.len(), page.more), (3, false));
    assert_eq!(page.lessons[0].id, strong.id);
    let first = query(json!({"family":"coding","query":"lantern","limit":2}));
    assert!(store::search(&pool, &alpha, &first).await?.more);
    let tagged = query(json!({"family":"coding","tag":"light"}));
    assert_eq!(
        store::search(&pool, &alpha, &tagged).await?.lessons[0].id,
        strong.id
    );

    let mut request = LessonUpdate {
        target: guard(LessonFamily::Coding, PositiveId::parse(strong.id).unwrap()),
        patch: LessonPatch::default(),
    };
    assert!(matches!(
        store::update(&pool, &scope, &request).await,
        Err(lessons::Error::InvalidInput(_))
    ));
    request.patch = serde_json::from_value(json!({"trigger":{"condition":["wick"]}})).unwrap();
    assert!(store::update(&pool, &other, &request).await?.is_none());
    let armed = store::update(&pool, &scope, &request).await?.unwrap();
    assert_eq!(armed.body, strong.body);
    let metadata = armed.trigger_spec.unwrap();
    assert_eq!(
        metadata.tags,
        [LessonTag::try_from("light".to_owned()).unwrap()]
    );
    assert_eq!(metadata.trigger.unwrap().condition, ["wick"]);

    request.patch = serde_json::from_value(json!({"trigger":{"language_keys":["astro"]}})).unwrap();
    assert!(matches!(
        store::update(&pool, &scope, &request).await,
        Err(lessons::Error::InvalidInput(_))
    ));
    request.patch = serde_json::from_value(json!({
        "trigger": {"language_keys":["astro"], "urgency":"remind"}
    }))
    .unwrap();
    let reminder = store::update(&pool, &scope, &request).await?.unwrap();
    let trigger = reminder.trigger_spec.unwrap().trigger.unwrap();
    assert_eq!(trigger.language_keys, [Slug::parse("astro").unwrap()]);

    request.patch = serde_json::from_value(json!({"title":"Renamed","trigger":{}})).unwrap();
    let disarmed = store::update(&pool, &scope, &request).await?.unwrap();
    assert!(disarmed.trigger_spec.unwrap().trigger.is_none());
    assert!(store::update(&pool, &scope, &request).await?.is_none());
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn trigger_survives_rewrite_and_cannot_cross_scope(
    pool: PgPool,
) -> Result<(), lessons::Error> {
    schema(&pool).await;
    let scope = CommonsOrRoomKey::parse("alpha").unwrap();
    let other = CommonsOrRoomKey::parse("beta").unwrap();
    let input = command("coding", json!({"tags":["initial"]}));
    let row = store::write(&pool, &scope, &input).await?;
    let id = PositiveId::parse(row.id).unwrap();
    let spec = TriggerSpec {
        condition: vec!["do-not-copy".into()],
        ast_condition: vec!["danger($A)".into()],
        trigger_scope: vec![TriggerScope::NamedTool(
            ToolName::try_from("edit".to_owned()).unwrap(),
        )],
        ..TriggerSpec::default()
    };
    assert!(
        store::set_trigger(&pool, &other, id, Some(&spec))
            .await?
            .is_none()
    );
    store::set_trigger(&pool, &scope, id, Some(&spec))
        .await?
        .unwrap();
    let updated = command("coding", json!({"tags":[]}));
    store::write(&pool, &scope, &updated).await?;
    let bad = TriggerSpec {
        condition: vec!["[".into()],
        ..TriggerSpec::default()
    };
    assert!(matches!(
        store::set_trigger(&pool, &scope, id, Some(&bad)).await,
        Err(lessons::Error::InvalidInput(_))
    ));
    for unreachable in [
        TriggerSpec {
            trigger_scope: vec![TriggerScope::Text; 2],
            ..spec.clone()
        },
        TriggerSpec {
            trigger_scope: vec![TriggerScope::Tool; 33],
            ..spec.clone()
        },
        TriggerSpec {
            trigger_scope: vec![TriggerScope::Text],
            language_keys: vec![Slug::parse("rust").unwrap()],
            condition: vec!["danger".into()],
            ..Default::default()
        },
    ] {
        assert!(matches!(
            store::set_trigger(&pool, &scope, id, Some(&unreachable)).await,
            Err(lessons::Error::InvalidInput(_))
        ));
    }
    let metadata = store::get(&pool, &scope, id)
        .await?
        .unwrap()
        .trigger_spec
        .unwrap();
    assert!(metadata.tags.is_empty());
    let persisted = metadata.trigger.unwrap();
    let matcher = persisted.compile().unwrap();
    let tool = |name, path, text| Surface::Tool { name, path, text };
    assert!(matches!(
        matcher.evaluate(tool("edit", Some("App.TSX"), "danger(resource);")),
        Outcome::Hit(Match::Ast { .. })
    ));
    assert_eq!(
        matcher.evaluate(tool("edit", Some("App.TSX"), "// danger(resource);")),
        Outcome::NoMatch
    );
    assert_eq!(
        matcher.evaluate(tool("write", Some("App.TSX"), "danger(resource);")),
        Outcome::NoMatch
    );
    assert_eq!(
        matcher.evaluate(Surface::Prose("do-not-copy")),
        Outcome::NoMatch
    );
    assert_eq!(
        matcher.evaluate(tool("edit", Some("a.sql"), "danger(resource);")),
        Outcome::AstUnavailable
    );
    assert_eq!(
        matcher.evaluate(tool("edit", Some("a.sql"), "é do-not-copy")),
        Outcome::Hit(Match::Regex {
            pattern: "do-not-copy",
            start: 3
        })
    );
    store::set_trigger(&pool, &scope, id, None).await?.unwrap();
    assert!(
        store::get(&pool, &scope, id)
            .await?
            .unwrap()
            .trigger_spec
            .unwrap()
            .trigger
            .is_none()
    );
    Ok(())
}
