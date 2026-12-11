$ErrorActionPreference = 'Stop'
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) { throw 'Install Rust MSVC from https://rustup.rs/' }
rustup target add wasm32-unknown-unknown
if (-not (Get-Command ffmpeg -ErrorAction SilentlyContinue)) { Write-Warning 'FFmpeg is required for recording/post-production; install it from the official FFmpeg builds.' }
if (-not (Test-Path .env)) { Copy-Item .env.example .env }
New-Item -ItemType Directory -Force -Path data | Out-Null
cargo build --locked
