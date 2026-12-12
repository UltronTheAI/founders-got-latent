# Testing and Validation

## Automated checks

```powershell
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo check --locked -p fgl-ui --target wasm32-unknown-unknown
cargo build --locked --release -p fgl-server
```

The latest verified Rust lane recorded 19 passing workspace tests: 9 in `fgl-core` and 10 in `fgl-server`.

Coverage includes secure admin-token validation, storage traversal rejection, invitation single-use/encryption, episode slot creation, queue capacity and concurrent admission, session expiration, protected APIs, episode lifecycle, recording chunk idempotency, processing persistence/cancellation, caption derivatives and editing timeline versioning/render-job enqueueing.

Before release, use separate browser contexts for admin and participants and verify actual received frames/audio samples, screen sharing, reconnect, queue isolation, recording chunks, restart recovery and final playback. Test public HTTPS and TURN from another network.

Compilation, connected-state indicators, timers and mocked responses are not sufficient media evidence. Missing tools, models, devices or network infrastructure must be reported as blocked or inconclusive.
