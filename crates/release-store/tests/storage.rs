#[cfg(unix)]
use std::os::unix::fs::{PermissionsExt, symlink};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use release_manifest::{MANIFEST_FILE, build_manifest, native_target};
use release_store::{
    atomic_write, current, ensure_dir, inspect, lock, read_optional, remove_file, set_current,
    stage, verify,
};
use tempfile::tempdir;

fn fixture(base: &Path) -> Result<PathBuf> {
    let source = base.join("source");
    for asset in [
        "pulse/index.html",
        "pulse/src/app.js",
        "adapters/core/src/client.ts",
        "adapters/core/src/env.ts",
        "installer/keeper-session.ts",
        "package.json",
        "bun.lock",
        "substrate/schema_v1.sql",
        "crates/study/sql/install.sql",
    ] {
        let path = source.join(asset);
        fs::create_dir_all(path.parent().context("missing fixture parent")?)?;
        fs::write(path, asset)?;
    }
    fs::create_dir(source.join("bin"))?;
    for bin in ["athanor", "athanor-host", "pulse-proxy", "athanor-import"] {
        let path = source
            .join("bin")
            .join(format!("{bin}{}", std::env::consts::EXE_SUFFIX));
        fs::write(&path, bin)?;
        #[cfg(unix)]
        fs::set_permissions(path, fs::Permissions::from_mode(0o751))?;
    }
    build_manifest(&source, "v2.0.0", native_target(), &base.join("SHA256SUMS"))?;
    Ok(source)
}

#[test]
fn lock_is_exclusive_until_drop_and_pointer_replacement_preserves_open_readers() -> Result<()> {
    let sandbox = tempdir()?;
    let root = sandbox.path().join("nested/install");
    let guard = lock(&root)?;
    assert!(lock(&root).is_err());
    set_current(&root, Some("2.0.0"))?;
    let mut reader = fs::OpenOptions::new();
    reader.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

        // Exercise the native sharing veto, not a Unix rename assumption.
        reader.share_mode(FILE_SHARE_READ);
    }
    let mut old = reader.open(root.join("current"))?;

    #[cfg(unix)]
    set_current(&root, Some("2.1.0"))?;
    #[cfg(windows)]
    {
        assert!(set_current(&root, Some("2.1.0")).is_err());
        assert_eq!(current(&root)?.as_deref(), Some("2.0.0"));
    }

    let mut snapshot = String::new();
    old.read_to_string(&mut snapshot)?;
    assert_eq!(snapshot, "2.0.0\n");
    drop(old);

    #[cfg(windows)]
    set_current(&root, Some("2.1.0"))?;
    drop(guard);

    let _guard = lock(&root)?;
    assert_eq!(current(&root)?.as_deref(), Some("2.1.0"));
    assert!(set_current(&root, Some("../2.2.0")).is_err());
    assert_eq!(fs::read(root.join("current"))?, b"2.1.0\n");
    set_current(&root, None)?;
    assert_eq!(current(&root)?, None);
    Ok(())
}

#[test]
fn pointer_rejects_truncation_traversal_and_extra_lines() -> Result<()> {
    let sandbox = tempdir()?;
    let root = sandbox.path();
    for bytes in [
        "",
        "2.0.0",
        "../2.0.0\n",
        "v2.0.0\n",
        "2.0.0\n2.1.0\n",
        "2.0.0\r\n",
    ] {
        fs::write(root.join("current"), bytes)?;
        assert!(current(root).is_err(), "accepted {bytes:?}");
    }
    assert!(ensure_dir(&root.join("other/../outside")).is_err());
    assert!(!root.join("other").exists());
    Ok(())
}

#[test]
fn never_overwrite_or_trust_a_shared_file() -> Result<()> {
    let sandbox = tempdir()?;
    let external = sandbox.path().join("external");
    let path = sandbox.path().join("current");
    fs::write(&external, "3.2.1\n")?;
    fs::hard_link(&external, &path)?;
    assert!(read_optional(&path).is_err());
    assert!(atomic_write(&path, b"0.0.1\n").is_err());
    assert!(remove_file(&path).is_err());
    assert_eq!(fs::read(path)?, b"3.2.1\n");
    assert_eq!(fs::read(external)?, b"3.2.1\n");
    Ok(())
}

