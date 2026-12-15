//! PostgreSQL proof for the lesson_query routing filters.

use akasha::{
    LessonQueryParams, LessonQueryResult, LessonRecord, lesson_delivery_rows, lesson_query,
};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::{PgPool, Row};
use std::str::FromStr;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

fn isolated_database_url() -> String {
    let url = std::env::var("ATHANOR_SUBSTRATE_TEST_DATABASE_URL")
        .expect("dedicated test database URL must be configured when this proof is run");
    let lower = url.to_ascii_lowercase();
    assert!(
        !lower.contains("solarisael_memory"),
        "refusing the live/default database"
    );
    assert!(
        !lower.contains("solarisael-house"),
        "refusing a production-looking database"
    );
    url
}

async fn temp_lesson_pool() -> TestResult<PgPool> {
    let options = PgConnectOptions::from_str(&isolated_database_url())?;
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .after_connect(|connection, _metadata| {
            Box::pin(async move {
                sqlx::query("SELECT set_config('search_path', 'pg_temp', false)")
                    .execute(connection)
                    .await?;
                Ok(())
            })
        })
        .connect_with(options)
        .await?;
    sqlx::query(
        "CREATE TEMP TABLE lessons (
            lesson_key TEXT NOT NULL, kind_path TEXT NOT NULL DEFAULT 'coding/general',
            id BIGINT NOT NULL, scope TEXT NOT NULL DEFAULT 'house', project TEXT,
            voice TEXT, register TEXT[] NOT NULL DEFAULT '{}', shape TEXT,
            stage TEXT[] NOT NULL DEFAULT '{}', title TEXT NOT NULL, lesson TEXT NOT NULL,
            trigger_context TEXT, proof_pattern TEXT, example_text TEXT, example_cmd TEXT,
            writers TEXT[] NOT NULL DEFAULT '{}', tools TEXT[] NOT NULL DEFAULT '{}',
            negation_of BIGINT, language_keys TEXT[] NOT NULL DEFAULT '{}',
            technology_keys TEXT[] NOT NULL DEFAULT '{}', tags TEXT[] NOT NULL DEFAULT '{}',
            thread_keys TEXT[] NOT NULL DEFAULT '{}', always_on BOOLEAN NOT NULL DEFAULT FALSE,
            condition TEXT[] NOT NULL DEFAULT '{}', ast_condition TEXT[] NOT NULL DEFAULT '{}',
            trigger_scope TEXT[] NOT NULL DEFAULT '{}', interrupt_mode TEXT,
            repeat_cooldown_secs INTEGER, lesson_tsv TSVECTOR NOT NULL DEFAULT ''::tsvector,
            updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(), PRIMARY KEY (lesson_key, id)
        )",
    )
    .execute(&pool)
    .await?;
    // RoomSettings::load runs inside lesson_query since 0028; with search_path
    // locked to pg_temp the public table is invisible, so the fixture mirrors it.
    sqlx::query("CREATE TEMP TABLE room_settings (LIKE public.room_settings INCLUDING ALL)")
        .execute(&pool)
        .await?;
    Ok(pool)
}

async fn insert_lesson(pool: &PgPool, id: i64, always_on: bool) -> TestResult {
    sqlx::query(
        "INSERT INTO lessons (lesson_key,id,title,lesson,always_on) VALUES ('coding',$1,$2,$3,$4)",
    )
    .bind(id)
    .bind(format!("lesson {id}"))
    .bind(format!("body {id}"))
    .bind(always_on)
    .execute(pool)
    .await?;
    Ok(())
}
async fn insert_trigger_lesson(
    pool: &PgPool,
    id: i64,
    condition: &[&str],
    ast_condition: &[&str],
    tags: &[&str],
) -> TestResult {
    sqlx::query(
        "INSERT INTO lessons (lesson_key,id,title,lesson,condition,ast_condition,tags)
         VALUES ('coding',$1,$2,$3,$4,$5,$6)",
    )
    .bind(id)
    .bind(format!("lesson {id}"))
    .bind(format!("body {id}"))
    .bind(
        condition
            .iter()
            .map(|value| value.to_string())
            .collect::<Vec<_>>(),
    )
    .bind(
        ast_condition
            .iter()
            .map(|value| value.to_string())
            .collect::<Vec<_>>(),
    )
    .bind(
        tags.iter()
            .map(|value| value.to_string())
            .collect::<Vec<_>>(),
    )
    .execute(pool)
    .await?;
    Ok(())
}

