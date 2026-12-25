use hearth_ids::{CommonsOrRoomKey, PositiveId, Slug};
use lessons::store::{self, Family};
use lessons::triggers::{Match, Outcome, Surface, TriggerScope, TriggerSpec};
use protocol::commands::memory::LessonWrite;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::num::NonZeroU16;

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
async fn typed_write_preserves_family_identity_and_scope(pool: PgPool) -> Result<(), sqlx::Error> {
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
                [Slug::parse("rust").unwrap()]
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
    let demo = Slug::parse("demo").unwrap();
    let limit = NonZeroU16::MIN;
    let first = store::list(&pool, &scope, Family::Project, Some(&demo), None, limit).await?;
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].project.as_deref(), Some("demo"));
    let id = PositiveId::parse(first[0].id).unwrap();
    assert!(
        store::list(&pool, &scope, Family::Project, None, Some(id), limit)
            .await?
            .is_empty()
    );
    assert!(store::delete(&pool, &other, id).await?.is_none());
    assert!(store::delete(&pool, &scope, id).await?.is_some());
    assert!(store::get(&pool, &scope, id).await?.is_none());
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn trigger_survives_rewrite_and_cannot_cross_scope(pool: PgPool) -> Result<(), sqlx::Error> {
    schema(&pool).await;
    let scope = CommonsOrRoomKey::parse("alpha").unwrap();
    let other = CommonsOrRoomKey::parse("beta").unwrap();
    let input = command("coding", json!({"tags":["initial"]}));
    let row = store::write(&pool, &scope, &input).await?;
    let id = PositiveId::parse(row.id).unwrap();
    let spec = TriggerSpec {
        condition: vec!["do-not-copy".into()],
        ast_condition: vec!["danger($A)".into()],
        trigger_scope: vec![TriggerScope::NamedTool(Slug::parse("edit").unwrap())],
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
        Err(sqlx::Error::Protocol(_))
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
            Err(sqlx::Error::Protocol(_))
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
