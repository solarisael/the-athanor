//! Tree-bound evidence shared by the CLI and both Host stores.

mod card;
pub use card::Card;
pub mod policy;
pub use proof_tree::{Snapshot, Target, snapshot, worktree_sha};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Pass,
    Fail,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub repo_key: String,
    pub git_tree_sha: String,
    pub proof_kind: String,
    pub verdict: Verdict,
    pub command: String,
    pub surface: Option<String>,
    pub exit_code: Option<i32>,
    pub artifact_paths: Vec<String>,
    pub base_commit_sha: String,
    pub base_tree_sha: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct Receipt {
    #[serde(flatten)]
    pub record: Record,
    pub red_to_green: bool,
    pub recorded_at: DateTime<Utc>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Query {
    pub repo_key: String,
    pub git_tree_sha: String,
    pub base_commit_sha: Option<String>,
}

fn check_sha(value: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        matches!(value.len(), 40 | 64)
            && value
                .bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
        "expected a full lowercase Git object ID"
    );
    Ok(())
}

fn check_repo(repo: &str) -> anyhow::Result<()> {
    // Both stores accept the same text domain and fit the PostgreSQL composite key.
    anyhow::ensure!(
        !repo.trim().is_empty() && repo.len() <= 2048 && !repo.contains('\0'),
        "invalid repository identity"
    );
    Ok(())
}

impl Query {
    pub fn validate(&self) -> anyhow::Result<()> {
        check_repo(&self.repo_key)?;
        check_sha(&self.git_tree_sha)?;
        self.base_commit_sha.as_deref().map(check_sha).transpose()?;
        Ok(())
    }
}

impl Record {
    pub fn validate(&self) -> anyhow::Result<()> {
        check_repo(&self.repo_key)?;
        check_sha(&self.git_tree_sha)?;
        check_sha(&self.base_tree_sha)?;
        check_sha(&self.base_commit_sha)?;
        anyhow::ensure!(
            (1..=128).contains(&self.proof_kind.len())
                && self
                    .proof_kind
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(&c)),
            "invalid proof kind"
        );
        let mut text = std::iter::once(&self.command)
            .chain(&self.surface)
            .chain(&self.artifact_paths);
        anyhow::ensure!(
            text.all(|s| !s.contains('\0')),
            "proof fields cannot contain NUL"
        );
        anyhow::ensure!(
            self.verdict == Verdict::Fail || self.exit_code.unwrap_or_default() == 0,
            "a passing receipt cannot have a nonzero exit code"
        );
        Ok(())
    }
}
