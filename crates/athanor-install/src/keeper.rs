use std::env;
use std::ffi::OsString;
use std::io::{self, Write};
use std::sync::Arc;

use anyhow::{Context, Result};
use clap::Args;
use tokio::{runtime::Builder, sync::Notify};

use crate::paths::Installation;

#[derive(Args)]
pub struct Session {
    #[command(flatten)]
    installation: Installation,
    #[arg(long)]
    room: String,
    #[arg(long)]
    host_url: String,
    /// Child program and arguments, including -e PATH for the OMP keeper extension.
    #[arg(last = true, required = true, num_args = 1.., value_name = "PROGRAM")]
    argv: Vec<OsString>,
}

impl Session {
    pub fn run(self) -> Result<i32> {
        let root = self.installation.resolve()?;
        let cwd = env::current_dir()?;
        // VarError::NotUnicode contains the original bytes. Never log it.
        let token = env::var("ATHANOR_TOKEN")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .context("set ATHANOR_TOKEN to a nonempty UTF-8 bearer token")?;
        let config = omp_keeper::Config {
            root: &root,
            cwd: &cwd,
            room: &self.room,
            host_url: &self.host_url,
            token: &token,
            argv: &self.argv,
            environment: env::vars_os().collect(),
        };

        // notify_one retains an interrupt received before the first poll.
        let stop = Arc::new(Notify::new());
        let signal = Arc::clone(&stop);
        ctrlc::set_handler(move || signal.notify_one())?;
        let runtime = Builder::new_current_thread().enable_all().build()?;

        runtime.block_on(omp_keeper::run(config, stop.notified(), |step| {
            // Losing stderr must not unwind the supervisor and abandon its child.
            let _ = writeln!(
                io::stderr(),
                "keeper {} {} {}",
                step.from,
                step.event,
                step.to
            );
        }))
    }
}
