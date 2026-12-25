//! Only these frozen v0.7.x and installed v1 identifiers can enter SQL structure.
use anyhow::{Context, Result, ensure};
use sqlx::PgConnection;
use std::collections::BTreeSet;

pub const SOURCE: &str = "
    anamnesis anamnesis_reps crane_dead_letters crane_outbox crane_receipts design_documents
    docket.goals docket.quest_acceptance_items docket.quest_attempts docket.quest_dependencies
    docket.quest_events docket.quest_receipts docket.quests docket.room_capabilities
    giga_candidate_sources giga_candidates giga_event_attempts giga_event_replays giga_event_sources
    giga_events giga_review_resonances giga_reviews giga_turn_identities giga_window_replacements
    hallway_allowed_rooms hallway_channels hallway_knock_policies hallway_knocks hallway_messages
    hallway_notifications hallway_presences hallway_room_state hallway_threads
    insula.log insula.log_tombstones insula.retention_receipts insula.transitions
    insula.transitions_daily insula.vitals_minute lesson_trigger_events lessons memories
    memory_amendments memory_chunks memory_cluster_members memory_clusters memory_thread_refs
    named_entities operators orihon orihon_cursor orihon_folds orihon_jobs orihon_live
    orihon_nodes orihon_prefixes orihon_units orihon_views presence_sessions
    restart.intent_events restart.intent_instances restart.intents restart.principal_capabilities
    restart.successor_proofs room_settings schema_migrations semantic_vocabulary spell_casts
    spell_eval_runs spell_tier_chains spellbook_pages spells spirit_texts spirits thread_event_archive
    thread_event_links thread_events threads units worker_lifecycle.books worker_lifecycle.dispositions
    worker_lifecycle.entries worker_lifecycle.instance_admissions worker_lifecycle.instances
    worker_lifecycle.operations worker_lifecycle.requests worker_lifecycle.retained worker_lifecycle.swarms";

pub const TARGET: &str = "
    active_boat_paths akasha_embeddings boat_inbox crane_dead_letters crane_outbox design_documents
    docket_attempts docket_capabilities docket_events docket_goals docket_items docket_progress
    docket_quests docket_verdicts giga_candidates giga_event_attempts giga_events giga_promotion_targets
    giga_reviews giga_turn_identities hallway_channels hallway_knock_admission hallway_knocks
    hallway_members hallway_messages insula_observations insula_transition_houses insula_transitions
    insula_transitions_daily lesson_trigger_events lessons memories memory_amendments named_entities
    operators orihon_nodes orihon_units paper_boats restart_capabilities restart_intent_events
    restart_intents room_settings spell_casts spell_eval_runs spell_tier_chains spellbook_pages
    spells spirit_texts spirits units worker_instances worker_swarms";

pub const SNAPSHOT: &str = "import_source import_archive";

// PostgreSQL resolves socket paths, DNS aliases, port overrides and database defaults
// before we compare the actual cluster/database pairs. Fail closed without EXECUTE.
pub async fn identity(conn: &mut PgConnection) -> sqlx::Result<String> {
    sqlx::query_scalar(
        "SELECT system_identifier::text || ':' || d.oid::text
        FROM pg_catalog.pg_control_system() CROSS JOIN pg_catalog.pg_database d
        WHERE d.datname=current_database()",
    )
    .fetch_one(conn)
    .await
}

async fn tables(conn: &mut PgConnection, target: bool) -> sqlx::Result<BTreeSet<String>> {
    let rows = sqlx::query_scalar::<_, String>(
        "SELECT CASE WHEN n.nspname='public'
        THEN quote_ident(c.relname) ELSE format('%I.%I',n.nspname,c.relname) END
        FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace
        WHERE c.relkind IN ('r','p','f','m') AND n.nspname !~ '^pg_'
          AND n.nspname <> 'information_schema'
          AND NOT ($1 AND n.nspname='proof' AND c.relname IN ('v1_tables','baseline'))",
    )
    .bind(target)
    .fetch_all(conn)
    .await?;
    Ok(rows.into_iter().collect())
}

pub async fn check_source(conn: &mut PgConnection) -> Result<()> {
    let lineage = sqlx::query_scalar::<_, bool>(
        "SELECT current_setting('transaction_read_only')='on'
        AND current_setting('transaction_isolation')='repeatable read'
        AND ARRAY(SELECT version FROM public.schema_migrations ORDER BY version)
            = ARRAY(SELECT generate_series(1,53))",
    )
    .fetch_one(&mut *conn)
    .await
    .context("cannot read legacy migration ledger")?;
    let actual = tables(conn, false)
        .await
        .context("cannot inspect source tables")?;

    ensure!(
        lineage,
        "expected read-only snapshot of migrations 1 through 53"
    );
    ensure!(
        actual
            .iter()
            .map(String::as_str)
            .eq(SOURCE.split_whitespace()),
        "unexpected legacy table set; refusing incomplete snapshot"
    );

    Ok(())
}

pub async fn lock_target(conn: &mut PgConnection, idempotent: bool) -> Result<bool> {
    // Serialize importers before testing emptiness. Hold writers out until the checkpoint commits.
    let names = TARGET.split_whitespace().collect::<Vec<_>>();
    let lock = format!("LOCK TABLE {} IN SHARE ROW EXCLUSIVE MODE", names.join(","));
    sqlx::query(&lock)
        .execute(&mut *conn)
        .await
        .context("cannot lock installed v1 tables")?;
    let actual = tables(conn, true)
        .await
        .context("cannot inspect target tables")?;
    let replay = actual.contains("import_checkpoint");
    let mut expected: BTreeSet<&str> = names.iter().copied().collect();

    if replay {
        ensure!(
            idempotent,
            "non-empty target; checkpoint verification requires --idempotent"
        );
        expected.extend(SNAPSHOT.split_whitespace());
        expected.insert("import_checkpoint");
        sqlx::query("LOCK TABLE import_source, import_archive, import_checkpoint IN SHARE MODE")
            .execute(&mut *conn)
            .await
            .context("cannot lock import checkpoint")?;
    }
    ensure!(
        actual.iter().map(String::as_str).eq(expected),
        "target is not a fresh or checkpointed installed v1 House"
    );

    // The frozen installed schema has 76 regular and 3 deferred constraint triggers.
    let intact = sqlx::query_scalar::<_, bool>(
        "SELECT current_setting('session_replication_role')='origin'
        AND count(*) FILTER (WHERE NOT t.tgisinternal)=79 AND bool_and(t.tgenabled='O')
        FROM pg_trigger t JOIN pg_class c ON c.oid=t.tgrelid
        WHERE c.relnamespace='public'::regnamespace",
    )
    .fetch_one(&mut *conn)
    .await
    .context("cannot inspect installed v1 triggers")?;

    ensure!(intact, "installed v1 triggers missing or disabled");

    if !replay {
        for name in names {
            let used =
                sqlx::query_scalar::<_, bool>(&format!("SELECT EXISTS (TABLE public.{name})"))
                    .fetch_one(&mut *conn)
                    .await
                    .context("cannot establish target emptiness")?;

            ensure!(!used, "non-empty target table: {name}");
        }
    }

    Ok(replay)
}
