use std::io;
use std::net::SocketAddr;

use libp2p::futures::io::{
    AsyncReadExt as FuturesAsyncReadExt, AsyncWriteExt as FuturesAsyncWriteExt,
};
use libp2p::{PeerId, Stream};
use tokio::io::{AsyncReadExt as TokioAsyncReadExt, AsyncWriteExt as TokioAsyncWriteExt};
use tokio::net::TcpStream;

use crate::swarm::TUNNEL_PROTOCOL;

pub async fn serve_player(
    listen_addr: SocketAddr,
    control: libp2p_stream::Control,
    peer_id: PeerId,
) -> anyhow::Result<()> {
    let listener = tokio::net::TcpListener::bind(listen_addr).await?;
    tracing::info!(%listen_addr, "accepting local tunnel connections");
    loop {
        let (tcp, _) = listener.accept().await?;
        let mut control = control.clone();
        tokio::spawn(async move {
            match control.open_stream(peer_id, TUNNEL_PROTOCOL).await {
                Ok(stream) => {
                    if let Err(err) = bridge(stream, tcp).await {
                        tracing::debug!("tunnel stream closed: {err}");
                    }
                }
                Err(err) => tracing::warn!("failed to open tunnel stream: {err}"),
            }
        });
    }
}

pub async fn serve_host(
    target_addr: SocketAddr,
    mut incoming: libp2p_stream::IncomingStreams,
) -> anyhow::Result<()> {
    use libp2p::futures::StreamExt;

    while let Some((peer, stream)) = incoming.next().await {
        tracing::debug!(%peer, "inbound tunnel stream");
        tokio::spawn(async move {
            match TcpStream::connect(target_addr).await {
                Ok(tcp) => {
                    if let Err(err) = bridge(stream, tcp).await {
                        tracing::debug!("tunnel stream closed: {err}");
                    }
                }
                Err(err) => {
                    tracing::warn!(%target_addr, "failed to connect to local target: {err}")
                }
            }
        });
    }
    Ok(())
}

async fn bridge(stream: Stream, tcp: TcpStream) -> io::Result<()> {
    let (mut stream_reader, mut stream_writer) = stream.split();
    let (mut tcp_reader, mut tcp_writer) = tcp.into_split();

    let upload = tokio::spawn(async move {
        let result = copy_tcp_to_stream(&mut tcp_reader, &mut stream_writer).await;
        stream_writer.close().await?;
        result
    });

    let download = copy_stream_to_tcp(&mut stream_reader, &mut tcp_writer).await;
    tcp_writer.shutdown().await?;
    let _ = upload.await;
    download
}

async fn copy_stream_to_tcp<R, W>(reader: &mut R, writer: &mut W) -> io::Result<()>
where
    R: libp2p::futures::io::AsyncRead + Unpin,
    W: tokio::io::AsyncWrite + Unpin,
{
    let mut buf = [0u8; 8192];
    loop {
        let n = FuturesAsyncReadExt::read(reader, &mut buf).await?;
        if n == 0 {
            return Ok(());
        }
        TokioAsyncWriteExt::write_all(writer, &buf[..n]).await?;
    }
}

async fn copy_tcp_to_stream<R, W>(reader: &mut R, writer: &mut W) -> io::Result<()>
where
    R: tokio::io::AsyncRead + Unpin,
    W: libp2p::futures::io::AsyncWrite + Unpin,
{
    let mut buf = [0u8; 8192];
    loop {
        let n = TokioAsyncReadExt::read(reader, &mut buf).await?;
        if n == 0 {
            return Ok(());
        }
        FuturesAsyncWriteExt::write_all(writer, &buf[..n]).await?;
    }
}
