#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::{
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use release_manifest::{MANIFEST_FILE, ReleaseManifest, native_target, verify_bundle};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{atomic_write, directory, location, open_file, read_optional};

/// Pins the exact manifest bytes, not a reserialization or just the version label.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Release {
    pub version: String,
    pub manifest_sha256: String,
}

pub fn inspect(bundle: &Path) -> Result<Release> {
    Ok(load(bundle)?.pin)
}

/// Read and hash every component before returning a launch or rollback directory.
pub fn verify(root: &Path, release: &Release) -> Result<PathBuf> {
    Version::parse(&release.version)?;
    let dir = root.join("releases").join(&release.version);

    if inspect(&dir)? != *release {
        bail!("installed release does not match the journal");
    }

    Ok(dir)
}

/// Publish a complete sibling directory without replacing any previous version.
/// A retry after rollback may reuse only an intact copy of the same release.
pub fn stage(root: &Path, bundle: &Path, release: &Release) -> Result<PathBuf> {
    let source = load(bundle)?;

    if source.pin != *release {
        bail!("release changed since inspection");
    }

    let releases = root.join("releases");
    let parent = directory(&releases, true)?;
    let target = parent.path().join(&release.version);

    match target.symlink_metadata() {
        Ok(_) => return verify(root, release),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }

    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    builder.permissions(std::fs::Permissions::from_mode(0o700));
    let temp = builder.prefix(".stage-").tempdir_in(parent.path())?;
    let path = releases.join(temp.path().file_name().context("missing staging name")?);

    for component in source.manifest.components() {
        copy_component(bundle, &path, component.path(), component.bytes())?;
    }

    if read_optional(&bundle.join(MANIFEST_FILE))?.as_deref() != Some(source.bytes.as_slice()) {
        bail!("source manifest changed while staging");
    }

    atomic_write(&path.join(MANIFEST_FILE), &source.bytes)?;

    // Do not trust a prior hash across a copy from a mutable input directory.
    if inspect(&path)? != *release {
        bail!("staged release does not match the journal");
    }

    parent.publish(temp.path(), &target)?;
    drop(temp.keep());

    Ok(releases.join(&release.version))
}

struct Bundle {
    pin: Release,
    manifest: ReleaseManifest,
    bytes: Vec<u8>,
}

fn load(dir: &Path) -> Result<Bundle> {
    let path = dir.join(MANIFEST_FILE);
    let bytes = read_optional(&path)?.context("release manifest missing")?;
    let manifest: ReleaseManifest = serde_json::from_slice(&bytes)?;

    if manifest.target() != native_target() {
        bail!("release target is not {}", native_target());
    }

    verify_bundle(dir, &manifest)?;
    require_payload(dir, &manifest)?;

    if read_optional(&path)?.as_deref() != Some(bytes.as_slice()) {
        bail!("release manifest changed during verification");
    }

    let pin = Release {
        version: manifest.version().to_string(),
        manifest_sha256: format!("{:x}", Sha256::digest(&bytes)),
    };

    Ok(Bundle {
        pin,
        manifest,
        bytes,
    })
}

fn require_payload(dir: &Path, manifest: &ReleaseManifest) -> Result<()> {
    let required = [
        "pulse/index.html",
        "pulse/src/app.js",
        "adapters/core/src/client.ts",
        "adapters/core/src/env.ts",
        "installer/keeper-session.ts",
        "package.json",
        "bun.lock",
        "substrate/schema_v1.sql",
    ];
    let present = |name: &str| {
        manifest
            .components()
            .iter()
            .any(|c| c.path() == name && c.bytes() != 0)
    };

    for name in required {
        if !present(name) {
            bail!("missing or empty release asset: {name}");
        }
    }

    for bin in ["athanor", "athanor-host", "athanor-import", "pulse-proxy"] {
        let name = format!("bin/{bin}{}", std::env::consts::EXE_SUFFIX);

        if !present(&name) {
            bail!("missing or empty release executable: {name}");
        }
        let binary = component_file(dir, &name)?;
        #[cfg(unix)]
        if binary.metadata()?.permissions().mode() & 0o100 == 0 {
            bail!("not executable: {name}");
        }
        drop(binary);
    }

    if !manifest
        .components()
        .iter()
        .any(|c| c.bytes() != 0 && is_organ_sql(c.path()))
    {
        bail!("release contains no organ SQL");
    }

    Ok(())
}

fn is_organ_sql(name: &str) -> bool {
    name.strip_prefix("crates/")
        .and_then(|path| path.strip_suffix("/sql/install.sql"))
        .is_some_and(|organ| !organ.contains('/'))
}

fn component_file(dir: &Path, name: &str) -> Result<File> {
    let (_parent, path) = location(&dir.join(name), false)?;
    open_file(&path, false)
}

fn copy_component(bundle: &Path, dest: &Path, name: &str, bytes: u64) -> Result<()> {
    let source = component_file(bundle, name)?;
    let (parent, path) = location(&dest.join(name), true)?;
    let mut out = File::create_new(path)?;
    let copied = io::copy(&mut (&source).take(bytes.saturating_add(1)), &mut out)?;

    if copied != bytes {
        bail!("component changed while staging: {name}");
    }

    #[cfg(unix)]
    {
        // Never import setuid, setgid or group/world write permissions.
        let execute = source.metadata()?.permissions().mode() & 0o111;
        out.set_permissions(std::fs::Permissions::from_mode(0o600 | execute))?;
    }
    out.sync_all()?;
    #[cfg(unix)]
    parent.sync()?;
    drop(parent);

    Ok(())
}
