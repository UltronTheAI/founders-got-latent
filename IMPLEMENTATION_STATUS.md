# Founders Got Latent Implementation Status

This file records verified implementation state. It must be updated as features change.

## Completed and verified

- Phase 1 build orchestration: `fgl-xtask`, `cargo start`, `cargo dev`, `cargo check-all` and `cargo xtask frontend` aliases/commands.
- Startup bundle validation for Dioxus WASM, content-hashed assets and both supported Dioxus output layouts.
- Separate `/assets` and `/wasm` static serving with `application/wasm` MIME validation.
- SPA fallback now serves frontend routes while unknown `/api/*` and `/health/*` paths return structured 404 responses.
- Release startup on port 7777 with persistent SQLite storage, real live/readiness endpoints and graceful Ctrl+C shutdown.
- Rust workspace with `fgl-core`, `fgl-server` and `fgl-ui` crates.
- dotenv configuration loading and validated admin-token authentication.
- SQLite persistence with authenticated sessions and protected administrative APIs.
- Dioxus Web frontend served by Axum with SPA routing.
- Episode listing and creation through authenticated APIs.
- Transactional creation of two guest and seven founder invitation slots.
- Episode details route and selected-episode persistence in browser storage.
- Transactional episode edit, status transition, archive and guarded delete APIs for Draft, Scheduled, Ready, Live, Recording, Processing, Completed and Archived states.
- Authenticated dashboard statistics sourced from SQLite and live presence state.
- Host profile read/update including biography and a bounded authenticated JPEG/PNG/WebP profile-image upload/delete endpoint.
- Invitation list loading and participant name/designation/company editing.
- Local, LAN and Public invitation URL mode controls in the frontend.
- Studio navigation and episode-specific studio route.
- Loading, empty and error states for the implemented episode/invitation views.
- Browser smoke test covering login, existing episode visibility, episode creation, details, nine invitation slots, participant edit persistence, refresh, status persistence, studio navigation, logout protection and server-restart persistence.
- Episode lifecycle integration test covering authenticated create/list/edit/state/delete, nine slot creation and durable deletion.

## Last verified tests and builds

- `cargo test --locked --workspace`: 9 tests passed (6 core, 3 server).
- `cargo clippy --locked --workspace --all-targets -- -D warnings`: passed.
- `cargo build --locked --release --workspace`: passed.
- `cargo check --locked -p fgl-ui --target wasm32-unknown-unknown`: passed.
- Real Playwright browser smoke test executed against a running local server.
- Screenshots captured under `output/playwright/`.
- Phase 1 runtime checks: `/health/live` 200, `/health/ready` 200, direct SPA route 200, unknown API route 404, WASM 200 with `application/wasm`.
- Browser direct-navigation sweep verified `/`, `/login`, `/join/:code`, `/ready/:id`, `/waiting/:id`, `/room/:id`; protected `/admin/episodes` redirected to `/login` without a session.
- `cargo check-all`: passed.
- `cargo xtask validate-frontend`: passed.
- `cargo xtask frontend`: passed using the installed Dioxus CLI.

## Pending features

- Persistent encrypted invitation-secret redisplay and complete copy-link workflow after restart.
- Profile-picture decode/re-encode, dimension and decoded-pixel limits; the current endpoint validates MIME signatures and a 5 MB byte limit but stores the validated source bytes.
- Full guest/founder onboarding and secure participant sessions.
- Actual Socket.IO room synchronization and WebRTC media negotiation.
- Independent browser recording ingestion, recovery and playback library.
- Audio enhancement, Whisper transcription, Hinglish captions, censorship review, segmentation, editing and final rendering.
- Full dashboard host/guest presence and OS CPU/RAM/GPU telemetry.

## Known blockers

- The installed Dioxus CLI is 0.7.11 while the published workspace Dioxus dependencies are 0.7.10; the CLI reports this compatibility mismatch, but the build completed successfully after the required wasm-bindgen tool was already available.
- WebRTC remote-network validation requires reachable STUN/TURN infrastructure and browser media permissions.
- FFmpeg, local AI models and NVIDIA encoder availability must be validated on the deployment host before media claims are made.
- The browser build was validated with the installed CLI, but its development bundle still emits the Dioxus rebuild toast and browser-console noise; a production `dx build --release` bundle should be selected once the CLI/framework versions are intentionally aligned.