#[tokio::test]
#[ignore = "requires ATHANOR_SUBSTRATE_TEST_DATABASE_URL; the lessons table is session-temporary"]
async fn lesson_query_always_on_filter_returns_only_flagged_rows_and_absence_is_unchanged()
-> TestResult {
    // Kills: deleting the `AND always_on` predicate or applying it when absent.
    // red-proof: remove `if params.always_on { qb.push(\" AND always_on\") }`.
    let pool = temp_lesson_pool().await?;
    insert_lesson(&pool, 1, true).await?;
    insert_lesson(&pool, 2, false).await?;

    let flagged: LessonQueryParams = serde_json::from_value(serde_json::json!({
        "room": "kintsu", "type": "coding", "alwaysOn": true
    }))?;
    let flagged = lesson_query(&pool, flagged).await?;
    assert_eq!(
        flagged
            .lessons
            .iter()
            .map(|lesson| lesson.id)
            .collect::<Vec<_>>(),
        vec![1]
    );
    assert!(flagged.filters.always_on);

    let unfiltered: LessonQueryParams = serde_json::from_value(serde_json::json!({
        "room": "kintsu", "type": "coding"
    }))?;
    let unfiltered = lesson_query(&pool, unfiltered).await?;
    assert_eq!(
        unfiltered
            .lessons
            .iter()
            .map(|lesson| lesson.id)
            .collect::<Vec<_>>(),
        vec![1, 2]
    );
    assert!(!unfiltered.filters.always_on);
    let count: i64 = sqlx::query("SELECT COUNT(*) AS count FROM lessons")
        .fetch_one(&pool)
        .await?
        .try_get("count")?;
    assert_eq!(count, 2);
    Ok(())
}
#[tokio::test]
#[ignore = "requires ATHANOR_SUBSTRATE_TEST_DATABASE_URL; the lessons table is session-temporary"]
async fn lesson_query_trigger_only_returns_regex_and_ast_guards() -> TestResult {
    // Kills: dropping either trigger column from the routing predicate.
    let pool = temp_lesson_pool().await?;
    insert_lesson(&pool, 1, false).await?;
    insert_trigger_lesson(&pool, 2, &["unsafe"], &[], &["ttsr-approved"]).await?;
    insert_trigger_lesson(
        &pool,
        3,
        &[],
        &["try { $$$BODY } catch ($ERR) { }"],
        &["ttsr-approved"],
    )
    .await?;
    insert_trigger_lesson(&pool, 4, &["unapproved"], &[], &[]).await?;

    let routed: LessonQueryParams = serde_json::from_value(serde_json::json!({
        "room": "kodo", "type": "coding",
        "tag": "ttsr-approved", "triggerOnly": true
    }))?;
    let routed = lesson_query(&pool, routed).await?;
    assert_eq!(ids_of(&routed), vec![2, 3]);
    assert!(routed.filters.trigger_only);
    assert_eq!(routed.filters.tag.as_deref(), Some("ttsr-approved"));

    let bare: LessonQueryParams = serde_json::from_value(serde_json::json!({
        "room": "kodo", "type": "coding"
    }))?;
    assert_eq!(ids_of(&lesson_query(&pool, bare).await?), vec![1, 2, 3, 4]);
    Ok(())
}

async fn insert_keyed_lesson(pool: &PgPool, id: i64, technology: &[&str]) -> TestResult {
    sqlx::query(
        "INSERT INTO lessons (lesson_key,id,title,lesson,technology_keys) VALUES ('coding',$1,$2,$3,$4)",
    )
    .bind(id)
    .bind(format!("lesson {id}"))
    .bind(format!("body {id}"))
    .bind(technology.iter().map(|v| v.to_string()).collect::<Vec<_>>())
    .execute(pool)
    .await?;
    Ok(())
}

