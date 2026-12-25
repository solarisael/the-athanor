use std::{env, path::PathBuf};
use substrate_ops::backup::{BackupError, PgResolution, backup, restore};
use url::Url;

fn clients() -> PathBuf {
    if let Some(dir) = env::var_os("PG_BIN_DIR") {
        return dir.into();
    }

    env::split_paths(&env::var_os("PATH").unwrap())
        .find(|dir| {
            dir.is_absolute()
                && dir
                    .join(format!("pg_dump{}", env::consts::EXE_SUFFIX))
                    .is_file()
        })
        .expect("install PostgreSQL clients or set PG_BIN_DIR")
}

#[test]
fn rejects_relative_client_directory() {
    assert!(matches!(
        PgResolution::new("postgresql://localhost/db", "bin".into()),
        Err(BackupError::Refused("PG_BIN_DIR must be absolute"))
    ));
}
use sqlx::PgPool;
use std::{fs, num::NonZeroUsize};

#[sqlx::test(migrations = false)]
async fn dump_roundtrip_preserves_extension_and_refuses_unsafe_restore(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    sqlx::raw_sql(include_str!("../../../substrate/schema_v1.sql"))
        .execute(&pool)
        .await?;
    sqlx::raw_sql("CREATE FUNCTION probe_read(text,text) RETURNS SETOF memories LANGUAGE sql AS $$ SELECT * FROM memories WHERE room=$1 AND operator_key=$2 $$").execute(&pool).await?;
    sqlx::raw_sql(
        "INSERT INTO operators(operator_key,display_name) VALUES ('owner','Owner');
         INSERT INTO spirits(room,spirit_name,operator_key) VALUES ('study','Study','owner');
         INSERT INTO memories(room,operator_key,title,body) VALUES ('study','owner','test','private');",
    )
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
    let pg = PgResolution::new(url.as_str(), clients())?;
    let dir = tempfile::tempdir()?;
    let old = backup(&pg, dir.path(), NonZeroUsize::MIN)?;
    let old_bundle = old.parent().unwrap();
    let saved = dir.path().join(format!(
        "{}.saved",
        old_bundle.file_name().unwrap().to_string_lossy()
    ));
    fs::create_dir(&saved)?;
    fs::copy(&old, saved.join("manifest.json"))?;
    fs::copy(
        old.with_file_name("database.dump"),
        saved.join("database.dump"),
    )?;

    let current = backup(&pg, dir.path(), NonZeroUsize::MIN)?;
    assert!(
        !old_bundle.exists(),
        "retention must retire the previous backup"
    );
    assert!(saved.join("manifest.json").is_file());
    assert!(saved.join("database.dump").is_file());

    sqlx::query("UPDATE backup_probe SET body = 'after backup'")
        .execute(&pool)
        .await?;
    assert!(matches!(
        restore(&pg, &current, "wrong_target"),
        Err(BackupError::Refused(
            "confirmation does not match target database"
        ))
    ));

    let manifest = fs::read(&current)?;
    let mut changed: serde_json::Value = serde_json::from_slice(&manifest)?;
    changed["version"] = serde_json::json!(99);
    fs::write(&current, serde_json::to_vec(&changed)?)?;
    assert!(matches!(
        restore(&pg, &current, &name),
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
        restore(&pg, &current, &name),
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
        restore(&pg, &current, &name),
        Err(BackupError::Command {
            tool: "pg_restore", stderr,
            ..
        }) if String::from_utf8_lossy(&stderr.0).contains("dependent")
    ));
    let preserved: String = sqlx::query_scalar("SELECT body FROM dependent")
        .fetch_one(&pool)
        .await?;
    assert_eq!(preserved, "after backup");
    sqlx::query("DROP VIEW dependent").execute(&pool).await?;

    restore(&pg, &current, &name)?;
    // Restoring the tables alone would lose the read fence over their row types.
    let visible: Vec<String> = sqlx::query_scalar("SELECT body FROM probe_read('study','owner')")
        .fetch_all(&pool)
        .await?;
    assert_eq!(visible, ["private"]);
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
            PgResolution::new(&url, env::current_dir().unwrap()),
            Err(BackupError::Refused(
                "unsupported PostgreSQL URL scheme or options"
            ))
        ));
    }
}

#[test]
fn restore_requires_a_single_explicit_endpoint() {
    for target in [
        "postgresql://one,two/expected",
        "postgresql://one%2Ctwo/expected",
        "postgresql://remote/expected?host=/tmp/socket",
        "postgresql:///expected",
    ] {
        assert!(
            matches!(
                PgResolution::new(target, env::current_dir().unwrap()),
                Err(BackupError::Refused(_))
            ),
            "{target}"
        );
    }
}

#[sqlx::test(migrations = false)]
async fn empty_archive_cannot_retire_a_usable_backup(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    let name: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await?;
    let mut url = Url::parse(&std::env::var("DATABASE_URL")?)?;
    url.set_path(&name);
    let pg = PgResolution::new(url.as_str(), clients())?;
    let dir = tempfile::tempdir()?;

    sqlx::query("CREATE TABLE only_table (id int)")
        .execute(&pool)
        .await?;
    let saved = backup(&pg, dir.path(), NonZeroUsize::MIN)?;
    sqlx::query("DROP TABLE only_table").execute(&pool).await?;

    assert!(matches!(
        backup(&pg, dir.path(), NonZeroUsize::MIN),
        Err(BackupError::Refused("archive has no restorable entries"))
    ));
    restore(&pg, &saved, &name)?;
    let restored: bool = sqlx::query_scalar("SELECT to_regclass('only_table') IS NOT NULL")
        .fetch_one(&pool)
        .await?;
    assert!(restored);
    Ok(())
}

#[test]
fn database_name_override_is_rejected_before_backup() {
    assert!(matches!(
        PgResolution::new(
            "postgresql://localhost/expected?%64bname=other",
            env::current_dir().unwrap()
        ),
        Err(BackupError::Refused(
            "unsupported PostgreSQL URL scheme or options"
        ))
    ));
}
