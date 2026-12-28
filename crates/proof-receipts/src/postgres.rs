use anyhow::Result;
use chrono::{DateTime, Utc};
use proof_gate::{Query, Receipt, Record, Verdict};
use sqlx::{PgConnection, PgPool};

pub(super) async fn record(pool: &PgPool, record: Record) -> Result<Receipt> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
        .execute(&mut *tx)
        .await?;

    // Serialize base reads and target writes for the same repo, including absent rows.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('proof_receipts:' || $1, 0))")
        .bind(&record.repo_key)
        .execute(&mut *tx)
        .await?;

    let red_to_green = super::needs_base(&record) && base_failed(&mut tx, &record).await?;
    let receipt = super::stamp(record, red_to_green);
    upsert(&mut tx, &receipt).await?;
    tx.commit().await?;
    Ok(receipt)
}

async fn base_failed(tx: &mut PgConnection, record: &Record) -> Result<bool> {
    let failed = sqlx::query_scalar(
        "SELECT verdict = 'fail' FROM proof_receipts
         WHERE repo_key = $1 AND git_tree_sha = $2 AND proof_kind = $3",
    )
    .bind(&record.repo_key)
    .bind(&record.base_tree_sha)
    .bind(&record.proof_kind)
    .fetch_optional(tx)
    .await?;
    Ok(failed.unwrap_or(false))
}

async fn upsert(tx: &mut PgConnection, receipt: &Receipt) -> Result<()> {
    let record = &receipt.record;
    sqlx::query(
        "INSERT INTO proof_receipts (repo_key, git_tree_sha, proof_kind, verdict, command, surface,
             exit_code, artifact_paths, base_commit_sha, base_tree_sha, red_to_green, recorded_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
         ON CONFLICT (repo_key, git_tree_sha, proof_kind) DO UPDATE SET
             verdict = excluded.verdict, command = excluded.command, surface = excluded.surface,
             exit_code = excluded.exit_code, artifact_paths = excluded.artifact_paths,
             base_commit_sha = excluded.base_commit_sha, base_tree_sha = excluded.base_tree_sha,
             red_to_green = excluded.red_to_green, recorded_at = excluded.recorded_at",
    )
    .bind(&record.repo_key)
    .bind(&record.git_tree_sha)
    .bind(&record.proof_kind)
    .bind(match record.verdict {
        Verdict::Pass => "pass",
        Verdict::Fail => "fail",
    })
    .bind(&record.command)
    .bind(record.surface.as_deref())
    .bind(record.exit_code)
    .bind(&record.artifact_paths)
    .bind(&record.base_commit_sha)
    .bind(&record.base_tree_sha)
    .bind(receipt.red_to_green)
    .bind(receipt.recorded_at)
    .execute(tx)
    .await?;
    Ok(())
}

pub(super) async fn query(pool: &PgPool, query: Query) -> Result<Vec<Receipt>> {
    let rows = sqlx::query_as::<_, Row>(
        "SELECT repo_key, git_tree_sha, proof_kind, verdict = 'pass' AS passed, command, surface, exit_code,
             artifact_paths, base_commit_sha, base_tree_sha, red_to_green, recorded_at
         FROM proof_receipts WHERE repo_key = $1 AND git_tree_sha = $2
             AND ($3::text IS NULL OR base_commit_sha = $3)
         ORDER BY proof_kind COLLATE \"C\"",
    )
    .bind(query.repo_key)
    .bind(query.git_tree_sha)
    .bind(query.base_commit_sha)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(Receipt::from).collect())
}

#[derive(sqlx::FromRow)]
struct Row {
    repo_key: String,
    git_tree_sha: String,
    proof_kind: String,
    passed: bool,
    command: String,
    surface: Option<String>,
    exit_code: Option<i32>,
    artifact_paths: Vec<String>,
    base_commit_sha: String,
    base_tree_sha: String,
    red_to_green: bool,
    recorded_at: DateTime<Utc>,
}

impl From<Row> for Receipt {
    fn from(row: Row) -> Self {
        Self {
            record: Record {
                repo_key: row.repo_key,
                git_tree_sha: row.git_tree_sha,
                proof_kind: row.proof_kind,
                verdict: if row.passed {
                    Verdict::Pass
                } else {
                    Verdict::Fail
                },
                command: row.command,
                surface: row.surface,
                exit_code: row.exit_code,
                artifact_paths: row.artifact_paths,
                base_commit_sha: row.base_commit_sha,
                base_tree_sha: row.base_tree_sha,
            },
            red_to_green: row.red_to_green,
            recorded_at: row.recorded_at,
        }
    }
}
