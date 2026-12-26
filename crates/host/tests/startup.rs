//! Runs the compiled Host with an explicit environment and no database or broker.

use std::{
    io::{BufRead, BufReader},
    path::Path,
    process::{Command, Stdio},
};

use anyhow::{Context, Result};

const EMBED_VARS: [&str; 4] = [
    "ATHANOR_EMBED_URL",
    "ATHANOR_EMBED_MODEL",
    "ATHANOR_EMBED_DIMENSIONS",
    "ATHANOR_EMBED_TIMEOUT_SECS",
];

const JEV_VARS: [&str; 6] = [
    "ATHANOR_JEV_ENABLED",
    "TYPESAFE_API_KEY",
    "ATHANOR_JEV_URL",
    "ATHANOR_JEV_MODEL",
    "ATHANOR_JEV_TURN_TIMEOUT_MS",
    "ATHANOR_JEV_GIGA_TIMEOUT_MS",
];

fn host(dir: &Path, mode: &str) -> Command {
    let mut host = Command::new(env!("CARGO_BIN_EXE_athanor-host"));

    for name in EMBED_VARS.iter().chain(&JEV_VARS) {
        host.env_remove(name);
    }
    host.env("ATHANOR_MODE", mode)
        .env("ATHANOR_BIND", "127.0.0.1:0")
        .env("ATHANOR_TOKEN", "startup-test-bearer-with-enough-bytes")
        .env("ATHANOR_STATE_DIR", dir.join("state"))
        .env("ATHANOR_VAULT_DIR", dir.join("vault"))
        .env("ATHANOR_ROOMS", "study")
        // SQLx refuses this before opening a socket.
        .env("DATABASE_URL", "not-a-database")
        .env("NATS_URL", "nats://127.0.0.1:1")
        .stdin(Stdio::null());
    host
}

#[test]
fn vault_ignores_malformed_provider_settings() -> Result<()> {
    let dir = tempfile::tempdir()?;
    std::fs::create_dir_all(dir.path().join("vault/study"))?;
    let mut host = host(dir.path(), "vault");

    for name in EMBED_VARS.iter().chain(&JEV_VARS) {
        host.env(name, "not valid");
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        host.env(EMBED_VARS[2], std::ffi::OsStr::from_bytes(b"\xff"));
        host.env(JEV_VARS[0], std::ffi::OsStr::from_bytes(b"\xff"));
    }
    let mut child = host.stdout(Stdio::piped()).spawn()?;
    let mut line = String::new();
    let read = BufReader::new(child.stdout.take().context("missing stdout")?).read_line(&mut line);
    child.kill()?;
    child.wait()?;
    read?;

    assert!(line.starts_with("ATHANOR_LISTEN=127.0.0.1:"), "{line:?}");
    Ok(())
}

#[test]
fn postgres_reads_the_jev_switch_from_the_environment() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let failure = |switch: &str, key: Option<&str>| -> Result<String> {
        let mut host = host(dir.path(), "postgres");
        host.env(JEV_VARS[0], switch);
        if let Some(key) = key {
            host.env(JEV_VARS[1], key);
        }
        let output = host.output()?;
        assert!(!output.status.success());
        Ok(String::from_utf8(output.stderr)?)
    };

    for on in ["1", "true", "TRUE", "yes", "Yes", "on"] {
        let error = failure(on, None)?;
        assert!(error.contains("requires TYPESAFE_API_KEY"), "{on}: {error}");
        // A complete setting passes configuration and stops at the unusable database URL.
        let error = failure(on, Some("sk-secret"))?;
        assert!(error.contains("House initialization failed"), "{on}: {error}");
    }
    for off in ["0", "false", "no", "off", "", " "] {
        let error = failure(off, None)?;
        assert!(error.contains("House initialization failed"), "{off}: {error}");
    }
    let error = failure("maybe", Some("sk-secret"))?;
    assert!(error.contains("ATHANOR_JEV_ENABLED must be 1 or 0"), "{error}");
    assert!(!error.contains("sk-secret"), "{error}");
    Ok(())
}

#[test]
fn postgres_refuses_partial_embedding_settings_before_startup() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let failure = |vars: &[(&str, &str)]| -> Result<String> {
        let output = host(dir.path(), "postgres")
            .envs(vars.iter().copied())
            .output()?;
        assert!(!output.status.success());
        Ok(String::from_utf8(output.stderr)?)
    };
    let url = (EMBED_VARS[0], "http://127.0.0.1:11434");
    let model = (EMBED_VARS[1], "nemotron:latest");

    for half in [url, model] {
        let error = failure(&[half])?;
        assert!(error.contains("set both"), "{error}");
        assert!(!dir.path().join("state").exists());
    }

    // Both valid settings pass configuration and stop at the unusable database URL.
    for error in [failure(&[])?, failure(&[url, model])?] {
        assert!(error.contains("House initialization failed"), "{error}");
    }
    Ok(())
}
