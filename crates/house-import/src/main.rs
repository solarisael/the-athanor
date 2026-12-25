//! One read-only legacy snapshot, one atomic installation into an empty v1 House.
mod catalog;
mod receipt;
mod sequences;
mod stage;

use anyhow::{Context, Result, ensure};
use receipt::ImportReceipt;
use sqlx::{Connection, PgConnection};
use std::{env, io::Write, process::ExitCode};

#[tokio::main]
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            // Server details may quote arbitrary data. Publish our context and SQLSTATE only.
            let mut message = error.to_string();

            if let Some(sqlx::Error::Database(db)) = error.downcast_ref::<sqlx::Error>()
                && let Some(code) = db.code()
            {
                message.push_str(&format!(" (SQLSTATE {code})"));
            }
            eprintln!("athanor-import: {}", protocol::redact_secrets(&message));
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let idempotent = match args.next() {
        None => false,
        Some(arg) if arg == "--idempotent" && args.next().is_none() => true,
        _ => anyhow::bail!(
            "usage: athanor-import [--idempotent]; set ATHANOR_IMPORT_SOURCE_URL and ATHANOR_IMPORT_TARGET_URL"
        ),
    };
    let source_url =
        env::var("ATHANOR_IMPORT_SOURCE_URL").context("missing ATHANOR_IMPORT_SOURCE_URL")?;
    let target_url =
        env::var("ATHANOR_IMPORT_TARGET_URL").context("missing ATHANOR_IMPORT_TARGET_URL")?;

    ensure!(
        source_url != target_url,
        "source and target are the same database"
    );

    let mut source = connect(&source_url)
        .await
        .context("cannot open source database")?;
    sqlx::query(
        "SET SESSION CHARACTERISTICS AS TRANSACTION READ ONLY, ISOLATION LEVEL REPEATABLE READ",
    )
    .execute(&mut source)
    .await
    .context("cannot enforce read-only source")?;

    let mut target = connect(&target_url)
        .await
        .context("cannot open target database")?;
    sqlx::query("SET SESSION CHARACTERISTICS AS TRANSACTION ISOLATION LEVEL READ COMMITTED")
        .execute(&mut target)
        .await
        .context("cannot establish target isolation")?;

    let receipt = import(&mut source, &mut target, idempotent).await?;

    let mut stdout = std::io::stdout().lock();
    serde_json::to_writer(&mut stdout, &receipt).context("committed; cannot write receipt")?;
    writeln!(stdout).context("committed; cannot finish receipt")
}

async fn connect(url: &str) -> Result<PgConnection> {
    let endpoint = url::Url::parse(url)?;
    let explicit_host = endpoint.host().is_some()
        || endpoint
            .query_pairs()
            .any(|(key, value)| key == "host" && !value.is_empty());

    ensure!(
        matches!(endpoint.scheme(), "postgres" | "postgresql"),
        "expected PostgreSQL URL"
    );
    ensure!(
        explicit_host && !endpoint.path().trim_matches('/').is_empty(),
        "host and database required"
    );

    let mut conn = PgConnection::connect(url).await?;
    sqlx::raw_sql(
        "SET search_path=public; SET TIME ZONE 'UTC'; SET bytea_output=hex;
                   SET row_security=off; SET extra_float_digits=3; SET DateStyle='ISO, YMD';
                   SET lock_timeout='10s'; SET client_min_messages=error",
    )
    .execute(&mut conn)
    .await?;
    Ok(conn)
}

async fn import(
    source: &mut PgConnection,
    target: &mut PgConnection,
    idempotent: bool,
) -> Result<ImportReceipt> {
    let mut source = source
        .begin()
        .await
        .context("cannot start source snapshot")?;
    let mut target = target
        .begin()
        .await
        .context("cannot start target transaction")?;
    let source_identity = catalog::identity(&mut source)
        .await
        .context("cannot identify source database")?;
    let target_identity = catalog::identity(&mut target)
        .await
        .context("cannot identify target database")?;

    ensure!(
        source_identity != target_identity,
        "source and target are the same database"
    );

    let extras = catalog::check_source(&mut source).await?;
    let floors = sequences::source_floors(&mut source).await?;
    let replay = catalog::lock_target(&mut target, idempotent).await?;
    let source_tables = receipt::measure(&mut source, catalog::SOURCE).await?;

    if !replay {
        stage::copy_snapshot(&mut source, &mut target, &source_tables).await?;
    }

    source
        .commit()
        .await
        .context("cannot finish source snapshot")?;

    if !replay {
        stage::apply(&mut target, &floors).await?;
    }

    let receipt = ImportReceipt::capture(
        &mut target,
        source_identity,
        target_identity,
        source_tables,
        extras,
        floors,
    )
    .await?;
    receipt.checkpoint(&mut target, replay).await?;
    target
        .commit()
        .await
        .context("target commit not confirmed; verify with --idempotent")?;

    Ok(receipt)
}