fn ids_of(result: &LessonQueryResult) -> Vec<i64> {
    let mut ids: Vec<i64> = result.lessons.iter().map(|lesson| lesson.id).collect();
    ids.sort_unstable();
    ids
}

#[tokio::test]
#[ignore = "requires ATHANOR_SUBSTRATE_TEST_DATABASE_URL; the lessons table is session-temporary"]
async fn lesson_query_without_keys_sees_keyed_rows_and_keys_only_narrow() -> TestResult {
    // Kills: restoring `AND cardinality(technology_keys) = 0` for an empty key
    // list, or dropping the `cardinality = 0 OR &&` branch for a supplied list.
    let pool = temp_lesson_pool().await?;
    insert_lesson(&pool, 1, false).await?;
    insert_keyed_lesson(&pool, 2, &["react"]).await?;
    insert_keyed_lesson(&pool, 3, &["gdscript"]).await?;

    let bare: LessonQueryParams = serde_json::from_value(serde_json::json!({
        "room": "kodo", "type": "coding"
    }))?;
    assert_eq!(ids_of(&lesson_query(&pool, bare).await?), vec![1, 2, 3]);

    let react: LessonQueryParams = serde_json::from_value(serde_json::json!({
        "room": "kodo", "type": "coding", "technologyKeys": ["react"]
    }))?;
    assert_eq!(ids_of(&lesson_query(&pool, react).await?), vec![1, 2]);
    Ok(())
}

#[tokio::test]
#[ignore = "requires ATHANOR_SUBSTRATE_TEST_DATABASE_URL; the lessons table is session-temporary"]
async fn lesson_query_key_families_match_key_scope() -> TestResult {
    // The SQL half of keys.rs: the same cases `key_scope_reaches_versions_
    // downward_and_never_sideways` pins for `KeyScope::admits`.
    let pool = temp_lesson_pool().await?;
    insert_lesson(&pool, 1, false).await?;
    insert_keyed_lesson(&pool, 2, &["bend-2"]).await?;
    insert_keyed_lesson(&pool, 3, &["bend"]).await?;
    insert_keyed_lesson(&pool, 4, &["bend-1"]).await?;
    insert_keyed_lesson(&pool, 5, &["github-actions"]).await?;

    let cases: [(&str, Vec<i64>); 4] = [
        ("bend", vec![1, 2, 3, 4]),
        ("bend-2", vec![1, 2, 3]),
        ("github", vec![1]),
        ("github-actions", vec![1, 5]),
    ];
    for (key, expected) in cases {
        let params: LessonQueryParams = serde_json::from_value(serde_json::json!({
            "room": "kodo", "type": "coding", "technologyKeys": [key]
        }))?;
        assert_eq!(
            ids_of(&lesson_query(&pool, params).await?),
            expected,
            "{key}"
        );
    }
    Ok(())
}

#[tokio::test]
#[ignore = "requires ATHANOR_SUBSTRATE_TEST_DATABASE_URL; the lessons table is session-temporary"]
async fn lesson_query_ids_return_exactly_the_named_rows() -> TestResult {
    // Kills: dropping the `id = ANY` predicate, or letting eligibility keys
    // still gate a direct lookup.
    let pool = temp_lesson_pool().await?;
    insert_lesson(&pool, 1, false).await?;
    insert_keyed_lesson(&pool, 2, &["react"]).await?;
    insert_keyed_lesson(&pool, 3, &["gdscript"]).await?;

    let direct: LessonQueryParams = serde_json::from_value(serde_json::json!({
        "room": "kodo", "type": "coding", "ids": [3], "technologyKeys": ["react"]
    }))?;
    let result = lesson_query(&pool, direct).await?;
    assert_eq!(ids_of(&result), vec![3]);
    assert_eq!(result.filters.ids, vec![3]);
    Ok(())
}
#[tokio::test]
#[ignore = "requires ATHANOR_SUBSTRATE_TEST_DATABASE_URL; the lessons table is session-temporary"]
async fn lesson_query_limit_controls_primary_rows_and_thread_expansion() -> TestResult {
    let pool = temp_lesson_pool().await?;
    for id in 1..=80 {
        insert_lesson(&pool, id, false).await?;
    }
    let wide: LessonQueryParams = serde_json::from_value(serde_json::json!({
        "room": "kodo", "type": "coding", "limit": 75
    }))?;
    let wide = lesson_query(&pool, wide).await?;
    assert_eq!(wide.lessons.len(), 75);
    assert_eq!(wide.filters.limit, 75);

    sqlx::query("UPDATE lessons SET thread_keys = ARRAY['shared']")
        .execute(&pool)
        .await?;
    sqlx::query("UPDATE lessons SET lesson_tsv = to_tsvector('portuguese', 'anchor') WHERE id = 1")
        .execute(&pool)
        .await?;
    let bounded: LessonQueryParams = serde_json::from_value(serde_json::json!({
        "room": "kodo", "type": "coding", "query": "anchor", "limit": 3
    }))?;
    let bounded = lesson_query(&pool, bounded).await?;
    assert_eq!(bounded.lessons.len(), 3);
    assert_eq!(bounded.lessons[0].id, 1);
    assert!(
        bounded.lessons[1..]
            .iter()
            .all(|row| row.thread_keys == ["shared"])
    );
    Ok(())
}

