use std::time::Duration;

use libp2p::identity::Keypair;
use libp2p::swarm::dial_opts::DialOpts;
use libp2p::swarm::{DialError, NetworkBehaviour, Swarm, SwarmEvent};
use libp2p::{Multiaddr, PeerId, StreamProtocol, SwarmBuilder};
use tokio::sync::mpsc;

pub const TUNNEL_PROTOCOL: StreamProtocol = StreamProtocol::new("/drift/tunnel/1.0.0");

const KEEP_ALIVE_INTERVAL: Duration = Duration::from_secs(10);
const IDLE_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(NetworkBehaviour)]
pub struct Behaviour {
    pub tunnel: libp2p_stream::Behaviour,
    pub ping: libp2p::ping::Behaviour,
}

pub enum Command {
    Dial {
        peer_id: PeerId,
        addresses: Vec<Multiaddr>,
    },
}

#[derive(Debug)]
pub enum NetEvent {
    ListenAddrs(Vec<Multiaddr>),
    Connected { peer_id: PeerId },
    Disconnected { peer_id: PeerId },
    DialFailed { peer_id: PeerId, error: DialError },
}

pub struct Net {
    commands: mpsc::UnboundedSender<Command>,
    events: mpsc::UnboundedReceiver<NetEvent>,
}

impl Net {
    pub async fn next(&mut self) -> Option<NetEvent> {
        self.events.recv().await
    }

    pub fn dial(&self, peer_id: PeerId, addresses: Vec<Multiaddr>) {
        let _ = self.commands.send(Command::Dial { peer_id, addresses });
    }
}

pub fn spawn(keypair: Keypair) -> (Net, libp2p_stream::Control) {
    let mut swarm = SwarmBuilder::with_existing_identity(keypair)
        .with_tokio()
        .with_quic()
        .with_behaviour(|_| Behaviour {
            tunnel: libp2p_stream::Behaviour::new(),
            ping: libp2p::ping::Behaviour::new(
                libp2p::ping::Config::new().with_interval(KEEP_ALIVE_INTERVAL),
            ),
        })
        .expect("behaviour construction cannot fail")
        .with_swarm_config(|cfg| cfg.with_idle_connection_timeout(IDLE_TIMEOUT))
        .build();

    let control = swarm.behaviour().tunnel.new_control();

    swarm
        .listen_on(
            "/ip4/0.0.0.0/udp/0/quic-v1"
                .parse()
                .expect("static multiaddr"),
        )
        .expect("QUIC transport must support IPv4");

    let (commands, command_rx) = mpsc::unbounded_channel();
    let (events, event_rx) = mpsc::unbounded_channel();
    tokio::spawn(async move { run(swarm, command_rx, events).await });

    (
        Net {
            commands,
            events: event_rx,
        },
        control,
    )
}

async fn run(
    mut swarm: Swarm<Behaviour>,
    mut commands: mpsc::UnboundedReceiver<Command>,
    events: mpsc::UnboundedSender<NetEvent>,
) {
    use libp2p::futures::StreamExt;

    let mut listen_addrs: Vec<Multiaddr> = Vec::new();
    loop {
        tokio::select! {
            command = commands.recv() => {
                match command {
                    Some(Command::Dial { peer_id, addresses }) => {
                        let opts = DialOpts::peer_id(peer_id)
                            .addresses(addresses)
                            .override_role()
                            .build();
                        if let Err(error) = swarm.dial(opts) {
                            let _ = events.send(NetEvent::DialFailed { peer_id, error });
                        }
                    }
                    None => break,
                }
            }
            event = swarm.select_next_some() => {
                match event {
                    SwarmEvent::NewListenAddr { address, .. } => {
                        if !listen_addrs.contains(&address) {
                            listen_addrs.push(address);
                            let _ = events.send(NetEvent::ListenAddrs(listen_addrs.clone()));
                        }
                    }
                    SwarmEvent::ConnectionEstablished { peer_id, .. } => {
                        let _ = events.send(NetEvent::Connected { peer_id });
                    }
                    SwarmEvent::ConnectionClosed {
                        peer_id,
                        num_established,
                        ..
                    } => {
                        if num_established == 0 {
                            let _ = events.send(NetEvent::Disconnected { peer_id });
                        }
                    }
                    SwarmEvent::OutgoingConnectionError {
                        peer_id: Some(peer_id),
                        error,
                        ..
                    } => {
                        let _ = events.send(NetEvent::DialFailed { peer_id, error });
                    }
                    _ => {}
                }
            }
        }
    }
}
