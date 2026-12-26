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
    ("anamnesis", "id"),
    ("anamnesis_reps", "id"),
    ("crane_outbox", "outbox_id"),
    ("design_documents", "id"),
    ("docket_attempts", "attempt_id"),
    ("docket_events", "event_id"),
    ("docket_goals", "goal_id"),
    ("docket_items", "item_id"),
    ("docket_progress", "progress_id"),
    ("docket_quests", "quest_id"),
    ("familiar_notes", "id"),
    ("familiar_proposals", "proposal_id"),
    ("giga_candidates", "candidate_id"),
    ("giga_events", "event_id"),
    ("giga_reviews", "review_id"),
    ("hallway_messages", "sequence"),
    ("insula_transitions", "id"),
    ("lesson_trigger_events", "id"),
    ("lessons", "id"),
    ("memories", "id"),
    ("memory_amendments", "id"),
    ("memory_thread_members", "id"),
    ("memory_thread_refs", "id"),
    ("memory_threads", "id"),
    ("named_entities", "id"),
    ("restart_intent_events", "sequence"),
    ("spirit_texts", "id"),
    ("worker_notebooks", "entry_id"),
];

pub type Floors = BTreeMap<&'static str, i64>;

/// Keep gaps left by deleted rows and by IDs consumed without a commit. The
/// references table was renamed in migration 6; look up its owned sequence.
pub async fn source_floors(source: &mut PgConnection) -> Result<Floors> {
    let mut floors = Floors::new();
    for (legacy, target) in [
        ("anamnesis", "anamnesis"),
        ("anamnesis_reps", "anamnesis_reps"),
        ("threads", "memory_threads"),
        ("thread_events", "memory_thread_members"),
        ("memory_thread_refs", "memory_thread_refs"),
    ] {
        let sequence: String = sqlx::query_scalar(
            "SELECT format('public.%I', c.relname) FROM pg_catalog.pg_class c
             JOIN pg_catalog.pg_sequence s ON s.seqrelid = c.oid
             WHERE c.oid=pg_get_serial_sequence($1,'id')::regclass
               AND c.relnamespace='public'::regnamespace AND s.seqincrement=1 AND NOT s.seqcycle",
        )
        .bind(format!("public.{legacy}"))
        .fetch_one(&mut *source)
        .await
        .with_context(|| format!("missing or altered {legacy} sequence"))?;
        let query = format!(
            "SELECT greatest(last_value + is_called::int,
            (SELECT max(id)+1 FROM ONLY public.{legacy})) FROM {sequence}"
        );
        let next = sqlx::query_scalar(&query)
            .fetch_one(&mut *source)
            .await
            .with_context(|| format!("cannot read {legacy} sequence"))?;
        floors.insert(target, next);
    }
    Ok(floors)
}

// RESTART rewrites sequence storage transactionally. Do it before the first trigger
// calls nextval as well as after explicit IDs land, so a late failure rolls back both.
pub async fn restart(conn: &mut PgConnection, floors: &Floors) -> Result<()> {
    for (table, column) in OWNERS {
        // A departed membership keeps its ID in the thread archive, which rejects a reused one.
        let departed = if *table == "memory_thread_members" {
            ", (SELECT max(member_id) + 1 FROM public.memory_thread_archive)"
        } else {
            ""
        };
        let sql = format!("SELECT greatest(1, max({column}) + 1{departed}) FROM public.{table}");
        let next = sqlx::query_scalar::<_, i64>(&sql)
            .fetch_one(&mut *conn)
            .await
            .with_context(|| format!("cannot advance {table}.{column}"))?;
        let next = next.max(floors.get(table).copied().unwrap_or(1));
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
