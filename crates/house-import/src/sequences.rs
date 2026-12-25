use anyhow::{Context, Result, ensure};
use serde::Serialize;
use sqlx::PgConnection;
use std::collections::BTreeMap;

#[derive(Serialize, sqlx::FromRow)]
pub struct Watermark {
    last_value: i64,
    is_called: bool,
}

const OWNERS: &[(&str, &str)] = &[
    ("crane_outbox", "outbox_id"),
    ("design_documents", "id"),
    ("docket_attempts", "attempt_id"),
    ("docket_events", "event_id"),
    ("docket_goals", "goal_id"),
    ("docket_items", "item_id"),
    ("docket_progress", "progress_id"),
    ("docket_quests", "quest_id"),
    ("giga_candidates", "candidate_id"),
    ("giga_events", "event_id"),
    ("giga_reviews", "review_id"),
    ("hallway_messages", "sequence"),
    ("insula_transitions", "id"),
    ("lesson_trigger_events", "id"),
    ("lessons", "id"),
    ("memories", "id"),
    ("memory_amendments", "id"),
    ("named_entities", "id"),
    ("restart_intent_events", "sequence"),
    ("spirit_texts", "id"),
];

// RESTART rewrites sequence storage transactionally. Do it before the first trigger
// calls nextval as well as after explicit IDs land, so a late failure rolls back both.
pub async fn restart(conn: &mut PgConnection) -> Result<()> {
    for (table, column) in OWNERS {
        let sql = format!("SELECT greatest(1, max({column}) + 1) FROM public.{table}");
        let next = sqlx::query_scalar::<_, i64>(&sql)
            .fetch_one(&mut *conn)
            .await
            .with_context(|| format!("cannot advance {table}.{column}"))?;
        let restart = format!("ALTER SEQUENCE public.{table}_{column}_seq RESTART WITH {next}");
        sqlx::query(&restart)
            .execute(&mut *conn)
            .await
            .with_context(|| format!("cannot restart {table}.{column}"))?;
    }

    Ok(())
}

pub async fn measure(conn: &mut PgConnection) -> Result<BTreeMap<String, Watermark>> {
    let total = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM pg_sequences WHERE schemaname !~ '^pg_'",
    )
    .fetch_one(&mut *conn)
    .await
    .context("cannot inspect target sequences")?;

    ensure!(
        total == OWNERS.len() as i64,
        "unexpected target sequence set"
    );

    let mut result = BTreeMap::new();
    for (table, column) in OWNERS {
        let name = format!("{table}_{column}_seq");
        let sql = format!(
            "SELECT s.last_value, s.is_called FROM public.{name} s
            JOIN pg_sequence p ON p.seqrelid='public.{name}'::regclass
            WHERE pg_get_serial_sequence('public.{table}', '{column}')::regclass=p.seqrelid
              AND p.seqincrement=1 AND NOT p.seqcycle"
        );
        let value = sqlx::query_as::<_, Watermark>(&sql)
            .fetch_one(&mut *conn)
            .await
            .with_context(|| format!("missing or altered sequence {name}"))?;
        result.insert(name, value);
    }

    Ok(result)
}
