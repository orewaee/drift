use std::net::IpAddr;

use clap::{Args, Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(name = "drift", about = "P2P tunneling utility", version)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Expose a local TCP port to a remote peer.
    Host(HostArgs),
    /// Connect to a remote host's exposed port via a room code.
    Connect(ConnectArgs),
}

#[derive(Debug, Args)]
pub struct HostArgs {
    /// Address of the signaling relay server.
    #[arg(long, default_value = "127.0.0.1:8787")]
    pub relay: String,

    /// Local TCP port to expose to the remote peer.
    #[arg(long)]
    pub local_port: u16,

    /// Local interface hosting the exposed port.
    #[arg(long, default_value = "127.0.0.1")]
    pub local_host: IpAddr,
}

#[derive(Debug, Args)]
pub struct ConnectArgs {
    /// Address of the signaling relay server.
    #[arg(long, default_value = "127.0.0.1:8787")]
    pub relay: String,

    /// 6-character room code to join.
    #[arg(long)]
    pub code: String,

    /// Local port to listen on. Defaults to the host's exposed port.
    #[arg(long)]
    pub listen_port: Option<u16>,

    /// Local interface to listen on.
    #[arg(long, default_value = "127.0.0.1")]
    pub listen_host: IpAddr,
}
