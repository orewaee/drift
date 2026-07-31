mod rooms;
mod server;

use std::net::SocketAddr;

use anyhow::Context;
use clap::Parser;
use tracing_subscriber::EnvFilter;

#[derive(Debug, Parser)]
#[command(
    name = "drift-relay",
    about = "Signaling server for the Drift P2P tunneling utility"
)]
struct Args {
    /// Address to listen on for signaling connections.
    #[arg(long, default_value = "0.0.0.0:8787")]
    listen: String,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| "drift_relay=info".into()),
        )
        .init();

    let args = Args::parse();
    let addr: SocketAddr = args
        .listen
        .parse()
        .with_context(|| format!("invalid --listen address '{}'", args.listen))?;
    server::run(addr).await
}
