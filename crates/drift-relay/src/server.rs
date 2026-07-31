use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use anyhow::{Context, anyhow};
use drift_proto::{
    ClientMessage, RelayError, RelayMessage, decode_message, derive_public_addr,
    encode_message_line,
};
use tokio::io::{AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader, Lines};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex, mpsc};
use tracing::{debug, info, warn};

use crate::rooms::{Peer, RoomStore};

pub async fn run(listen_addr: SocketAddr) -> anyhow::Result<()> {
    let listener = TcpListener::bind(listen_addr)
        .await
        .with_context(|| format!("failed to bind {listen_addr}"))?;
    let store = Arc::new(Mutex::new(RoomStore::new()));
    info!(%listen_addr, "drift-relay listening");
    loop {
        let (socket, peer) = listener.accept().await?;
        let store = store.clone();
        tokio::spawn(async move {
            if let Err(err) = handle_connection(socket, peer, store).await {
                warn!(%peer, "connection error: {err:#}");
            }
        });
    }
}

async fn handle_connection(
    socket: TcpStream,
    peer: SocketAddr,
    store: Arc<Mutex<RoomStore>>,
) -> anyhow::Result<()> {
    let (reader, writer) = socket.into_split();
    let mut lines = BufReader::new(reader).lines();

    let greeting = lines
        .next_line()
        .await?
        .ok_or_else(|| anyhow!("connection closed before greeting"))?;
    let msg: ClientMessage = decode_message(&greeting).context("malformed greeting")?;

    match msg {
        ClientMessage::Host {
            code,
            peer_id,
            addresses,
            local_port,
        } => {
            let peer = with_public_addr(
                Peer {
                    peer_id,
                    addresses,
                    local_port,
                },
                peer.ip(),
            );
            handle_host(&code, writer, &mut lines, &store, peer).await
        }
        ClientMessage::Join {
            code,
            peer_id,
            addresses,
        } => handle_join(&code, peer.ip(), writer, &store, peer_id, addresses).await,
    }
}

async fn handle_host(
    code: &str,
    mut writer: OwnedWriteHalf,
    lines: &mut Lines<BufReader<OwnedReadHalf>>,
    store: &Arc<Mutex<RoomStore>>,
    peer: Peer,
) -> anyhow::Result<()> {
    let (notify, mut matched) = mpsc::unbounded_channel();
    {
        let mut store = store.lock().await;
        if let Err(err) = store.register_host(code, peer, notify) {
            return reject(&mut writer, err).await;
        }
    }

    send(
        &mut writer,
        &RelayMessage::Registered {
            code: code.to_string(),
        },
    )
    .await?;
    info!(room = %code, "host registered");

    tokio::select! {
        peer_info = matched.recv() => {
            match peer_info {
                Some(peer_info) => {
                    send(&mut writer, &RelayMessage::PeerInfo { peer: peer_info }).await?;
                    info!(room = %code, "host matched");
                }
                None => {
                    store.lock().await.remove(code);
                    debug!(room = %code, "host left before a peer joined");
                }
            }
        }
        _ = lines.next_line() => {
            store.lock().await.remove(code);
            debug!(room = %code, "host disconnected while waiting");
        }
    }
    Ok(())
}

async fn handle_join(
    code: &str,
    peer_ip: IpAddr,
    mut writer: OwnedWriteHalf,
    store: &Arc<Mutex<RoomStore>>,
    peer_id: String,
    addresses: Vec<String>,
) -> anyhow::Result<()> {
    let (host, guest) = {
        let mut store = store.lock().await;
        let peer = with_public_addr(
            Peer {
                peer_id,
                addresses,
                local_port: 0,
            },
            peer_ip,
        );
        match store.register_guest(code, peer) {
            Ok(matched) => matched,
            Err(err) => return reject(&mut writer, err).await,
        }
    };

    send(
        &mut writer,
        &RelayMessage::PeerInfo {
            peer: host.peer.to_addresses(),
        },
    )
    .await?;
    let _ = host.notify.send(guest.peer.to_addresses());
    info!(room = %code, "room matched");
    Ok(())
}

fn with_public_addr(mut peer: Peer, peer_ip: IpAddr) -> Peer {
    if let Some(public) = derive_public_addr(peer_ip, &peer.addresses)
        && !peer.addresses.iter().any(|a| a == &public)
    {
        peer.addresses.push(public);
    }
    peer
}

async fn reject<W: AsyncWrite + Unpin>(writer: &mut W, err: RelayError) -> anyhow::Result<()> {
    warn!("rejecting client: {err}");
    send(writer, &RelayMessage::Error { reason: err }).await
}

async fn send<W: AsyncWrite + Unpin>(writer: &mut W, msg: &RelayMessage) -> anyhow::Result<()> {
    let line = encode_message_line(msg)?;
    writer.write_all(line.as_bytes()).await?;
    Ok(())
}
