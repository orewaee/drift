mod cli;
mod signaling;
mod swarm;
mod tunnel;

use std::net::SocketAddr;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::{Context, anyhow, bail};
use clap::Parser;
use drift_proto::{
    ClientMessage, PeerAddresses, RelayError, generate_room_code, normalize_room_code,
};
use libp2p::identity::Keypair;
use libp2p::{Multiaddr, PeerId};
use tracing_subscriber::EnvFilter;

use crate::cli::{Cli, Command, ConnectArgs, HostArgs};
use crate::signaling::{SignalingError, await_peer};
use crate::swarm::{Net, NetEvent, TUNNEL_PROTOCOL};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(45);
const LISTEN_ADDR_TIMEOUT: Duration = Duration::from_secs(10);
const LISTEN_ADDR_QUIET: Duration = Duration::from_millis(300);
const MAX_ROOM_CODE_ATTEMPTS: usize = 5;
const MAX_DIAL_ATTEMPTS: usize = 3;

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "drift=info".into()))
        .init();

    let cli = Cli::parse();
    match run(cli).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run(cli: Cli) -> anyhow::Result<()> {
    match cli.command {
        Command::Host(args) => run_host(args).await,
        Command::Connect(args) => run_connect(args).await,
    }
}

async fn run_host(args: HostArgs) -> anyhow::Result<()> {
    let keypair = Keypair::generate_ed25519();
    let peer_id = keypair.public().to_peer_id();
    let (mut net, mut control) = swarm::spawn(keypair);

    let incoming = control
        .accept(TUNNEL_PROTOCOL)
        .context("tunnel protocol already registered")?;
    let target = SocketAddr::new(args.local_host, args.local_port);
    tokio::spawn(async move {
        if let Err(err) = tunnel::serve_host(target, incoming).await {
            tracing::error!("tunnel server ended: {err:#}");
        }
    });

    let addresses = wait_for_listen_addresses(&mut net).await?;

    for _ in 0..MAX_ROOM_CODE_ATTEMPTS {
        let code = generate_room_code();
        println!("Room Code: {code}");
        println!("Waiting for peer...");
        match await_peer(
            &args.relay,
            ClientMessage::Host {
                code: code.clone(),
                peer_id: peer_id.to_string(),
                addresses: address_strings(&addresses),
                local_port: args.local_port,
            },
        )
        .await
        {
            Ok(peer) => {
                let peer_id = parse_peer(&peer.peer_id)?;
                establish(&mut net, peer_id, candidate_addresses(&peer)).await?;
                println!("Peer connected! Tunnel is active.");
                return await_session(&mut net).await;
            }
            Err(SignalingError::Relay(RelayError::CodeTaken)) => {
                tracing::warn!("room code {code} is already in use, trying another");
            }
            Err(err) => return Err(err.into()),
        }
    }
    bail!("could not claim a free room code after {MAX_ROOM_CODE_ATTEMPTS} attempts")
}

async fn run_connect(args: ConnectArgs) -> anyhow::Result<()> {
    let code = normalize_room_code(&args.code)
        .ok_or_else(|| anyhow!("room code must be exactly 6 uppercase letters (A-Z)"))?;
    let keypair = Keypair::generate_ed25519();
    let peer_id = keypair.public().to_peer_id();
    let (mut net, control) = swarm::spawn(keypair);

    let addresses = wait_for_listen_addresses(&mut net).await?;

    println!("Establishing P2P connection...");
    let peer = match await_peer(
        &args.relay,
        ClientMessage::Join {
            code: code.clone(),
            peer_id: peer_id.to_string(),
            addresses: address_strings(&addresses),
        },
    )
    .await
    {
        Ok(peer) => peer,
        Err(SignalingError::Relay(RelayError::NotFound)) => {
            bail!("room code {code} was not found or has expired");
        }
        Err(err) => return Err(err.into()),
    };

    let peer_id = parse_peer(&peer.peer_id)?;
    let listen_port = args.listen_port.unwrap_or(peer.local_port);
    let listen_addr = SocketAddr::new(args.listen_host, listen_port);

    establish(&mut net, peer_id, candidate_addresses(&peer)).await?;

    println!("Connection established! Listening on {listen_addr}");
    tokio::spawn(async move {
        if let Err(err) = tunnel::serve_player(listen_addr, control, peer_id).await {
            tracing::error!("player tunnel ended: {err:#}");
        }
    });

    await_session(&mut net).await
}

async fn establish(
    net: &mut Net,
    peer_id: PeerId,
    candidates: Vec<Multiaddr>,
) -> anyhow::Result<()> {
    for attempt in 0..MAX_DIAL_ATTEMPTS {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        tracing::debug!(%peer_id, ?candidates, "dialing peer");
        net.dial(peer_id, candidates.clone());
        match tokio::time::timeout(CONNECT_TIMEOUT, wait_for_connection(net, peer_id)).await {
            Ok(Ok(())) => return Ok(()),
            Ok(Err(())) => tracing::warn!("hole punch attempt {} failed", attempt + 1),
            Err(_) => bail!("timed out waiting for a P2P connection to the peer"),
        }
    }
    bail!("could not establish a P2P connection to the peer")
}

async fn wait_for_connection(net: &mut Net, peer_id: PeerId) -> Result<(), ()> {
    while let Some(event) = net.next().await {
        match event {
            NetEvent::Connected { peer_id: connected } if connected == peer_id => return Ok(()),
            NetEvent::DialFailed {
                peer_id: failed,
                error,
            } if failed == peer_id => {
                tracing::warn!(%failed, "dial failed: {error}");
                return Err(());
            }
            _ => {}
        }
    }
    Err(())
}

async fn wait_for_listen_addresses(net: &mut Net) -> anyhow::Result<Vec<Multiaddr>> {
    tokio::time::timeout(LISTEN_ADDR_TIMEOUT, async {
        let mut addrs = Vec::new();
        loop {
            let event = match tokio::time::timeout(LISTEN_ADDR_QUIET, net.next()).await {
                Ok(Some(NetEvent::ListenAddrs(update))) => update,
                _ => return addrs,
            };
            let before = addrs.len();
            for addr in event {
                if !addrs.contains(&addr) {
                    tracing::debug!(%addr, "discovered listen address");
                    addrs.push(addr);
                }
            }
            if addrs.len() == before {
                return addrs;
            }
        }
    })
    .await
    .context("timed out waiting for the QUIC listener to start")
}

async fn await_session(net: &mut Net) -> anyhow::Result<()> {
    loop {
        tokio::select! {
            event = net.next() => {
                let Some(event) = event else {
                    bail!("network task terminated unexpectedly");
                };
                if let NetEvent::Disconnected { peer_id } = event {
                    bail!("connection to peer {peer_id} was lost");
                }
            }
            _ = tokio::signal::ctrl_c() => {
                tracing::info!("interrupt received, shutting down");
                return Ok(());
            }
        }
    }
}

fn parse_peer(peer_id: &str) -> anyhow::Result<PeerId> {
    peer_id
        .parse()
        .with_context(|| format!("relay sent an invalid peer id '{peer_id}'"))
}

fn candidate_addresses(peer: &PeerAddresses) -> Vec<Multiaddr> {
    let mut out = Vec::new();
    for addr in &peer.addresses {
        let full = format!("{addr}/p2p/{}", peer.peer_id);
        if let Ok(addr) = full.parse::<Multiaddr>()
            && !out.contains(&addr)
        {
            out.push(addr);
        }
    }
    out
}

fn address_strings(addresses: &[Multiaddr]) -> Vec<String> {
    addresses.iter().map(ToString::to_string).collect()
}
