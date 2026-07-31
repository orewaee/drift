# Drift

Drift is a lightweight, peer-to-peer tunneling utility. It exposes a local TCP service on one machine to a remote peer anywhere on the internet, without manual port forwarding, using NAT-traversing hole punching and end-to-end encrypted QUIC connections. It is a minimal, decentralized alternative to tools like ngrok.

The project ships two binaries in one Rust workspace. `drift-relay` is a tiny signaling server that only introduces peers to each other and never sees payload traffic. `drift` is the end-user client with a `host` subcommand that shares a service and a `connect` subcommand that joins it.

## How it works

Drift works in two phases. In the signaling phase, both peers connect to the relay over TCP. The host generates a six-letter room code and waits; the player submits that code and receives the host's network candidates, including a public address derived from the relay's observation point. The relay drops the room the moment the player matches, so codes are single-use and the relay is out of the picture from then on.

In the data phase, both peers dial each other's candidates at the same time over QUIC while acting as listeners. This simultaneous open punches through the NAT and establishes a direct, TLS 1.3-encrypted connection between the two peers. The player's client listens on a local port, and each connection to it is bridged into a fresh stream that the host's client forwards to the exposed service. Application bytes flow peer to peer; the relay cannot read them.

## Features

- Direct P2P tunnels over QUIC with built-in UDP hole punching.
- End-to-end encryption via QUIC's TLS 1.3 handshake.
- Stateless, single-use signaling rooms with six-letter codes.
- Lightweight relay that routes zero payload bytes.
- Keep-alive pings that hold NAT mappings open and detect disconnects.
- Clean Ctrl+C shutdown and clear errors for missing or expired rooms.

## Requirements

- A stable Rust toolchain (the workspace targets edition 2024).
- The relay must run on a machine with a public IP and an open UDP range for the QUIC transport.
- Both client machines need outbound internet access; hole punching works behind the common cone-NAT configurations.

## Getting Started

### 1. Build the binaries

Clone the repository and build the release binaries:

```bash
git clone <repository-url> drift
cd drift
cargo build --release
```

This produces `target/release/drift` and `target/release/drift-relay`. For a quick development run you can use `cargo run` instead.

### 2. Start the relay

The relay is a single TCP listener and should run on a public server. It binds `0.0.0.0:8787` by default:

```bash
./target/release/drift-relay
```

To use a different address or port:

```bash
./target/release/drift-relay --listen 0.0.0.0:9000
```

The relay logs a confirmation line when it starts listening. It accepts a JSON greeting per connection and is stateless between sessions, so it can be restarted freely.

### 3. Host a service

On the machine running the service you want to share, point Drift at the relay and at the local port. For example, to expose a Minecraft server listening on `127.0.0.1:25565`:

```bash
./target/release/drift host --relay <relay-host>:8787 --local-port 25565
```

Drift prints a room code and waits:

```
Room Code: KXQMZP
Waiting for peer...
```

Give the six-letter code to the person who should join. When they connect and the P2P tunnel is up, Drift prints `Peer connected! Tunnel is active.` The host can be behind NAT; no port forwarding is needed.

### 4. Join from a remote machine

On the player's machine, provide the relay address and the room code:

```bash
./target/release/drift connect --relay <relay-host>:8787 --code KXQMZP
```

Drift establishes the P2P connection and opens a local listener, defaulting to the host's exposed port:

```
Connection established! Listening on 127.0.0.1:25565
```

The player's application now connects to `127.0.0.1:25565` as if the service were local. If that port is already taken locally, pick another one with `--listen-port 30000` and point the application there instead.

### 5. Stop a session

Press Ctrl+C on either side. The client shuts down cleanly, closing the tunnel and the local listener.

## Command reference

### drift host

```
drift host --local-port <PORT> [--relay <ADDR>] [--local-host <IP>]
```

| Flag            | Description                                          | Default        |
| --------------- | ---------------------------------------------------- | -------------- |
| `--relay`       | Address of the signaling relay server.               | `127.0.0.1:8787` |
| `--local-port`  | Local TCP port to expose to the remote peer.         | required       |
| `--local-host`  | Local interface hosting the exposed port.            | `127.0.0.1`    |

### drift connect

```
drift connect --code <CODE> [--relay <ADDR>] [--listen-port <PORT>] [--listen-host <IP>]
```

| Flag           | Description                                              | Default        |
| -------------- | -------------------------------------------------------- | -------------- |
| `--relay`      | Address of the signaling relay server.                   | `127.0.0.1:8787` |
| `--code`       | Six-character room code to join.                         | required       |
| `--listen-port`| Local port to listen on; defaults to the host's port.    | host's port    |
| `--listen-host`| Local interface to listen on.                            | `127.0.0.1`    |

Room codes are case-insensitive and accept surrounding whitespace.

### drift-relay

```
drift-relay [--listen <ADDR>]
```

| Flag      | Description                                  | Default        |
| --------- | -------------------------------------------- | -------------- |
| `--listen`| Address to listen on for signaling connections. | `0.0.0.0:8787` |

## Troubleshooting

- **`room code ... was not found or has expired`** — the code is wrong, the host left, or the room was already claimed. Codes are single-use: start a fresh host session for a new code.
- **`could not establish a P2P connection`** — hole punching failed, typically behind a symmetric NAT that assigns a different port per destination. The peers still fall back to their LAN candidate addresses on a shared network.
- **Firewall considerations** — the QUIC transport uses UDP. Ensure the client's UDP port range is not blocked and that outbound UDP is allowed. On the relay host, the TCP signaling port must be reachable.
- **Verbose logging** — set `RUST_LOG=drift=debug` (or `RUST_LOG=drift_relay=debug`) before running to see transport-level detail.

## Project structure

```
crates/drift-proto   shared wire protocol: message types, room codes, JSON codec
crates/drift-relay   signaling server binary
crates/drift         end-user client binary
docs/ARCHITECTURE.md system design and NAT traversal approach
docs/PROTOCOL.md     wire protocol specification
docs/LIBRARIES.md    pinned dependency versions
```

## Documentation

- [Architecture](docs/ARCHITECTURE.md)
- [Protocol](docs/PROTOCOL.md)
- [Pinned libraries](docs/LIBRARIES.md)

## Limitations

TCP tunneling is the current MVP. UDP tunneling, relay-based fallback for symmetric NAT, and persistent host identities are planned future work.
