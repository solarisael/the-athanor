use akasha::{
    Config, EmbeddingMode, explain_content_lane_for_test, migrations::run_migrations, recall,
};
use hearth::{OperatorKey, RecallRequest, RoomKey};
use serde_json::Value;
use sqlx::{
    PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use uuid::Uuid;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

const ROOM: &str = "recall-plan-proof";
const READER: &str = "keeper";

fn test_config() -> Config {
    Config {
        database_url: String::new(),
        embed_url: None,
        embed_model: "disabled".into(),
        embed_dimension: 2048,
        embedding_mode: EmbeddingMode::DisabledForTest,
        giga_source_ledger_dir: None,
        giga_source_room: None,
        house_tz: "America/Sao_Paulo".into(),
        nats_url: None,
    }
}

#[tokio::test]
#[ignore = "requires ATHANOR_SUBSTRATE_TEST_DATABASE_URL and an isolated PostgreSQL schema"]
async fn scoped_content_lane_plans_parallel_workers() -> TestResult {
    let options: PgConnectOptions = std::env::var("ATHANOR_SUBSTRATE_TEST_DATABASE_URL")?.parse()?;
    let database = options
        .get_database()
        .expect("explicit test database")
        .to_ascii_lowercase();
    let base = std::env::var("ATHANOR_SUBSTRATE_TEST_SCHEMA")?;
    let nonce = Uuid::new_v4().simple().to_string();
    let schema = format!("{base}_{}", &nonce[..16]);

    assert!(
        database.contains("test") && !database.contains("solarisael"),
        "refusing a non-test or live database"
    );
    assert!(
        schema.starts_with("solarisael_tuner_test_")
            && schema.len() <= 63
            && schema
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_'),
        "invalid isolated test schema: {schema}"
    );

    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await?;
    sqlx::query(&format!("CREATE SCHEMA {schema}"))
        .execute(&pool)
        .await?;
    let proof = seeded_content_plan(&pool, &schema).await;
    let cleanup = sqlx::query(&format!("DROP SCHEMA {schema} CASCADE"))
        .execute(&pool)
        .await;
    pool.close().await;

    let (short_plan, long_plan) = proof?;
    cleanup?;

    for (label, plan) in [("short_2_term", &short_plan), ("long_24_term", &long_plan)] {
        let root = &plan[0]["Plan"];
        let has_parallel_workers = plan_matches(root, |node| {
            node["Node Type"] == "Gather"
                && node["Workers Planned"].as_u64().is_some_and(|n| n > 0)
        });
        let is_scoped_scan = |node: &Value| {
            node["Relation Name"] == "memories"
                && node["Filter"]
                    .as_str()
                    .is_some_and(|filter| filter.contains("operator") && filter.contains("scope"))
        };
        let has_scope_scan = plan_matches(root, is_scoped_scan);
        let has_scope_subplan = plan_matches(root, |node| {
            is_scoped_scan(node)
                && plan_matches(node, |child| child["Parent Relationship"] == "SubPlan")
        });

        assert!(
            has_parallel_workers && has_scope_scan && !has_scope_subplan,
            "{label}: expected a scoped memories scan with no SubPlan and a Gather with planned workers; \
             Gather with workers: {has_parallel_workers}, scoped scan: {has_scope_scan}, \
             scope SubPlan: {has_scope_subplan}\n{plan:#}"
        );
    }
    Ok(())
}

fn plan_matches(plan: &Value, predicate: impl Fn(&Value) -> bool + Copy) -> bool {
    predicate(plan)
        || plan["Plans"]
            .as_array()
            .is_some_and(|children| children.iter().any(|child| plan_matches(child, predicate)))
}

async fn seeded_content_plan(pool: &PgPool, schema: &str) -> TestResult<(Value, Value)> {
    sqlx::query(&format!("SET search_path TO {schema}, public"))
        .execute(pool)
        .await?;
    run_migrations(pool).await?;
    sqlx::raw_sql(
        "INSERT INTO units (path, display_name) VALUES
           ('harbor', 'Harbor'), ('harbor.docks', 'Docks');
         INSERT INTO operators (key, display_name, unit, rank) VALUES
           ('keeper', 'Keeper', 'harbor', 10), ('crew', 'Crew', 'harbor.docks', 1);",
    )
    .execute(pool)
    .await?;
    sqlx::query(
        "WITH seeded AS (
           INSERT INTO memories (room, type, source_path, body, operator, scope)
           SELECT $1, 'memory', 'harbor/watch-' || n || '.md',
                  format('Watch %s. %s The crew recorded the weather, checked the tide and handed off to the next watch.', n,
                    CASE WHEN n % 32 = 0 THEN 'The lighthouse beacon was lit.'
                         WHEN n % 2 = 0 THEN 'A cargo boat docked at high tide.'
                         ELSE 'The ferry left for the island.' END),
                  'crew', 'up'
           FROM generate_series(1, 4096) AS n
           RETURNING id, body
         )
         INSERT INTO memory_chunks (memory_id, chunk_index, body, char_start, char_end)
         SELECT id, 0, body, 0, char_length(body) FROM seeded",
    )
    .bind(ROOM)
    .execute(pool)
    .await?;

    // Adversarial private row: matches all 24 terms at sim = 1.0, must NEVER
    // appear for `keeper`, and MUST appear for `crew` (its own writer).
    let long_query = "lighthouse beacon weather tide cargo boat ferry island harbor docks lantern foghorn compass chart anchor buoy pier mooring jetty breakwater signal sextant barometer chronometer";
    let private_body = format!("CONFIDENTIAL CANARY: {long_query}");
    let private_id: i64 = sqlx::query_scalar(
        "WITH ins AS (
           INSERT INTO memories (room, type, source_path, body, operator, scope)
           VALUES ($1, 'memory', 'harbor/private-secret.md', $2, 'crew', 'private')
           RETURNING id, body
         ), chunk AS (
           INSERT INTO memory_chunks (memory_id, chunk_index, body, char_start, char_end)
           SELECT id, 0, body, 0, char_length(body) FROM ins
         )
         SELECT id FROM ins",
    )
    .bind(ROOM)
    .bind(&private_body)
    .fetch_one(pool)
    .await?;

    sqlx::raw_sql("ANALYZE memories; ANALYZE memory_chunks; ANALYZE operators;")
        .execute(pool)
        .await?;

    let short_plan = explain_content_lane_for_test(
        pool,
        "lighthouse beacon",
        &[ROOM.to_owned()],
        READER,
        0.3,
        Some(8),
        &["%lighthouse%".to_owned(), "%beacon%".to_owned()],
        origami::boats::MEMORY_KIND,
    )
    .await?;

    let long_patterns: Vec<String> = long_query
        .split_whitespace()
        .map(|w| format!("%{w}%"))
        .collect();
    assert_eq!(long_patterns.len(), 24);
    let long_plan = explain_content_lane_for_test(
        pool,
        long_query,
        &[ROOM.to_owned()],
        READER,
        0.3,
        Some(8),
        &long_patterns,
        origami::boats::MEMORY_KIND,
    )
    .await?;

    // Verify operator scope enforcement across the two-stage content lane on a
    // 24-term query: `keeper` must never see `crew`'s private sim=1.0 row,
    // while `crew` must see it at ws=1.0.
    let cfg = test_config();
    let keeper_req = RecallRequest::new(
        RoomKey::new(ROOM)?,
        long_query.into(),
        8,
        0.4,
        8,
        0.15,
    )?
    .with_operator(Some(OperatorKey::new(READER)?));
    let keeper_res = recall(pool, &cfg, keeper_req, None).await?;
    assert!(
        !keeper_res.content_chunks.is_empty(),
        "control: keeper must receive visible up-scoped chunks for the 24-term query"
    );
    assert!(
        keeper_res
            .content_chunks
            .iter()
            .all(|chunk| chunk["memory_id"].as_i64() != Some(private_id)),
        "scope breach: keeper saw crew's private row {private_id} in 24-term content lane"
    );

    let crew_req = RecallRequest::new(
        RoomKey::new(ROOM)?,
        long_query.into(),
        8,
        0.4,
        8,
        0.30,
    )?
    .with_operator(Some(OperatorKey::new("crew")?));
    let crew_res = recall(pool, &cfg, crew_req, None).await?;
    assert_eq!(
        crew_res
            .content_chunks
            .first()
            .and_then(|chunk| chunk["memory_id"].as_i64()),
        Some(private_id),
        "control: crew must see its own private row ranked #1 for the 24-term query"
    );

    Ok((short_plan, long_plan))
}
