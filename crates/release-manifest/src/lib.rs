//! A manifest binds a release to its exact payload. It does not authenticate
//! its publisher: installers must retain a trusted digest of the manifest itself.

mod bundle;
mod portable;

use std::{io::Write, path::Path};

use anyhow::{Result, ensure};
use hearth_ids::Sha256Hex;
use semver::Version;
use serde::{Deserialize, Deserializer, Serialize, de::Error};
use sha2::{Digest, Sha256};

pub const MANIFEST_FILE: &str = "release-manifest.json";
const MAX_MANIFEST_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseManifest {
    version: Version,
    target: Target,
    #[serde(deserialize_with = "read_components")]
    components: Vec<Component>,
}

impl ReleaseManifest {
    pub fn version(&self) -> &Version {
        &self.version
    }

    pub fn target(&self) -> &str {
        &self.target.0
    }

    pub fn components(&self) -> &[Component] {
        &self.components
    }
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Component {
    path: String,
    bytes: u64,
    sha256: Sha256Hex,
}

impl Component {
    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    pub fn sha256(&self) -> &Sha256Hex {
        &self.sha256
    }
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "String")]
struct Target(String);

const LINUX: &str = "linux-x86_64";
const WINDOWS: &str = "windows-x86_64";

impl TryFrom<String> for Target {
    type Error = anyhow::Error;

    fn try_from(raw: String) -> Result<Self> {
        ensure!(
            matches!(raw.as_str(), LINUX | WINDOWS),
            "unsupported release target"
        );

        Ok(Self(raw))
    }
}

/// Unsupported hosts cannot match a release accidentally.
pub fn native_target() -> &'static str {
    if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        LINUX
    } else if cfg!(all(windows, target_arch = "x86_64")) {
        WINDOWS
    } else {
        "unsupported"
    }
}

fn read_components<'de, D: Deserializer<'de>>(input: D) -> Result<Vec<Component>, D::Error> {
    let mut files = Vec::<Component>::deserialize(input)?;
    portable::validate(&mut files).map_err(D::Error::custom)?;

    Ok(files)
}

/// Parse and validate the metadata only. Use `verify_bundle` before installation.
pub fn read_manifest(dir: &Path) -> Result<ReleaseManifest> {
    bundle::read(&bundle::open_dir(dir, None)?)
}

/// Verify without changing any files. Compare against the caller's manifest,
/// not just a potentially replaced copy in the bundle.
pub fn verify_bundle(dir: &Path, manifest: &ReleaseManifest) -> Result<()> {
    let root = bundle::open_dir(dir, None)?;
    let actual = bundle::inventory(&root, Some(manifest))?;

    ensure!(
        actual == manifest.components,
        "missing or changed bundle components"
    );
    ensure!(
        bundle::read(&root)? == *manifest,
        "release manifest changed"
    );

    Ok(())
}

/// Build deterministic metadata. The external checksum file covers the metadata
/// as well as the components, with all names relative to the bundle root.
pub fn build_manifest(
    dir: &Path,
    version: &str,
    target: &str,
    sums: &Path,
) -> Result<ReleaseManifest> {
    let version = match version.strip_prefix('v') {
        Some(number) => Version::parse(number)?,
        None => Version::parse(version)?,
    };
    let target = Target::try_from(target.to_owned())?;
    let root = bundle::open_dir(dir, None)?;
    let (output, name) = bundle::sums_output(sums, &root)?;
    let components = bundle::inventory(&root, None)?;
    let manifest = ReleaseManifest {
        version,
        target,
        components,
    };
    let mut json = serde_json::to_vec_pretty(&manifest)?;
    json.push(b'\n');

    ensure!(
        json.len() <= MAX_MANIFEST_BYTES,
        "release manifest too large"
    );

    let mut checksums = Vec::new();
    for file in &manifest.components {
        writeln!(checksums, "{}  {}", file.sha256.as_str(), file.path)?;
    }
    writeln!(checksums, "{:x}  {MANIFEST_FILE}", Sha256::digest(&json))?;

    bundle::publish(&root, MANIFEST_FILE, &json)?;
    bundle::publish(&output, name, &checksums)?;

    Ok(manifest)
}