#[tokio::test]
#[ignore = "requires ATHANOR_SUBSTRATE_TEST_DATABASE_URL; the lessons table is session-temporary"]
async fn lesson_query_exact_ids_default_limit_covers_all_requested_ids() -> TestResult {
    let pool = temp_lesson_pool().await?;
    for id in 1..=75 {
        insert_lesson(&pool, id, false).await?;
    }
    let ids = (1..=75).collect::<Vec<i64>>();
    let request: LessonQueryParams = serde_json::from_value(serde_json::json!({
        "room": "kodo", "type": "coding", "ids": ids
    }))?;
    let result = lesson_query(&pool, request).await?;
    assert_eq!(result.lessons.len(), 75);
    assert_eq!(result.filters.limit, 75);
    assert_eq!(ids_of(&result), ids);
    Ok(())
}

#[tokio::test]
#[ignore = "requires ATHANOR_SUBSTRATE_TEST_DATABASE_URL; tables are session-temporary"]
async fn lesson_query_survives_host_recording_state_without_weakening_settings_validation()
-> TestResult {
    let pool = temp_lesson_pool().await?;
    insert_lesson(&pool, 9, false).await?;
    let digest = "a".repeat(64);
    let recording = serde_json::json!({"mode": "fold", "generation": "preserve-me"});
    for prefix in [
        "orihon_default_",
        "orihon_session_",
        "orihon_folder_status_orihon_session_",
    ] {
        sqlx::query("INSERT INTO room_settings(room_key,key,value) VALUES('kintsu',$1,$2)")
            .bind(format!("{prefix}{digest}"))
            .bind(&recording)
            .execute(&pool)
            .await?;
    }
    let params = || {
        serde_json::from_value::<LessonQueryParams>(serde_json::json!({
            "room": "kintsu", "type": "coding", "ids": [9]
        }))
    };
    let result = lesson_query(&pool, params()?).await?;
    assert_eq!(ids_of(&result), vec![9]);
    assert_eq!(result.lessons[0].lesson, "body 9");
    let preserved: serde_json::Value =
        sqlx::query_scalar("SELECT value FROM room_settings WHERE room_key='kintsu' AND key=$1")
            .bind(format!("orihon_session_{digest}"))
            .fetch_one(&pool)
            .await?;
    assert_eq!(preserved, recording);

    sqlx::query(
        "INSERT INTO room_settings(room_key,key,value) VALUES('kintsu','orihon_unrecognized','null')",
    )
    .execute(&pool)
    .await?;
    assert!(lesson_query(&pool, params()?).await.is_err());
    Ok(())
}

