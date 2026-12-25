use std::fs;
use std::path::Path;
use std::process::Command;

use anyhow::Result;
use tempfile::tempdir;

fn athanor(dir: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_athanor"));
    command.current_dir(dir).env_clear();

    command
}

#[test]
fn scrubbed_home_cannot_bypass_the_live_tree_fence() -> Result<()> {
    let work = tempdir()?;
    let base = work.path();

    for root in [".local/state/athanor", "Projects/the-athanor/subdir"] {
        let output = athanor(base).args(["recover", "--root", root]).output()?;

        assert_eq!(output.status.code(), Some(1));
        assert!(String::from_utf8(output.stderr)?.contains("protected live Athanor path"));
        assert!(!base.join(root).try_exists()?);
    }

    Ok(())
}

#[test]
fn verification_detects_equal_length_replacement_without_regenerating_metadata() -> Result<()> {
    let work = tempdir()?;
    let base = work.path();
    let bundle = base.join("release files");
    fs::create_dir(&bundle)?;
    fs::write(bundle.join("asset"), b"original")?;

    let build = athanor(base)
        .args([
            "manifest",
            "build",
            "--bundle",
            "release files",
            "--version",
            "v1.2.3",
            "--target",
            "linux-x86_64",
            "--sums",
            "SHA256SUMS",
        ])
        .output()?;

    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert!(base.join("SHA256SUMS").is_file());
    let metadata = bundle.join("release-manifest.json");
    let original = fs::read(&metadata)?;
    let parsed: serde_json::Value = serde_json::from_slice(&original)?;
    assert_eq!(parsed["version"], "1.2.3");

    let mut verify = athanor(base);
    verify.args(["manifest", "verify", "--bundle"]).arg(&bundle);
    assert!(verify.output()?.status.success());

    fs::write(bundle.join("asset"), b"modified")?;
    assert_eq!(verify.output()?.status.code(), Some(1));
    assert_eq!(fs::read(metadata)?, original);

    Ok(())
}

#[cfg(unix)]
#[test]
fn keeper_preserves_child_flags_and_exit_code_without_printing_the_bearer() -> Result<()> {
    let work = tempdir()?;
    let script = r#"
        test "$#" = 3 && test "$1" = '--root' && test "$2" = 'two words' && test "$3" = '--help' || exit 5
        test "$ATHANOR_ROOM" = study && test -n "$ATHANOR_KEEPER_INSTANCE" && test -n "$ATHANOR_TOKEN" || exit 6
        exit 23
    "#;
    let output = athanor(work.path())
        .env("XDG_DATA_HOME", work.path())
        .env("ATHANOR_TOKEN", "secret-never-on-argv-or-in-diagnostics")
        .args([
            "keeper",
            "--room",
            "study",
            "--host-url",
            "http://127.0.0.1:1",
            "--",
            "/bin/sh",
            "-c",
            script,
            "child",
            "--root",
            "two words",
            "--help",
        ])
        .output()?;

    assert_eq!(output.status.code(), Some(23));
    assert!(
        work.path()
            .join("athanor/rooms/study/omp-keeper.lock")
            .is_file()
    );
    assert!(!String::from_utf8(output.stderr)?.contains("secret-never-on-argv"));
    assert!(!String::from_utf8(output.stdout)?.contains("secret-never-on-argv"));

    Ok(())
}

#[cfg(unix)]
#[test]
fn invalid_utf8_in_a_bearer_is_not_reflected_in_errors() -> Result<()> {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let work = tempdir()?;
    let output = athanor(work.path())
        .env("ATHANOR_TOKEN", OsStr::from_bytes(b"sensitive-value\xff"))
        .args([
            "keeper",
            "--root",
            "isolated",
            "--room",
            "study",
            "--host-url",
            "http://127.0.0.1:1",
            "--",
            "/bin/true",
        ])
        .output()?;
    let message = String::from_utf8_lossy(&output.stderr);

    assert_eq!(output.status.code(), Some(1));
    assert!(message.contains("ATHANOR_TOKEN"));
    assert!(!message.contains("sensitive-value"));
    assert!(!work.path().join("isolated").try_exists()?);

    Ok(())
}