#[cfg(unix)]
#[test]
fn links_cannot_redirect_lock_metadata_or_release_publication() -> Result<()> {
    let sandbox = tempdir()?;
    let base = sandbox.path();
    let outside = base.join("outside");
    let root = base.join("root");
    fs::create_dir(&outside)?;
    fs::create_dir(&root)?;
    symlink(&outside, base.join("alias"))?;
    assert!(lock(&base.join("alias/subdir")).is_err());
    assert!(atomic_write(&base.join("alias/file"), b"unsafe").is_err());
    symlink(outside.join("lock"), root.join("install.lock"))?;
    assert!(lock(&root).is_err());
    symlink(outside.join("pointer"), root.join("current"))?;
    assert!(current(&root).is_err());
    assert!(set_current(&root, Some("2.0.0")).is_err());
    assert!(set_current(&root, None).is_err());
    assert!(root.join("current").is_symlink());

    let source = fixture(base)?;
    let pin = inspect(&source)?;
    symlink(&outside, root.join("releases"))?;
    assert!(stage(&root, &source, &pin).is_err());
    assert!(fs::read_dir(&outside)?.next().is_none());
    Ok(())
}

#[test]
fn same_version_rebuild_cannot_replace_or_impersonate_an_installed_release() -> Result<()> {
    let sandbox = tempdir()?;
    let base = sandbox.path();
    let source = fixture(base)?;
    let root = base.join("root");
    let _guard = lock(&root)?;
    let original = inspect(&source)?;
    let installed = stage(&root, &source, &original)?;
    assert_eq!(installed, root.join("releases/2.0.0"));
    assert_eq!(stage(&root, &source, &original)?, installed);
    assert_eq!(current(&root)?, None);

    fs::write(source.join("package.json"), b"replacement")?;
    build_manifest(&source, "2.0.0", native_target(), &base.join("SHA256SUMS"))?;
    let rebuilt = inspect(&source)?;
    assert!(stage(&root, &source, &original).is_err());
    assert!(stage(&root, &source, &rebuilt).is_err());
    assert_eq!(fs::read(installed.join("package.json"))?, b"package.json");
    assert_eq!(verify(&root, &original)?, installed);

    let path = installed.join(MANIFEST_FILE);
    let mut bytes = fs::read(&path)?;
    bytes.push(b' ');
    fs::write(path, bytes)?;
    assert_eq!(inspect(&installed)?.version, original.version);
    assert!(verify(&root, &original).is_err());
    Ok(())
}

#[test]
fn incomplete_or_foreign_payload_is_not_a_native_release() -> Result<()> {
    let sandbox = tempdir()?;
    let base = sandbox.path();
    let source = fixture(base)?;
    let foreign = if cfg!(windows) {
        "linux-x86_64"
    } else {
        "windows-x86_64"
    };
    build_manifest(&source, "2.0.0", foreign, &base.join("SHA256SUMS"))?;
    assert!(inspect(&source).is_err());
    fs::write(source.join("installer/keeper-session.ts"), b"")?;
    build_manifest(&source, "2.0.0", native_target(), &base.join("SHA256SUMS"))?;
    assert!(inspect(&source).is_err());
    Ok(())
}

#[cfg(unix)]
#[test]
fn executable_bits_survive_staging_and_are_rechecked_on_reuse() -> Result<()> {
    let sandbox = tempdir()?;
    let source = fixture(sandbox.path())?;
    let root = sandbox.path().join("root");
    let _guard = lock(&root)?;
    let release = inspect(&source)?;
    let dir = stage(&root, &source, &release)?;
    let binary = dir.join("bin/athanor-host");
    assert_eq!(fs::metadata(&binary)?.permissions().mode() & 0o111, 0o111);
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o600))?;
    assert!(verify(&root, &release).is_err());
    assert!(stage(&root, &source, &release).is_err());
    assert_eq!(fs::metadata(binary)?.permissions().mode() & 0o111, 0);
    Ok(())
}
