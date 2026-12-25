use akasha::backup::{BackupError, backup, restore};
use reqwest::Url;
use sqlx::PgPool;
use std::{fs, num::NonZeroUsize};

#[sqlx::test(migrations = false)]
async fn dump_roundtrip_preserves_extension_and_refuses_unsafe_restore(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    sqlx::raw_sql(include_str!("../../../substrate/schema_v1.sql"))
        .execute(&pool)
        .await?;
    sqlx::raw_sql("CREATE TABLE backup_probe (body text NOT NULL, path ltree NOT NULL); INSERT INTO backup_probe VALUES ('before backup', 'house.room');")
        .execute(&pool).await?;

    let name: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await?;
    let extension: i64 =
        sqlx::query_scalar("SELECT oid::bigint FROM pg_extension WHERE extname = 'ltree'")
            .fetch_one(&pool)
            .await?;
    let mut url = Url::parse(&std::env::var("DATABASE_URL")?)?;
    url.set_path(&name);
    let dir = tempfile::tempdir()?;
    let old = backup(url.as_str(), dir.path(), NonZeroUsize::MIN)?;
    let current = backup(url.as_str(), dir.path(), NonZeroUsize::MIN)?;
    assert!(!old.exists(), "retention must retire the previous backup");

    sqlx::query("UPDATE backup_probe SET body = 'after backup'")
        .execute(&pool)
        .await?;
    assert!(matches!(
        restore(url.as_str(), &current, "wrong_target"),
        Err(BackupError::Refused(
            "confirmation does not match target database"
        ))
    ));

    let manifest = fs::read(&current)?;
    let mut changed: serde_json::Value = serde_json::from_slice(&manifest)?;
    changed["version"] = serde_json::json!(99);
    fs::write(&current, serde_json::to_vec(&changed)?)?;
    assert!(matches!(
        restore(url.as_str(), &current, &name),
        Err(BackupError::Refused(
            "manifest version or database mismatch"
        ))
    ));
    fs::write(&current, manifest)?;

    let dump = current.with_file_name("database.dump");
    let original = fs::read(&dump)?;
    let mut corrupt = original.clone();
    corrupt[0] ^= 1;
    fs::write(&dump, corrupt)?;
    assert!(matches!(
        restore(url.as_str(), &current, &name),
        Err(BackupError::Refused("dump size or checksum mismatch"))
    ));
    let untouched: String = sqlx::query_scalar("SELECT body FROM backup_probe")
        .fetch_one(&pool)
        .await?;
    assert_eq!(untouched, "after backup");
    fs::write(&dump, original)?;

    sqlx::query("CREATE VIEW dependent AS SELECT body FROM backup_probe")
        .execute(&pool)
        .await?;
    assert!(matches!(
        restore(url.as_str(), &current, &name),
        Err(BackupError::Command {
            tool: "pg_restore",
            ..
        })
    ));
    let preserved: String = sqlx::query_scalar("SELECT body FROM dependent")
        .fetch_one(&pool)
        .await?;
    assert_eq!(preserved, "after backup");
    sqlx::query("DROP VIEW dependent").execute(&pool).await?;

    restore(url.as_str(), &current, &name)?;
    let restored: (String, String) = sqlx::query_as("SELECT body, path::text FROM backup_probe")
        .fetch_one(&pool)
        .await?;
    assert_eq!(restored, ("before backup".into(), "house.room".into()));
    let restored_extension: i64 =
        sqlx::query_scalar("SELECT oid::bigint FROM pg_extension WHERE extname = 'ltree'")
            .fetch_one(&pool)
            .await?;
    assert_eq!(
        restored_extension, extension,
        "restore must not reinstall extensions"
    );
    Ok(())
}

#[test]
fn restore_rejects_ambiguous_targets_before_reading_a_manifest() {
    for options in [
        "host=remote",
        "host=/tmp/a&host=/tmp/b",
        "host=/tmp/a%2Cremote",
        "host=/tmp/a&%64bname=other",
    ] {
        let url = format!("postgresql://localhost/expected?{options}");
        assert!(matches!(
            restore(&url, std::path::Path::new("missing"), "expected"),
            Err(BackupError::Refused(
                "unsupported PostgreSQL URL scheme or options"
            ))
        ));
    }
}

#[test]
fn database_name_override_is_rejected_before_backup() {
    let dir = tempfile::tempdir().unwrap();
    assert!(matches!(
        backup(
            "postgresql://localhost/expected?%64bname=other",
            dir.path(),
            NonZeroUsize::MIN
        ),
        Err(BackupError::Refused(
            "unsupported PostgreSQL URL scheme or options"
        ))
    ));
}
