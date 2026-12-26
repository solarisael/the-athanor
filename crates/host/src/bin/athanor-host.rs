use std::{io::Write, net::SocketAddr, path::PathBuf};

use anyhow::{Context, Result, bail};
use clap::{Parser, ValueEnum};
use embedding_config::EmbeddingArgs;
use jev_config::JevArgs;
use hearth_ids::RoomKey;
use house_runtime::{Config, House, Mode, RoomSource};
use std::{fs, io::ErrorKind, path::Path};
use tokio::net::TcpListener;

#[derive(Clone, Copy, ValueEnum)]
enum Backend {
    Postgres,
    Vault,
}

/// Serve a local House. Supply secrets through the environment, not the command line.
#[derive(Parser)]
struct Args {
    #[arg(long, env = "ATHANOR_MODE", value_enum)]
    mode: Backend,
    #[arg(long, env = "ATHANOR_BIND", default_value = "127.0.0.1:0")]
    bind: SocketAddr,
    #[arg(long, env = "ATHANOR_TOKEN", hide_env_values = true)]
    token: String,
    #[arg(long, env = "ATHANOR_STATE_DIR")]
    state_dir: PathBuf,
    #[arg(long, env = "ATHANOR_VAULT_DIR", required_if_eq("mode", "vault"))]
    vault_dir: Option<PathBuf>,
    /// Repeat for a configured room set. Omit in Postgres mode to follow active spirits.
    #[arg(long = "room", env = "ATHANOR_ROOMS", value_delimiter = ',', value_parser = parse_room, required_if_eq("mode", "vault"))]
    rooms: Vec<RoomKey>,
    #[arg(
        long,
        env = "DATABASE_URL",
        hide_env_values = true,
        required_if_eq("mode", "postgres")
    )]
    database_url: Option<String>,
    #[arg(
        long,
        env = "NATS_URL",
        hide_env_values = true,
        required_if_eq("mode", "postgres")
    )]
    nats_url: Option<String>,
    // Optional in Postgres mode. Vault never reads these values.
    #[command(flatten)]
    embedding: EmbeddingArgs,
    // Optional opt-in TypeSafe/Jev judge. Vault and disabled runs ignore these values.
    #[command(flatten)]
    jev: JevArgs,
}

fn parse_room(raw: &str) -> Result<RoomKey, String> {
    RoomKey::parse(raw).map_err(|err| err.to_string())
}

impl Args {
    fn config(self) -> Result<(Config, String)> {
        if !self.bind.ip().is_loopback() {
            bail!("the House requires a loopback listener");
        }
        if self.token.len() < 32 || !self.token.bytes().all(|byte| byte.is_ascii_graphic()) {
            bail!("provide a bearer token of at least 32 printable non-space ASCII bytes");
        }
        if !self.state_dir.is_absolute() {
            bail!("--state-dir must be absolute");
        }

        let mode = match self.mode {
            Backend::Vault => {
                let root = self.vault_dir.context("missing --vault-dir")?;

                if !root.is_absolute() || self.rooms.is_empty() {
                    bail!("Vault requires an absolute root and at least one room");
                }

                Mode::Vault {
                    root,
                    rooms: self.rooms,
                }
            }
            Backend::Postgres => Mode::Postgres {
                database_url: self.database_url.context("missing --database-url")?,
                nats_url: self.nats_url.context("missing --nats-url")?,
                embed_client: self.embedding.client()?,
                jev_client: self.jev.client()?,
                source: if self.rooms.is_empty() {
                    RoomSource::Spirits
                } else {
                    RoomSource::Configured(self.rooms)
                },
            },
        };
        let secret = house_secret(&self.state_dir)?;
        let config = Config {
            state_dir: self.state_dir,
            secret,
            mode,
        };

        Ok((config, self.token))
    }
}

/// Rotating an HTTP bearer must not rotate the House's durable capabilities.
/// Publish a complete private key without replacing a concurrent winner.
fn house_secret(root: &Path) -> Result<[u8; 32]> {
    fs::create_dir_all(root)?;
    let path = root.join("house.key");

    if !path.try_exists()? {
        let mut bytes = [0; 32];
        getrandom::fill(&mut bytes).map_err(|_| anyhow::anyhow!("House entropy unavailable"))?;
        let mut draft = tempfile::NamedTempFile::new_in(root)?;
        draft.write_all(&bytes)?;
        draft.as_file().sync_all()?;

        if let Err(err) = draft.persist_noclobber(&path)
            && err.error.kind() != ErrorKind::AlreadyExists
        {
            return Err(err.error.into());
        }
        #[cfg(unix)]
        fs::File::open(root)?.sync_all()?;
    }

    let meta = path.symlink_metadata()?;

    if !meta.is_file() || meta.len() != 32 {
        bail!("expected a regular 32-byte House key");
    }

    fs::read(path)?
        .try_into()
        .map_err(|_| anyhow::anyhow!("invalid House key"))
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let Ok(mut terminate) = signal(SignalKind::terminate()) else {
            return;
        };
        tokio::select! {
            _ = terminate.recv() => (),
            _ = tokio::signal::ctrl_c() => (),
        }
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let bind = args.bind;
    let (config, token) = args.config()?;
    let listener = TcpListener::bind(bind).await?;
    let house = House::start(config).await.map_err(|error| {
        anyhow::anyhow!(
            "House initialization failed: {}",
            protocol::redact_secrets(&format!("{error:#}"))
        )
    })?;
    let app = host::router(house.clone(), token);
    writeln!(
        std::io::stdout().lock(),
        "ATHANOR_LISTEN={}",
        listener.local_addr()?
    )?;
    std::io::stdout().flush()?;

    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            shutdown_signal().await;
            house.shutdown().await;
        })
        .await?;
    Ok(())
}
