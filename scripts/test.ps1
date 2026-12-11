$ErrorActionPreference = 'Stop'
cargo fmt --all -- --check
cargo test --workspace --locked
