//! The installer selects a verified binary. Its working data never lives inside a release.
use anyhow::{Context, Result};
use std::{env, path::Path, process::Command};

pub fn run(root: &Path, active: &Path, mode: &str, pulse: bool) -> Result<()> {
    let name = if pulse { "pulse-proxy" } else { "athanor-host" };
    let mut child = Command::new(
        active
            .join("bin")
            .join(format!("{name}{}", env::consts::EXE_SUFFIX)),
    );

    if pulse {
        child
            .env_remove("DATABASE_URL")
            .env_remove("NATS_URL")
            .env("PULSE_ASSETS", active.join("pulse"))
            .env(
                "PULSE_ROOMS",
                env::var_os("PULSE_ROOMS")
                    .or_else(|| env::var_os("ATHANOR_ROOMS"))
                    .unwrap_or_else(|| "study".into()),
            )
            .env(
                "ATHANOR_URL",
                env::var_os("ATHANOR_URL").unwrap_or_else(|| "http://127.0.0.1:4174".into()),
            );
    } else {
        child
            .env("ATHANOR_MODE", mode)
            .env("ATHANOR_STATE_DIR", root.join("state"))
            .env(
                "ATHANOR_BIND",
                env::var_os("ATHANOR_BIND").unwrap_or_else(|| "127.0.0.1:4174".into()),
            );

        if mode == "vault" {
            child
                .env_remove("DATABASE_URL")
                .env_remove("NATS_URL")
                .env("ATHANOR_VAULT_DIR", root.join("vault"))
                .env(
                    "ATHANOR_ROOMS",
                    env::var_os("ATHANOR_ROOMS").unwrap_or_else(|| "study".into()),
                );
        }
    }

    start(child).context("could not run the active release")
}

// Keep the service manager's PID and deliver signals directly to the server.
#[cfg(unix)]
fn start(mut child: Command) -> Result<()> {
    use std::os::unix::process::CommandExt;
    Err(child.exec().into())
}

#[cfg(windows)]
fn start(mut child: Command) -> Result<()> {
    let status = child.status()?;
    anyhow::ensure!(status.success(), "server exited with {status}");

    Ok(())
}
