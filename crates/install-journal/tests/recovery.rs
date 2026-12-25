use std::fs;
use std::path::Path;

use anyhow::{Context, Result};
use install_journal::Journal;
use release_manifest::{MANIFEST_FILE, build_manifest, native_target};
use release_store::{current, inspect, set_current};
use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};

const OLD: &str = "1.2.3";
const NEW: &str = "1.3.0";
const JOURNAL: &str = "install.journal.json";
const BACKUP: &str = "current.backup";

fn bundle(version: &str) -> Result<TempDir> {
    let source = tempdir()?;
    let dir = source.path();
    for name in [
        "pulse/index.html",
        "pulse/src/app.js",
        "adapters/core/src/client.ts",
        "adapters/core/src/env.ts",
        "installer/keeper-session.ts",
        "package.json",
        "bun.lock",
        "substrate/schema_v1.sql",
        "crates/test/sql/install.sql",
    ] {
        let path = dir.join(name);
        fs::create_dir_all(path.parent().context("fixture parent")?)?;
        fs::write(path, version)?;
    }

    fs::create_dir(dir.join("bin"))?;
    for name in ["athanor", "athanor-host", "athanor-import", "pulse-proxy"] {
        let path = dir
            .join("bin")
            .join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        fs::write(&path, version)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
        }
    }

    let output = tempdir()?;
    build_manifest(
        dir,
        version,
        native_target(),
        &output.path().join("SHA256SUMS"),
    )?;

    Ok(source)
}

fn install(root: &Path, version: &str) -> Result<()> {
    let source = bundle(version)?;
    Journal::open(root)?.activate(source.path(), inspect(source.path())?, "postgres")
}

fn upgraded() -> Result<TempDir> {
    let sandbox = tempdir()?;
    install(sandbox.path(), OLD)?;
    install(sandbox.path(), NEW)?;

    Ok(sandbox)
}

fn record(root: &Path) -> Result<Value> {
    Ok(serde_json::from_slice(&fs::read(root.join(JOURNAL))?)?)
}

fn interrupt(root: &Path, phase: &str, events: &[&str]) -> Result<()> {
    let mut entry = record(root)?;
    entry["phase"] = json!(phase);
    entry["events"] = json!(events);
    fs::write(root.join(JOURNAL), serde_json::to_vec(&entry)?)?;

    Ok(())
}

const ACTIVATING: &[&str] = &["begin_stage", "backup_done", "begin_activate"];

#[test]
fn recovery_covers_both_sides_of_each_pointer_write() -> Result<()> {
    let sandbox = upgraded()?;
    let root = sandbox.path();
    let mut rolling = ACTIVATING.to_vec();
    rolling.push("begin_rollback");

    for (phase, events, pointer) in [
        ("staging", &ACTIVATING[..1], OLD),
        ("backed_up", &ACTIVATING[..2], OLD),
        ("activating", ACTIVATING, OLD),
        ("activating", ACTIVATING, NEW),
        ("rolling_back", rolling.as_slice(), NEW),
        ("rolling_back", rolling.as_slice(), OLD),
    ] {
        set_current(root, Some(pointer))?;
        interrupt(root, phase, events)?;
        let recovered = Journal::open(root)?;
        let active = recovered.active().context("lost prior version")?;
        assert_eq!(active.version, OLD, "{phase} with pointer {pointer}");
        assert_eq!(active.mode, "postgres");
        assert_eq!(active.phase, "rolled_back");
        drop(recovered);

        let settled = record(root)?;
        assert_eq!(settled["phase"], "rolled_back");
        assert_eq!(fs::read_to_string(root.join("current"))?, "1.2.3\n");
        assert!(Journal::open(root)?.active().is_some());
        assert_eq!(record(root)?, settled);
    }

    install(root, NEW)?;
    assert_eq!(current(root)?.as_deref(), Some(NEW));

    Ok(())
}

#[test]
fn fresh_activation_recovers_to_absence_and_uninstall_recovers_to_presence() -> Result<()> {
    let sandbox = tempdir()?;
    let root = sandbox.path();
    install(root, OLD)?;
    assert!(Journal::open(root)?.rollback().is_err());
    interrupt(root, "activating", ACTIVATING)?;
    assert!(Journal::open(root)?.active().is_none());
    assert!(!root.join("current").try_exists()?);
    assert_eq!(record(root)?["phase"], "rolled_back");

    install(root, OLD)?;
    fs::write(root.join("notes"), "keep")?;
    Journal::open(root)?.uninstall()?;
    assert!(current(root)?.is_none());
    interrupt(root, "activating", ACTIVATING)?;
    let recovered = Journal::open(root)?;
    assert_eq!(recovered.active().context("missing release")?.version, OLD);
    assert_eq!(fs::read_to_string(root.join("notes"))?, "keep");

    Ok(())
}

