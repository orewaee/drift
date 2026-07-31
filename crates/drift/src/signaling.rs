use anyhow::{Context, anyhow};
use drift_proto::{
    ClientMessage, PeerAddresses, RelayError, RelayMessage, decode_message, encode_message_line,
};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

#[derive(Debug)]
pub enum SignalingError {
    Relay(RelayError),
    Other(anyhow::Error),
}

impl std::fmt::Display for SignalingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Relay(err) => write!(f, "{err}"),
            Self::Other(err) => write!(f, "{err:#}"),
        }
    }
}

impl std::error::Error for SignalingError {}

impl From<anyhow::Error> for SignalingError {
    fn from(err: anyhow::Error) -> Self {
        Self::Other(err)
    }
}

pub async fn await_peer(relay: &str, msg: ClientMessage) -> Result<PeerAddresses, SignalingError> {
    let stream = TcpStream::connect(relay)
        .await
        .map_err(|err| anyhow!(err).context("failed to connect to the relay server"))?;
    let (reader, mut writer) = stream.into_split();
    let mut lines = BufReader::new(reader).lines();

    let line = encode_message_line(&msg).map_err(anyhow::Error::from)?;
    writer
        .write_all(line.as_bytes())
        .await
        .map_err(anyhow::Error::from)?;

    loop {
        let line = lines
            .next_line()
            .await
            .map_err(anyhow::Error::from)?
            .ok_or_else(|| anyhow!("relay closed the connection"))?;
        let msg: RelayMessage =
            decode_message(&line).with_context(|| "relay sent a malformed message")?;
        match msg {
            RelayMessage::Registered { .. } => {}
            RelayMessage::PeerInfo { peer } => return Ok(peer),
            RelayMessage::Error { reason } => return Err(SignalingError::Relay(reason)),
        }
    }
}