#[tokio::test]
#[ignore = "requires ATHANOR_SUBSTRATE_TEST_DATABASE_URL; the lessons table is session-temporary"]
async fn lesson_delivery_rows_deliver_every_eligible_lesson_once() -> TestResult {
    // Kills: a row cap (the 50-row queries this replaced lost the 51st) and a
    // per-arm union (a lesson eligible three ways arriving three times).
    // red-proof: append ` LIMIT 50` to the delivery SQL, or split its arms
    // into UNION ALL selects.
    let pool = temp_lesson_pool().await?;
    for id in 1..=51 {
        insert_lesson(&pool, id, true).await?;
    }

    sqlx::query("UPDATE lessons SET tags = '{contextual,ttsr-approved}', condition = '{unsafe}'")
        .execute(&pool)
        .await?;

    let rows = lesson_delivery_rows(&pool, "kodo", None).await?;

    assert_eq!(
        rows.iter().map(|row| row.id).collect::<Vec<_>>(),
        (1..=51).collect::<Vec<i64>>()
    );

    Ok(())
}

fn family_ids(rows: &[LessonRecord]) -> Vec<(&str, i64)> {
    rows.iter().map(|row| (row.family.as_str(), row.id)).collect()
}

#[tokio::test]
#[ignore = "requires ATHANOR_SUBSTRATE_TEST_DATABASE_URL; the lessons table is session-temporary"]
async fn lesson_delivery_rows_answer_only_to_this_room_and_the_active_project() -> TestResult {
    // Kills: coding opened past this room (3, 4 leak); a project fence that is
    // raw (9 or 10 lost), absent (11 leaks) or laid on coding (5 lost); a guard
    // without approval or pattern (7, 6 leak); the ast arm dropped (16 lost);
    // the five families opened (15 leaks); an unchecked room.
    // red-proof: drop `AND scope IN ('house', $1)` from the coding arm.
    let pool = temp_lesson_pool().await?;
    sqlx::query(
        "INSERT INTO lessons
             (lesson_key, id, scope, project, always_on, tags, condition, title, lesson)
         SELECT family, id, scope, project, always_on, tags::text[], condition::text[],
                'lesson ' || id, 'body ' || id
         FROM (VALUES
             ('coding',   1, 'house',   NULL,          true,  '{}',              '{}'),
             ('coding',   2, 'kodo',    NULL,          false, '{contextual}',    '{}'),
             ('coding',   3, 'kintsu',  NULL,          true,  '{}',              '{}'),
             ('coding',   4, 'kintsu',  NULL,          false, '{ttsr-approved}', '{unsafe}'),
             ('coding',   5, 'house',   'elsewhere',   false, '{ttsr-approved}', '{unsafe}'),
             ('coding',   6, 'house',   NULL,          false, '{ttsr-approved}', '{}'),
             ('coding',   7, 'house',   NULL,          false, '{}',              '{unsafe}'),
             ('coding',   8, 'house',   NULL,          false, '{}',              '{}'),
             ('project',  9, 'project', 'The Athanor', true,  '{}',              '{}'),
             ('project', 10, 'project', 'the-athanor', false, '{ttsr-approved}', '{unsafe}'),
             ('project', 11, 'project', 'elsewhere',   true,  '{}',              '{}'),
             ('writing', 12, 'house',   NULL,          false, '{contextual}',    '{}'),
             ('design',  13, 'house',   NULL,          false, '{ttsr-approved}', '{unsafe}'),
             ('audio',   14, 'house',   NULL,          true,  '{}',              '{}'),
             ('misc',    15, 'house',   NULL,          true,  '{}',              '{}')
         ) AS seed (family, id, scope, project, always_on, tags, condition)",
    )
    .execute(&pool)
    .await?;
    insert_trigger_lesson(&pool, 16, &[], &["$A.unwrap()"], &["ttsr-approved"]).await?;

    let inside = lesson_delivery_rows(&pool, "kodo", Some("The Athanor")).await?;

    assert_eq!(
        family_ids(&inside),
        vec![
            ("audio", 14),
            ("coding", 1),
            ("coding", 2),
            ("coding", 5),
            ("coding", 16),
            ("design", 13),
            ("project", 9),
            ("project", 10),
            ("writing", 12),
        ]
    );

    let outside = lesson_delivery_rows(&pool, "kodo", None).await?;

    assert_eq!(
        family_ids(&outside),
        vec![
            ("audio", 14),
            ("coding", 1),
            ("coding", 2),
            ("coding", 5),
            ("coding", 16),
            ("design", 13),
            ("writing", 12),
        ]
    );

    assert!(lesson_delivery_rows(&pool, "Kodo", None).await.is_err());

    Ok(())
}
