use std::collections::HashMap;

use drift_proto::{PeerAddresses, RelayError, is_valid_room_code};
use tokio::sync::mpsc;

#[derive(Debug, Clone)]
pub struct Peer {
    pub peer_id: String,
    pub addresses: Vec<String>,
    pub local_port: u16,
}

impl Peer {
    pub fn to_addresses(&self) -> PeerAddresses {
        PeerAddresses {
            peer_id: self.peer_id.clone(),
            addresses: self.addresses.clone(),
            local_port: self.local_port,
        }
    }
}

#[derive(Debug, Clone)]
pub struct HostEntry {
    pub peer: Peer,
    pub notify: mpsc::UnboundedSender<PeerAddresses>,
}

#[derive(Debug, Clone)]
pub struct GuestEntry {
    pub peer: Peer,
}

pub struct Room {
    pub host: HostEntry,
    pub guest: Option<GuestEntry>,
}

#[derive(Default)]
pub struct RoomStore {
    rooms: HashMap<String, Room>,
}

impl RoomStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register_host(
        &mut self,
        code: &str,
        peer: Peer,
        notify: mpsc::UnboundedSender<PeerAddresses>,
    ) -> Result<(), RelayError> {
        if !is_valid_room_code(code) {
            return Err(RelayError::InvalidCode);
        }
        if self.rooms.contains_key(code) {
            return Err(RelayError::CodeTaken);
        }
        self.rooms.insert(
            code.to_string(),
            Room {
                host: HostEntry { peer, notify },
                guest: None,
            },
        );
        Ok(())
    }

    pub fn register_guest(
        &mut self,
        code: &str,
        peer: Peer,
    ) -> Result<(HostEntry, GuestEntry), RelayError> {
        if !is_valid_room_code(code) {
            return Err(RelayError::InvalidCode);
        }
        let room = self.rooms.remove(code).ok_or(RelayError::NotFound)?;
        if room.guest.is_some() {
            return Err(RelayError::RoomFull);
        }
        Ok((room.host, GuestEntry { peer }))
    }

    pub fn remove(&mut self, code: &str) {
        self.rooms.remove(code);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use drift_proto::generate_room_code;

    fn peer() -> Peer {
        Peer {
            peer_id: "peer".into(),
            addresses: vec!["/ip4/127.0.0.1/udp/1234/quic-v1".into()],
            local_port: 25565,
        }
    }

    fn channel() -> (
        mpsc::UnboundedSender<PeerAddresses>,
        mpsc::UnboundedReceiver<PeerAddresses>,
    ) {
        mpsc::unbounded_channel()
    }

    #[test]
    fn host_then_guest_matches() {
        let mut store = RoomStore::new();
        let code = generate_room_code();
        let (tx, mut rx) = channel();
        store
            .register_host(&code, peer(), tx)
            .expect("host registration should succeed");

        let (host, _guest) = store
            .register_guest(&code, peer())
            .expect("guest join should succeed");
        assert_eq!(host.peer.local_port, 25565);

        drop(host);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn duplicate_code_rejected() {
        let mut store = RoomStore::new();
        let code = generate_room_code();
        let (tx, _rx) = channel();
        store.register_host(&code, peer(), tx).unwrap();
        let (tx2, _rx2) = channel();
        assert!(matches!(
            store.register_host(&code, peer(), tx2),
            Err(RelayError::CodeTaken)
        ));
    }

    #[test]
    fn unknown_room_rejected() {
        let mut store = RoomStore::new();
        assert!(matches!(
            store.register_guest("ZZZZZZ", peer()),
            Err(RelayError::NotFound)
        ));
    }

    #[test]
    fn invalid_code_rejected() {
        let mut store = RoomStore::new();
        let (tx, _rx) = channel();
        assert!(matches!(
            store.register_host("abc123", peer(), tx),
            Err(RelayError::InvalidCode)
        ));
        assert!(matches!(
            store.register_guest("abc123", peer()),
            Err(RelayError::InvalidCode)
        ));
    }
}
