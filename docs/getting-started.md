# Getting Started

## Prerequisites

- Windows 11.
- Rust toolchain compatible with the workspace MSRV.
- `wasm32-unknown-unknown` target.
- Visual Studio C++ build tools for native dependencies.
- A secure admin token of at least 32 characters.
- FFmpeg and ffprobe for recording assembly and export.

## Local startup

```powershell
Copy-Item .env.example .env
$env:FGL_ADMIN_TOKEN = 'replace-with-a-real-random-secret-at-least-32-chars'
cargo run --release -p fgl-server
```

Open `http://localhost:7777`. The server creates data directories and applies SQLite migrations automatically.

## Build and checks

```powershell
cargo fmt --all -- --check
cargo check --locked --workspace
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo check --locked -p fgl-ui --target wasm32-unknown-unknown
cargo build --locked --release -p fgl-server
```

Convenience commands:

```powershell
cargo start
cargo dev
cargo check-all
```

## Cloudflare Tunnel

```powershell
$env:CLOUDFLARE_TUNNEL_TOKEN = '<token>'
docker compose up -d cloudflared
```

Cloudflare Tunnel carries HTTP/HTTPS and WebSocket signaling; it does not provide arbitrary WebRTC UDP relay.
