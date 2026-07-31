use std::net::IpAddr;

use rand::Rng;
use serde::{Deserialize, Serialize};

pub const ROOM_CODE_LEN: usize = 6;
const ROOM_CODE_ALPHABET: &[u8; 26] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ";

pub fn is_valid_room_code(code: &str) -> bool {
    code.len() == ROOM_CODE_LEN && code.bytes().all(|b| b.is_ascii_uppercase())
}

pub fn normalize_room_code(code: &str) -> Option<String> {
    let normalized = code.trim().to_ascii_uppercase();
    is_valid_room_code(&normalized).then_some(normalized)
}

pub fn generate_room_code() -> String {
    let mut rng = rand::rng();
    (0..ROOM_CODE_LEN)
        .map(|_| {
            let idx = rng.random_range(0..ROOM_CODE_ALPHABET.len());
            ROOM_CODE_ALPHABET[idx] as char
        })
        .collect()
}

pub fn encode_message<T: Serialize>(msg: &T) -> serde_json::Result<String> {
    serde_json::to_string(msg)
}

pub fn encode_message_line<T: Serialize>(msg: &T) -> serde_json::Result<String> {
    Ok(format!("{}\n", encode_message(msg)?))
}

pub fn decode_message<T: for<'a> Deserialize<'a>>(line: &str) -> serde_json::Result<T> {
    serde_json::from_str(line)
}

/// Build the remote peer's likely public QUIC address from the IP address the
/// relay observes on the signaling connection plus the UDP port the client
/// listens on. Works for cone NATs that preserve the UDP port; on symmetric
/// NATs the peer dials the LAN candidate instead.
pub fn derive_public_addr(peer_ip: IpAddr, local_addresses: &[String]) -> Option<String> {
    let port = local_addresses.iter().find_map(|addr| {
        let mut parts = addr.split('/');
        let _ = parts.next();
        let family = parts.next()?;
        if family != "ip4" && family != "ip6" {
            return None;
        }
        let _ = parts.next()?;
        if parts.next()? != "udp" {
            return None;
        }
        parts.next()?.parse::<u16>().ok()
    })?;
    let family = match peer_ip {
        IpAddr::V4(_) => "ip4",
        IpAddr::V6(_) => "ip6",
    };
    Some(format!("/{family}/{peer_ip}/udp/{port}/quic-v1"))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerAddresses {
    pub peer_id: String,
    pub addresses: Vec<String>,
    pub local_port: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMessage {
    Host {
        code: String,
        peer_id: String,
        addresses: Vec<String>,
        local_port: u16,
    },
    Join {
        code: String,
        peer_id: String,
        addresses: Vec<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelayError {
    InvalidCode,
    CodeTaken,
    RoomFull,
    NotFound,
    BadRequest,
}

impl std::fmt::Display for RelayError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let msg = match self {
            Self::InvalidCode => "room code must be 6 uppercase letters (A-Z)",
            Self::CodeTaken => "room code is already in use",
            Self::RoomFull => "room already has a peer connected",
            Self::NotFound => "room not found or expired",
            Self::BadRequest => "malformed message",
        };
        f.write_str(msg)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RelayMessage {
    Registered { code: String },
    PeerInfo { peer: PeerAddresses },
    Error { reason: RelayError },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_codes_are_valid() {
        for _ in 0..1000 {
            let code = generate_room_code();
            assert!(is_valid_room_code(&code), "bad code: {code}");
        }
    }

    #[test]
    fn code_validation_rejects_bad_input() {
        assert!(is_valid_room_code("ABCDEF"));
        assert!(!is_valid_room_code("abc123"));
        assert!(!is_valid_room_code("abcdef"));
        assert!(!is_valid_room_code("ABC"));
        assert!(!is_valid_room_code("ABCDEFG"));
        assert!(!is_valid_room_code(""));
    }

    #[test]
    fn normalization_uppercases_and_trims() {
        assert_eq!(normalize_room_code(" kxqmzp "), Some("KXQMZP".to_string()));
        assert_eq!(normalize_room_code("kxqmz1"), None);
    }

    #[test]
    fn client_message_round_trips() {
        let msg = ClientMessage::Host {
            code: "KXQMZP".into(),
            peer_id: "12D3KooWTest".into(),
            addresses: vec!["/ip4/127.0.0.1/udp/1234/quic-v1".into()],
            local_port: 25565,
        };
        let encoded = encode_message(&msg).unwrap();
        let decoded: ClientMessage = decode_message(&encoded).unwrap();
        assert_eq!(msg, decoded);
    }

    #[test]
    fn relay_message_round_trips() {
        let msg = RelayMessage::PeerInfo {
            peer: PeerAddresses {
                peer_id: "12D3KooWTest".into(),
                addresses: vec!["/ip4/127.0.0.1/udp/1234/quic-v1".into()],
                local_port: 25565,
            },
        };
        let encoded = encode_message(&msg).unwrap();
        let decoded: RelayMessage = decode_message(&encoded).unwrap();
        assert_eq!(msg, decoded);

        let err: RelayMessage = decode_message(r#"{"type":"error","reason":"not_found"}"#).unwrap();
        assert_eq!(
            err,
            RelayMessage::Error {
                reason: RelayError::NotFound
            }
        );
    }

    #[test]
    fn derives_public_address_from_observed_ip() {
        let local = vec!["/ip4/192.168.1.5/udp/54321/quic-v1".to_string()];
        let public = derive_public_addr("203.0.113.7".parse().unwrap(), &local).unwrap();
        assert_eq!(public, "/ip4/203.0.113.7/udp/54321/quic-v1");

        let v6 = derive_public_addr("2001:db8::1".parse().unwrap(), &local).unwrap();
        assert_eq!(v6, "/ip6/2001:db8::1/udp/54321/quic-v1");
    }
}
