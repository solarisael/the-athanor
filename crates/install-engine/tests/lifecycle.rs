use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use install_engine::{active, doctor, install, recover, rollback, status, uninstall, update};
use release_manifest::{build_manifest, native_target, read_manifest, verify_bundle};
use serde_json::{Value, json};
use tempfile::tempdir;

fn bundle(base: &Path, version: &str) -> Result<PathBuf> {
    let dir = base.join(version);
    fs::create_dir_all(dir.join("bin"))?;

    for name in ["athanor", "athanor-host", "athanor-import", "pulse-proxy"] {
        let file = dir.join(format!("bin/{name}{}", std::env::consts::EXE_SUFFIX));
        fs::write(&file, version)?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(file, fs::Permissions::from_mode(0o755))?;
        }
    }

    for name in [
        "pulse/index.html",
        "pulse/src/app.js",
        "adapters/core/src/client.ts",
        "adapters/core/src/env.ts",
        "installer/keeper-session.ts",
        "package.json",
        "bun.lock",
        "substrate/schema_v1.sql",
        "crates/akasha/sql/install.sql",
    ] {
        let file = dir.join(name);
        fs::create_dir_all(file.parent().context("bundle parent")?)?;
        fs::write(file, version)?;
    }

    let sums = base.join(format!("sums-{version}"));
    build_manifest(&dir, version, native_target(), &sums)?;

    Ok(dir)
}

fn interrupt_after_pointer_flip(root: &Path) -> Result<()> {
    let file = root.join("install.journal.json");
    let mut record: Value = serde_json::from_slice(&fs::read(&file)?)?;
    let events = record["events"].as_array_mut().context("journal events")?;
    assert_eq!(events.pop(), Some(json!("commit")));
    record["phase"] = json!("activating");
    fs::write(file, serde_json::to_vec(&record)?)?;

    Ok(())
}

#[test]
fn rollback_and_reinstall_preserve_the_selected_store_and_user_files() -> Result<()> {
    let temp = tempdir()?;
    let old = bundle(temp.path(), "0.9.0")?;
    let new = bundle(temp.path(), "0.10.0")?;

    for mode in ["vault", "postgres"] {
        let root = temp.path().join(mode);
        install(&root, &old, mode)?;
        assert_eq!(root.join("vault").is_dir(), mode == "vault");
        fs::write(root.join("state/room"), "history")?;

        if mode == "vault" {
            fs::write(root.join("vault/note.md"), "remember")?;
        }

        assert!(rollback(&root).is_err());
        assert_eq!(update(&root, &new)?.phase, "committed");
        assert_eq!(
            active(&root)?,
            (root.join("releases/0.10.0"), mode.to_owned())
        );
        assert_eq!(rollback(&root)?.phase, "rolled_back");
        assert_eq!(fs::read_to_string(root.join("current"))?, "0.9.0\n");
        assert!(rollback(&root).is_err());
        assert_eq!(doctor(&root)?.mode, mode);
        assert_eq!(install(&root, &new, mode)?.version, "0.10.0");

        uninstall(&root)?;
        assert!(!root.join("current").try_exists()?);
        assert!(active(&root).is_err());
        assert_eq!(fs::read_to_string(root.join("state/room"))?, "history");

        if mode == "vault" {
            assert_eq!(fs::read_to_string(root.join("vault/note.md"))?, "remember");
        }

        assert_eq!(install(&root, &old, mode)?.version, "0.9.0");
    }

    Ok(())
}

#[test]
fn launch_recovers_an_interrupted_upgrade_and_fresh_recovery_restores_absence() -> Result<()> {
    let temp = tempdir()?;
    let root = temp.path().join("root");
    let first = bundle(temp.path(), "1.0.0")?;
    install(&root, &first, "postgres")?;
    interrupt_after_pointer_flip(&root)?;

    assert!(recover(&root)?.is_none());
    assert!(!root.join("current").try_exists()?);
    assert!(update(&root, &first).is_err());

    install(&root, &first, "postgres")?;
    update(&root, &bundle(temp.path(), "2.0.0")?)?;
    interrupt_after_pointer_flip(&root)?;
    assert_eq!(fs::read_to_string(root.join("current"))?, "2.0.0\n");

    assert_eq!(
        active(&root)?,
        (root.join("releases/1.0.0"), "postgres".to_owned())
    );
    assert_eq!(doctor(&root)?.phase, "rolled_back");
    assert_eq!(fs::read_to_string(root.join("current"))?, "1.0.0\n");

    Ok(())
}

