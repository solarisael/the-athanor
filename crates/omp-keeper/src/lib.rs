//! One room lock covers every generation, through the final child's reap.

mod host;

use anyhow::{Context, Result, bail};
use hearth::machines::{
    Transition,
    keeper_and_crane::{KeeperEvent as Event, KeeperPhase as Phase, step_keeper},
};
use hearth_ids::{RoomKey, UuidLower};
use host::Host;
use interactive_process::{InteractiveChild, InteractiveCommand};
use std::{ffi::OsString, path::Path};
use tokio::time::{Duration, Instant, sleep, timeout_at};
use uuid::Uuid;

const POLL: Duration = Duration::from_millis(100);
const VERIFY_LIMIT: Duration = Duration::from_secs(20);
const STOP_GRACE: Duration = Duration::from_secs(2);

pub struct Config<'a> {
    pub root: &'a Path,
    pub cwd: &'a Path,
    pub room: &'a str,
    pub host_url: &'a str,
    pub token: &'a str,
    /// Program followed by its unchanged arguments, including the session extension.
    pub argv: &'a [OsString],
    pub environment: Vec<(OsString, OsString)>,
}

/// The caller supplies the Tokio runtime (including its monotonic clock), shutdown
/// signal and transition sink. Await through shutdown: stopping the child may block
/// for the grace period. Normal exits propagate; an unproven restart is an error.
pub async fn run(
    config: Config<'_>,
    shutdown: impl Future<Output = ()>,
    mut record: impl FnMut(Transition),
) -> Result<i32> {
    let room = RoomKey::parse(config.room)?;
    let host = Host::new(config.host_url, &room, config.token)?;

    if config.argv.iter().any(|arg| {
        arg.as_encoded_bytes()
            .windows(config.token.len())
            .any(|bytes| bytes == config.token.as_bytes())
    }) {
        bail!("never pass ATHANOR_TOKEN on the command line");
    }

    let directory = config.root.join("rooms").join(room.as_str());
    release_store::ensure_dir(&directory)?;
    let _lock = release_store::lock_file(&directory.join("omp-keeper.lock"))
        .context("cannot acquire room keeper lock")?;

    let mut phase = Phase::Supervising;
    let mut child = None;
    let outcome = tokio::select! {
        biased;
        _ = shutdown => Ok(0),
        result = supervise(&config, &host, &mut child, &mut phase, &mut record) => result,
    };

    let stopped = child
        .map(|mut session| session.process.stop(STOP_GRACE))
        .transpose();

    if phase != Phase::Halted {
        // QueryingStatus has no Halt edge. A failed or interrupted query
        // leaves no proven intent; keep the transport error as the outcome.
        let event = match phase {
            Phase::QueryingStatus => Event::NoIntent,
            _ => Event::Halt,
        };
        let (_, transition) = step_keeper(config.room, phase, event)?;
        record(transition);
    }

    stopped.context("stopping keeper child")?;
    outcome
}

struct Session {
    process: InteractiveChild,
    id: UuidLower,
    verify_by: Instant,
}

async fn supervise(
    config: &Config<'_>,
    host: &Host<'_>,
    child: &mut Option<Session>,
    phase: &mut Phase,
    record: &mut impl FnMut(Transition),
) -> Result<i32> {
    let session = child.insert(Session::spawn(config, host)?);

    loop {
        let event = match *phase {
            Phase::Supervising => {
                let Some(exit) = session.process.try_wait()? else {
                    sleep(POLL).await;
                    continue;
                };
                let code = exit.code().context("keeper child terminated by signal")?;

                if code != 87 {
                    return Ok(code);
                }

                Event::ChildExit87
            }
            Phase::QueryingStatus => match host.present(session.id).await? {
                true => Event::IntentReady,
                false => Event::NoIntent,
            },
            Phase::Claiming => {
                host.claim(session.id).await?;
                Event::Claimed
            }
            Phase::Relaunching => {
                *session = Session::spawn(config, host)?;
                Event::Spawned
            }
            Phase::Verifying => {
                if !session.verified(host).await? {
                    continue;
                }

                Event::Verified
            }
            Phase::Halted => bail!("no restart intent for keeper child"),
        };

        let (next, transition) = step_keeper(config.room, *phase, event)?;
        *phase = next;
        record(transition);
    }
}

impl Session {
    fn spawn(config: &Config<'_>, host: &Host<'_>) -> Result<Self> {
        let (program, args) = config
            .argv
            .split_first()
            .context("missing keeper child command")?;
        let id = UuidLower::parse(&Uuid::new_v4().to_string())?;
        let mut command = InteractiveCommand::new(program);
        command.args(args).current_dir(config.cwd);

        for (key, value) in &config.environment {
            command.env(key, value);
        }

        let process = command
            .env("ATHANOR_URL", host.origin())
            .env("ATHANOR_TOKEN", config.token)
            .env("ATHANOR_ROOM", config.room)
            .env("ATHANOR_KEEPER_INSTANCE", id.to_string())
            .spawn()
            .context("launching keeper child")?;

        Ok(Self {
            process,
            id,
            verify_by: Instant::now() + VERIFY_LIMIT,
        })
    }

    async fn verified(&mut self, host: &Host<'_>) -> Result<bool> {
        let status = timeout_at(self.verify_by, host.present(self.id))
            .await
            .context("successor verification timed out")?;

        if Instant::now() >= self.verify_by {
            bail!("successor verification timed out");
        }
        if self.process.try_wait()?.is_some() {
            bail!("keeper successor exited before verification");
        }

        let present = status?;

        if !present {
            sleep(POLL).await;
        }

        Ok(present)
    }
}
