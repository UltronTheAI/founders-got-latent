$ErrorActionPreference = 'Stop'
cargo metadata --format-version 1 | Out-Null
dx build --web -p fgl-ui
cargo build --release --locked