#[test]
fn refused_updates_leave_the_transaction_and_pointer_intact() -> Result<()> {
    let temp = tempdir()?;
    let root = temp.path().join("root");
    let first = bundle(temp.path(), "1.0.0")?;
    let next = bundle(temp.path(), "1.0.1")?;
    install(&root, &first, "vault")?;
    let committed = fs::read(root.join("install.journal.json"))?;

    assert!(install(&root, &next, "postgres").is_err());
    for version in ["0.99.0", "1.0.0-rc.1", "1.0.0+build.2"] {
        assert!(
            update(&root, &bundle(temp.path(), version)?).is_err(),
            "{version}"
        );
    }

    let lock = release_store::lock(&root)?;
    assert!(uninstall(&root).is_err());
    assert!(update(&root, &next).is_err());
    assert!(status(&root).is_err());
    drop(lock);

    fs::write(next.join("pulse/index.html"), "drift")?;
    assert!(update(&root, &next).is_err());
    assert_eq!(fs::read(root.join("install.journal.json"))?, committed);
    assert_eq!(status(&root)?.version, "1.0.0");
    assert_eq!(fs::read_to_string(root.join("current"))?, "1.0.0\n");

    Ok(())
}

#[test]
fn replacing_a_retained_release_with_a_valid_same_version_bundle_fails_closed() -> Result<()> {
    let temp = tempdir()?;
    let root = temp.path().join("root");
    install(&root, &bundle(temp.path(), "1.0.0")?, "vault")?;
    update(&root, &bundle(temp.path(), "2.0.0")?)?;

    for version in ["1.0.0", "2.0.0"] {
        let path = root.join("releases").join(version);
        let saved = temp.path().join("saved");
        fs::rename(&path, &saved)?;
        assert!(doctor(&root).is_err());
        assert!(rollback(&root).is_err());

        let replacement = bundle(&temp.path().join("other"), version)?;
        fs::write(replacement.join("pulse/index.html"), "different")?;
        fs::remove_file(replacement.join(release_manifest::MANIFEST_FILE))?;
        build_manifest(
            &replacement,
            version,
            native_target(),
            &temp.path().join(format!("replacement-{version}")),
        )?;
        fs::rename(&replacement, &path)?;
        verify_bundle(&path, &read_manifest(&path)?)?;

        assert!(doctor(&root).is_err());
        assert!(active(&root).is_err());
        assert!(rollback(&root).is_err());
        assert_eq!(fs::read_to_string(root.join("current"))?, "2.0.0\n");

        fs::rename(&path, &replacement)?;
        fs::rename(&saved, &path)?;
        assert_eq!(doctor(&root)?.version, "2.0.0");
    }

    Ok(())
}

#[cfg(unix)]
#[test]
fn unsafe_layouts_never_authorize_a_launch_or_pointer_change() -> Result<()> {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let temp = tempdir()?;
    let root = temp.path().join("root");
    let first = bundle(temp.path(), "1.0.0")?;
    let alias = temp.path().join("alias");
    symlink(temp.path(), &alias)?;
    assert!(install(&alias.join("root"), &first, "vault").is_err());
    assert!(!root.try_exists()?);

    install(&root, &first, "vault")?;
    let state = root.join("state");
    fs::set_permissions(&state, fs::Permissions::from_mode(0o777))?;
    assert!(doctor(&root).is_err());
    assert!(active(&root).is_err());
    fs::set_permissions(&state, fs::Permissions::from_mode(0o700))?;
    assert_eq!(status(&root)?.mode, "vault");

    let moved = temp.path().join("outside");
    fs::rename(root.join("vault"), &moved)?;
    symlink(&moved, root.join("vault"))?;
    assert!(active(&root).is_err());
    assert!(uninstall(&root).is_err());
    assert_eq!(fs::read_to_string(root.join("current"))?, "1.0.0\n");

    Ok(())
}
