mod gate;
mod keeper;
mod launch;
mod paths;

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use anyhow::Result;
use clap::{Parser, Subcommand, ValueEnum};
use install_engine as engine;
use paths::{Installation, checked};
use semver::Version;
use serde::Serialize;

/// Install, verify and run The Athanor.
#[derive(Parser)]
#[command(name = "athanor")]
enum Cli {
    #[command(flatten)]
    Manage(Manage),
    /// Record evidence and check a Git tree against its proof contract.
    #[command(subcommand)]
    Gate(gate::Gate),
    /// Build or verify an unpacked release without opening an installation.
    #[command(subcommand)]
    Manifest(Manifest),
    /// Start the verified active Host or Pulse proxy. Requires ATHANOR_TOKEN.
    Run {
        #[command(flatten)]
        installation: Installation,
        #[arg(value_enum)]
        service: Service,
    },
    /// Supervise an interactive room session. Requires ATHANOR_TOKEN.
    Keeper(keeper::Session),
}

#[derive(Subcommand)]
enum Manage {
    /// Verify and activate a release in a new installation.
    Install {
        #[command(flatten)]
        installation: Installation,
        #[arg(long)]
        bundle: PathBuf,
        #[arg(long, value_parser = ["vault", "postgres"])]
        mode: String,
    },
    /// Activate a newer release without changing the storage mode.
    #[command(visible_alias = "upgrade")]
    Update {
        #[command(flatten)]
        installation: Installation,
        #[arg(long)]
        bundle: PathBuf,
    },
    /// Restore the previous verified release.
    Rollback(Installation),
    /// Recover an interrupted activation or rollback.
    Recover(Installation),
    /// Show the active release, storage mode, journal phase and cached update.
    Status(Installation),
    /// Verify the release and installation layout and show local status.
    Doctor(Installation),
    /// Compare the installed version with GitHub Releases. Never installs an update.
    CheckUpdate {
        #[command(flatten)]
        installation: Installation,
        #[arg(long, default_value = update_check::DEFAULT_API_URL)]
        api_url: String,
        /// Maximum cache age in seconds. Use zero to force a fresh check.
        #[arg(long, default_value_t = update_check::DEFAULT_TTL_SECS)]
        ttl_secs: u64,
    },
    /// Remove the active release pointer without deleting user data.
    Uninstall(Installation),
}

#[derive(Subcommand)]
enum Manifest {
    /// Write release-manifest.json and an external SHA256SUMS file.
    Build {
        #[arg(long)]
        bundle: PathBuf,
        #[arg(long)]
        version: String,
        #[arg(long)]
        target: String,
        #[arg(long)]
        sums: PathBuf,
    },
    /// Check all files against release-manifest.json.
    Verify {
        #[arg(long)]
        bundle: PathBuf,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Service {
    Host,
    Pulse,
}

fn main() -> Result<()> {
    match Cli::parse() {
        Cli::Gate(command) => gate::execute(command),
        Cli::Manage(command) => {
            // Even a status read can recover an interrupted journal. Let the
            // transaction settle and report its real outcome before exiting.
            ctrlc::set_handler(|| eprintln!("Finishing the current operation before exiting."))?;
            manage(command)
        }
        Cli::Manifest(command) => manifest(command),
        Cli::Run {
            installation,
            service,
        } => {
            let root = installation.resolve()?;
            let (active, mode) = engine::active(&root)?;

            launch::run(&root, &active, &mode, service == Service::Pulse)
        }
        Cli::Keeper(session) => std::process::exit(session.run()?),
    }
}

fn manage(command: Manage) -> Result<()> {
    match command {
        Manage::Install {
            installation,
            bundle,
            mode,
        } => emit(&engine::install(
            &installation.resolve()?,
            &checked(&bundle)?,
            &mode,
        )?),
        Manage::Update {
            installation,
            bundle,
        } => emit(&engine::update(
            &installation.resolve()?,
            &checked(&bundle)?,
        )?),
        Manage::Rollback(site) => emit(&engine::rollback(&site.resolve()?)?),
        Manage::Recover(site) => emit(&engine::recover(&site.resolve()?)?),
        Manage::Status(site) => {
            let root = site.resolve()?;
            show_status(&root, engine::status(&root)?)
        }
        Manage::Doctor(site) => {
            let root = site.resolve()?;
            show_status(&root, engine::doctor(&root)?)
        }
        Manage::CheckUpdate {
            installation,
            api_url,
            ttl_secs,
        } => {
            let root = installation.resolve()?;
            let installed = Version::parse(&engine::status(&root)?.version)?;

            emit(&update_check::check(&root, &installed, &api_url, ttl_secs)?)
        }
        Manage::Uninstall(site) => {
            engine::uninstall(&site.resolve()?)?;
            emit(&"uninstalled")
        }
    }
}

fn show_status(root: &Path, status: engine::Status) -> Result<()> {
    #[derive(Serialize)]
    struct Summary {
        #[serde(flatten)]
        status: engine::Status,
        cached_update: Option<update_check::Report>,
    }

    let installed = Version::parse(&status.version)?;
    let cached_update = update_check::cached(root, &installed)?;

    emit(&Summary {
        status,
        cached_update,
    })
}

fn manifest(command: Manifest) -> Result<()> {
    let manifest = match command {
        Manifest::Build {
            bundle,
            version,
            target,
            sums,
        } => release_manifest::build_manifest(
            &checked(&bundle)?,
            &version,
            &target,
            &checked(&sums)?,
        )?,
        Manifest::Verify { bundle } => {
            let dir = checked(&bundle)?;
            let metadata = release_manifest::read_manifest(&dir)?;
            release_manifest::verify_bundle(&dir, &metadata)?;

            metadata
        }
    };

    emit(&manifest)
}

fn emit(value: &impl Serialize) -> Result<()> {
    let mut out = io::stdout().lock();
    serde_json::to_writer(&mut out, value)?;
    writeln!(out)?;

    Ok(())
}
