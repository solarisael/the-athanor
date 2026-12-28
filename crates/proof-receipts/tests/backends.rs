use anyhow::Result;
use proof_gate::{Query, Record, Verdict};
use proof_receipts::{INSTALL_SQL, Store};
use sqlx::PgPool;

const REPO: &str = "../source/one";
const OTHER_REPO: &str = "../source/two";

fn record(repo: &str, tree: &str, kind: &str, verdict: Verdict) -> Record {
    Record {
        repo_key: repo.into(),
        git_tree_sha: tree.into(),
        proof_kind: kind.into(),
        verdict,
        command: "cargo test --test behavior".into(),
        surface: Some("rust".into()),
        exit_code: Some(i32::from(verdict == Verdict::Fail)),
        artifact_paths: vec![".proof/test output.log".into()],
        base_commit_sha: "base-commit".into(),
        base_tree_sha: "base-tree".into(),
    }
}

fn query(repo: &str, tree: &str, base_commit: Option<&str>) -> Query {
    Query {
        repo_key: repo.into(),
        git_tree_sha: tree.into(),
        base_commit_sha: base_commit.map(str::to_owned),
    }
}

async fn receipt_contract(store: &Store) -> Result<()> {
    use Verdict::{Fail, Pass};

    assert!(store.query(query(REPO, "target", None)).await?.is_empty());
    assert!(
        !store
            .record(record(REPO, "base-tree", "test", Fail))
            .await?
            .red_to_green
    );
    assert!(
        !store
            .record(record(REPO, "target", "lint", Pass))
            .await?
            .red_to_green
    );
    assert!(
        !store
            .record(record(OTHER_REPO, "target", "test", Pass))
            .await?
            .red_to_green
    );

    let paired = store.record(record(REPO, "target", "test", Pass)).await?;
    assert!(paired.red_to_green);
    let latest = store
        .query(query(REPO, "target", Some("base-commit")))
        .await?;
    let [lint, test] = latest.as_slice() else {
        anyhow::bail!("expected only the latest lint and test receipts");
    };
    assert_eq!(lint.record.proof_kind, "lint");
    assert_eq!(serde_json::to_value(test)?, serde_json::to_value(&paired)?);

    // An in-place change is not a red-to-green pair. Existing receipts keep the
    // pairing stamped when they were written, not a live view of today's base.
    assert!(
        !store
            .record(record(REPO, "base-tree", "test", Pass))
            .await?
            .red_to_green
    );
    assert!(store.query(query(REPO, "target", None)).await?[1].red_to_green);

    let mut retry = record(REPO, "target", "test", Pass);
    retry.base_commit_sha = "replacement-commit".into();
    retry.command = "cargo test --test behavior -- rerun".into();
    retry.surface = None;
    retry.exit_code = None;
    retry.artifact_paths.clear();
    let expected = serde_json::to_value(&retry)?;
    let retry = store.record(retry).await?;
    assert!(!retry.red_to_green);
    let current = store.query(query(REPO, "target", None)).await?;
    assert_eq!(current.len(), 2);
    assert_eq!(serde_json::to_value(&current[1].record)?, expected);
    assert_eq!(current[1].recorded_at, retry.recorded_at);

    let old = store
        .query(query(REPO, "target", Some("base-commit")))
        .await?;
    let [lint] = old.as_slice() else {
        anyhow::bail!("the old base filter should only return lint");
    };
    assert_eq!(lint.record.proof_kind, "lint");
    let filtered = store
        .query(query(REPO, "target", Some("replacement-commit")))
        .await?;
    assert_eq!(
        serde_json::to_value(filtered)?,
        serde_json::to_value([retry])?
    );
    assert!(
        store
            .query(query(REPO, "another-tree", None))
            .await?
            .is_empty()
    );
    Ok(())
}

#[tokio::test]
async fn vault_receipts() -> Result<()> {
    let root = tempfile::tempdir()?;
    receipt_contract(&Store::vault(root.path().into())).await
}

#[tokio::test]
async fn separately_opened_vault_writers_preserve_each_kind() -> Result<()> {
    let root = tempfile::tempdir()?;
    let first = Store::vault(root.path().into());
    let second = Store::vault(root.path().into());
    tokio::try_join!(
        first.record(record(REPO, "target", "test", Verdict::Pass)),
        second.record(record(REPO, "target", "lint", Verdict::Fail)),
    )?;

    let reopened = Store::vault(root.path().into());
    let kinds: Vec<_> = reopened
        .query(query(REPO, "target", None))
        .await?
        .into_iter()
        .map(|receipt| receipt.record.proof_kind)
        .collect();
    assert_eq!(kinds, ["lint", "test"]);
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn postgres_receipts(pool: PgPool) -> Result<()> {
    sqlx::raw_sql(INSTALL_SQL).execute(&pool).await?;
    receipt_contract(&Store::postgres(pool)).await
}
