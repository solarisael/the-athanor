use std::{net::Ipv4Addr, path::PathBuf};

use anyhow::{Context, Result};
use clap::Parser;
use hearth_ids::RoomKey;
use pulse_proxy::{Config, Sockets, router};
use tokio::net::TcpListener;

#[derive(Parser)]
#[command(about = "Serve Pulse on loopback. Set ATHANOR_TOKEN in the environment.")]
struct Args {
    #[arg(long, env = "ATHANOR_URL", hide_env_values = true)]
    host_url: String,
    #[arg(long, env = "PULSE_ASSETS")]
    assets: PathBuf,
    #[arg(long, env = "PULSE_ROOMS", value_delimiter = ',', required = true)]
    rooms: Vec<String>,
    #[arg(long, env = "PULSE_PORT", default_value_t = 4175)]
    port: u16,
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let config = Config {
        host_url: args.host_url,
        token: std::env::var("ATHANOR_TOKEN")
            .ok()
            .context("ATHANOR_TOKEN is required")?,
        assets: args.assets,
        rooms: args
            .rooms
            .into_iter()
            .map(RoomKey::parse)
            .collect::<Result<_, _>>()?,
    };
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, args.port)).await?;
    let address = listener.local_addr()?;
    let sockets = Sockets::default();
    let app = router(config, address, sockets.clone())?;

    println!("PULSE_LISTEN={address}");
    let result = axum::serve(listener, app)
        .with_graceful_shutdown(async {
            if let Err(error) = tokio::signal::ctrl_c().await {
                eprintln!("Cannot listen for shutdown: {error}");
            }
        })
        .await;
    sockets.shutdown().await;
    Ok(result?)
}
