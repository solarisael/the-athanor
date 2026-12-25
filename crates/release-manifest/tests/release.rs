use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::Result;
use release_manifest::{
    MANIFEST_FILE, ReleaseManifest, build_manifest, read_manifest, verify_bundle,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tempfile::tempdir;

const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
const EMPTY: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
const TARGET: &str = "linux-x86_64";

fn payload(parent: &Path) -> Result<PathBuf> {
    let root = parent.join("bundle");
    fs::create_dir_all(root.join("bin"))?;
    fs::write(root.join("z"), b"")?;
    fs::write(root.join("bin/a"), b"abc")?;

    Ok(root)
}

#[test]
fn repeated_builds_emit_identical_metadata_and_independently_checkable_sums() -> Result<()> {
    let tmp = tempdir()?;
    let root = payload(tmp.path())?;
    let sums = tmp.path().join("SHA256SUMS");
    build_manifest(&root, "v1.2.3", TARGET, &sums)?;
    let bytes = fs::read(root.join(MANIFEST_FILE))?;
    let hash = Sha256::digest(&bytes);
    let expected = format!("{ABC}  bin/a\n{EMPTY}  z\n{hash:x}  release-manifest.json\n");

    assert_eq!(fs::read_to_string(&sums)?, expected);
    assert_eq!(read_manifest(&root)?.version().to_string(), "1.2.3");

    build_manifest(&root, "1.2.3", TARGET, &sums)?;
    assert_eq!(fs::read(root.join(MANIFEST_FILE))?, bytes);
    assert_eq!(fs::read_to_string(&sums)?, expected);

    Ok(())
}

#[test]
fn verification_requires_exact_files_bytes_and_original_metadata() -> Result<()> {
    let tmp = tempdir()?;
    let root = payload(tmp.path())?;
    let sums = tmp.path().join("SHA256SUMS");
    let manifest = build_manifest(&root, "1.2.3", TARGET, &sums)?;
    verify_bundle(&root, &read_manifest(&root)?)?;

    fs::write(root.join("bin/a"), b"abd")?;
    assert!(verify_bundle(&root, &manifest).is_err());
    fs::write(root.join("bin/a"), b"abc")?;
    fs::write(root.join("bin/extra"), b"")?;
    assert!(verify_bundle(&root, &manifest).is_err());
    fs::remove_file(root.join("bin/extra"))?;
    fs::remove_file(root.join("z"))?;
    assert!(verify_bundle(&root, &manifest).is_err());
    fs::write(root.join("z"), b"")?;
    verify_bundle(&root, &manifest)?;

    let mut json = serde_json::to_value(&manifest)?;
    json["components"][0]["bytes"] = json!(4);
    fs::write(root.join(MANIFEST_FILE), serde_json::to_vec(&json)?)?;
    assert!(verify_bundle(&root, &read_manifest(&root)?).is_err());

    build_manifest(&root, "1.2.4", TARGET, &sums)?;
    assert!(verify_bundle(&root, &manifest).is_err());
    fs::remove_file(root.join(MANIFEST_FILE))?;
    assert!(verify_bundle(&root, &manifest).is_err());

    Ok(())
}

fn document(paths: &[&str]) -> Value {
    let components: Vec<_> = paths
        .iter()
        .map(|path| json!({"path":path,"bytes":3,"sha256":ABC}))
        .collect();
    json!({"version":"1.2.3", "target":"windows-x86_64", "components":components})
}

#[test]
fn deserialization_rejects_unsafe_or_ambiguous_paths_even_on_linux() -> Result<()> {
    serde_json::from_value::<ReleaseManifest>(document(&["bin/CONSOLE.exe", "bin/a.exe"]))?;

    for path in [
        "",
        ".",
        "..",
        "bin/../a",
        "./a",
        "bin/./a",
        "a/",
        "a//b",
        "/a",
        "//host/a",
        r"a\b",
        r"\\server\a",
        "C:a",
        "C:/a",
        "a:b",
        "file\0",
        "a\nb",
        "a.",
        "a ",
        "AUX",
        "bin/Con .txt",
        "NUL.zip",
        "PRN/x",
        "lPt9",
        "com1.exe",
        "COM¹",
        "CONOUT$",
        "LONGNA~1",
        "a?b",
        "a|b",
        "a*b",
        "a<b",
        "a>b",
        "a\"b",
        "RELEASE-MANIFEST.JSON",
        "release-manifest.json/a",
    ] {
        assert!(
            serde_json::from_value::<ReleaseManifest>(document(&[path])).is_err(),
            "accepted {path:?}"
        );
    }

    for paths in [
        ["a", "a"],
        ["a", "A"],
        ["a", "A/b"],
        ["a/b", "a"],
        ["a/b", "A/c"],
    ] {
        assert!(
            serde_json::from_value::<ReleaseManifest>(document(&paths)).is_err(),
            "accepted {paths:?}"
        );
    }

    Ok(())
}

#[test]
fn metadata_rejects_unknown_fields_invalid_identities_and_empty_payloads() -> Result<()> {
    let good = document(&["a"]);
    serde_json::from_value::<ReleaseManifest>(good.clone())?;

    for (key, value) in [
        ("extra", json!(1)),
        ("version", json!("v1.2.3")),
        ("version", json!("01.2.3")),
        ("target", json!("other")),
        ("components", json!([])),
    ] {
        let mut invalid = good.clone();
        invalid[key] = value;
        assert!(
            serde_json::from_value::<ReleaseManifest>(invalid).is_err(),
            "accepted {key}"
        );
    }
    for (key, value) in [
        ("extra", json!(1)),
        ("bytes", json!(-1)),
        ("sha256", json!(ABC.to_uppercase())),
        ("sha256", json!("abcd")),
    ] {
        let mut invalid = good.clone();
        invalid["components"][0][key] = value;
        assert!(
            serde_json::from_value::<ReleaseManifest>(invalid).is_err(),
            "accepted {key}"
        );
    }

    Ok(())
}

#[test]
fn refuses_outputs_inside_payload_and_hardlinked_components() -> Result<()> {
    let tmp = tempdir()?;
    let root = payload(tmp.path())?;
    let sums = tmp.path().join("sums");
    let file = root.join("bin/a");

    assert!(build_manifest(&root, "1.2.3", TARGET, &file).is_err());
    assert_eq!(fs::read(&file)?, b"abc");
    let manifest = build_manifest(&root, "1.2.3", TARGET, &sums)?;
    fs::hard_link(&file, tmp.path().join("alias"))?;
    assert!(verify_bundle(&root, &manifest).is_err());
    assert!(build_manifest(&root, "1.2.3", TARGET, &sums).is_err());

    Ok(())
}

#[cfg(unix)]
#[test]
fn refuses_links_in_ancestors_payload_metadata_and_outputs() -> Result<()> {
    use std::os::unix::fs::symlink;

    let tmp = tempdir()?;
    let root = payload(tmp.path())?;
    let sums = tmp.path().join("sums");
    let manifest = build_manifest(&root, "1.2.3", TARGET, &sums)?;
    let alias = tmp.path().join("alias");
    symlink(tmp.path(), &alias)?;
    assert!(verify_bundle(&alias.join("bundle"), &manifest).is_err());
    assert!(build_manifest(&root, "1.2.3", TARGET, &alias.join("sums")).is_err());

    let output = tmp.path().join("out");
    symlink(&sums, &output)?;
    assert!(build_manifest(&root, "1.2.3", TARGET, &output).is_err());

    for name in ["bin/a", "bin", MANIFEST_FILE] {
        let original = root.join(name);
        let outside = tmp.path().join("outside");
        fs::rename(&original, &outside)?;
        symlink(&outside, &original)?;

        assert!(
            verify_bundle(&root, &manifest).is_err(),
            "verified link {name}"
        );
        assert!(
            build_manifest(&root, "1.2.3", TARGET, &sums).is_err(),
            "built through link {name}"
        );

        fs::remove_file(&original)?;
        fs::rename(&outside, &original)?;
        verify_bundle(&root, &manifest)?;
    }

    Ok(())
}
