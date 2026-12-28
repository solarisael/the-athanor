//! Latest Host-stamped proof receipts for each repository, tree and proof kind.

mod postgres;
mod vault;

use anyhow::{Context, Result};
use chrono::{SubsecRound, Utc};
use proof_gate::{Query, Receipt, Record, Verdict};
use sqlx::PgPool;
use std::{path::PathBuf, sync::Arc};

pub const INSTALL_SQL: &str = include_str!("../sql/install.sql");

#[derive(Clone)]
pub struct Store(Backend);

#[derive(Clone)]
enum Backend {
    Postgres(PgPool),
    Vault(Arc<PathBuf>),
}

impl Store {
    pub fn postgres(pool: PgPool) -> Self {
        Self(Backend::Postgres(pool))
    }

    pub fn vault(root: PathBuf) -> Self {
        Self(Backend::Vault(Arc::new(root.join(".proof-receipts"))))
    }

    /// Replace the latest receipt. A dispatched Vault write runs to completion even if
    /// the caller is cancelled; the blocking task owns its lock through publication.
    pub async fn record(&self, record: Record) -> Result<Receipt> {
        match &self.0 {
            Backend::Postgres(pool) => postgres::record(pool, record).await,
            Backend::Vault(directory) => {
                let directory = Arc::clone(directory);
                tokio::task::spawn_blocking(move || vault::record(&directory, record)).await?
            }
        }
        .context("recording proof receipt")
    }

    /// Return the latest receipts for the exact repository and target tree in kind order.
    /// A base commit filter excludes nonmatching latest receipts, not older replacements.
    pub async fn query(&self, query: Query) -> Result<Vec<Receipt>> {
        match &self.0 {
            Backend::Postgres(pool) => postgres::query(pool, query).await,
            Backend::Vault(directory) => {
                let directory = Arc::clone(directory);
                tokio::task::spawn_blocking(move || vault::query(&directory, query)).await?
            }
        }
        .context("querying proof receipts")
    }
}

fn needs_base(record: &Record) -> bool {
    record.verdict == Verdict::Pass && record.git_tree_sha != record.base_tree_sha
}

fn stamp(record: Record, red_to_green: bool) -> Receipt {
    Receipt {
        record,
        red_to_green,
        // PostgreSQL stores microseconds. Return and persist the same value on both backends.
        recorded_at: Utc::now().trunc_subsecs(6),
    }
}