#[test]
fn failed_stage_cannot_reset_in_flight_state_or_steal_the_lock() -> Result<()> {
    let sandbox = tempdir()?;
    let root = sandbox.path();
    install(root, OLD)?;
    let mut journal = Journal::open(root)?;
    let source = bundle(NEW)?;
    let release = inspect(source.path())?;
    let payload = source.path().join("bun.lock");
    fs::write(&payload, "corrupt")?;
    assert!(
        journal
            .activate(source.path(), release.clone(), "postgres")
            .is_err()
    );
    let pending = record(root)?;
    assert_eq!(pending["phase"], "staging");
    assert!(Journal::open(root).is_err());
    fs::write(payload, NEW)?;
    assert!(
        journal
            .activate(source.path(), release, "postgres")
            .is_err()
    );
    assert_eq!(record(root)?, pending);
    drop(journal);

    assert_eq!(
        Journal::open(root)?.active().context("prior lost")?.version,
        OLD
    );
    assert_eq!(record(root)?["phase"], "rolled_back");

    Ok(())
}

#[test]
fn rollback_has_a_new_history_and_never_toggles_forward() -> Result<()> {
    let sandbox = upgraded()?;
    let root = sandbox.path();
    let committed = record(root)?;
    Journal::open(root)?.rollback()?;
    let restored = record(root)?;
    assert_ne!(restored["id"], committed["id"]);
    assert_eq!(
        restored["events"],
        json!([
            "begin_stage",
            "backup_done",
            "begin_rollback",
            "rollback_done"
        ])
    );
    assert!(Journal::open(root)?.rollback().is_err());
    assert_eq!(current(root)?.as_deref(), Some(OLD));

    set_current(root, Some(NEW))?;
    interrupt(root, "staging", &["begin_stage"])?;
    assert_eq!(
        Journal::open(root)?
            .active()
            .context("rollback lost")?
            .version,
        OLD
    );
    assert_eq!(record(root)?, restored);

    Ok(())
}

#[test]
fn damaged_recovery_inputs_leave_pointer_untouched_and_fail_closed() -> Result<()> {
    for fault in [
        "altered backup",
        "missing backup",
        "missing release",
        "changed manifest",
        "unrelated pointer",
    ] {
        let sandbox = upgraded()?;
        let root = sandbox.path();
        interrupt(root, "activating", ACTIVATING)?;
        let prior = root.join("releases").join(OLD);
        match fault {
            "altered backup" => fs::write(root.join(BACKUP), OLD)?,
            "missing backup" => fs::remove_file(root.join(BACKUP))?,
            "missing release" => fs::rename(prior, root.join("unavailable"))?,
            "changed manifest" => {
                // Same metadata and valid component hashes, different pinned bytes.
                let path = prior.join(MANIFEST_FILE);
                let mut bytes = fs::read(&path)?;
                bytes.push(b' ');
                fs::write(path, bytes)?;
                inspect(&prior)?;
            }
            _ => set_current(root, Some("9.9.9"))?,
        }

        let pointer = current(root)?;
        assert!(Journal::open(root).is_err(), "{fault}");
        let failed = record(root)?;
        assert_eq!(failed["phase"], "failed", "{fault}");
        assert_eq!(failed["diagnostic"], "restore_refused");
        assert!(Journal::open(root).is_err());
        assert_eq!(current(root)?, pointer);
    }

    Ok(())
}

#[test]
fn malformed_journal_never_authorizes_a_pointer_change() -> Result<()> {
    let sandbox = upgraded()?;
    let root = sandbox.path();
    let valid = record(root)?;
    for (key, value) in [
        ("/events", json!(["begin_stage", "commit"])),
        ("/phase", json!("activating")),
        (
            "/rollback/present/target/backup_path",
            json!("../current.backup"),
        ),
        ("/rollback/present/target", json!({"previous_version": OLD})),
        ("/rollback", json!("absent")),
        ("/mode", json!("vault")),
    ] {
        let mut damaged = valid.clone();
        *damaged.pointer_mut(key).context("missing journal field")? = value;
        fs::write(root.join(JOURNAL), serde_json::to_vec(&damaged)?)?;
        assert!(Journal::open(root).is_err(), "{key}");
        assert_eq!(current(root)?.as_deref(), Some(NEW));
        assert_eq!(record(root)?, damaged);
    }

    Ok(())
}

#[cfg(unix)]
#[test]
fn journal_and_backup_links_are_not_trusted_even_with_matching_bytes() -> Result<()> {
    let sandbox = upgraded()?;
    let root = sandbox.path();
    let external = tempdir()?;
    for name in [JOURNAL, BACKUP, "current", "install.lock"] {
        let real = external.path().join(name);
        let link = root.join(name);
        fs::rename(&link, &real)?;
        std::os::unix::fs::symlink(&real, &link)?;
        assert!(Journal::open(root).is_err(), "{name}");
        fs::remove_file(&link)?;
        fs::rename(real, link)?;
        assert_eq!(
            Journal::open(root)?
                .active()
                .context("lost release")?
                .version,
            NEW
        );
    }

    Ok(())
}
