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
- Phase 3 invitation management: encrypted invitation-secret redisplay, transactional single-use redemption, revocation, regeneration, expiration checks, rate limiting and participant session cookies.
- Phase 3 participant profiles: designation, company, project, biography and normalized 512px PNG profile-image uploads with JPEG/PNG/WebP decoding, 5 MB byte limit, dimension/pixel limits and safe object storage.
- Phase 3 browser validation in separate sessions: direct founder URL reached the waiting room; manual guest code entry reached the guest room; invalid code produced an error; Local URL mode updated links without changing codes; a real PNG upload returned a persisted normalized object key.
- Phase 4 browser-media implementation: reusable Rust/WASM `MediaController` using `MediaDevices`, `MediaStream`, `MediaStreamTrack`, Web Audio `AudioContext`/`AnalyserNode`, and browser media-element bindings. It requests camera/microphone permission, enumerates camera/microphone/speaker devices, supports device selection and persistent preferences, 1080p/720p/360p constraints, live preview attachment, real microphone level sampling, camera/microphone toggles, speaker test/selection where supported, restart capture and teardown of tracks/audio context on component drop.
- Phase 4 pre-join routing: redeemed guest and founder invitations now enter `/ready/:id`; the route restores the participant session, identifies the server-authoritative role, requires a successful capture before continuing to the guest room or founder waiting room, and displays secure-context guidance for LAN deployments. The host studio also exposes the same reusable device-check component.

## Last verified tests and builds

- `cargo test --locked --workspace`: 11 tests passed (7 core, 4 server).
- `cargo clippy --locked --workspace --all-targets -- -D warnings`: passed.
- `cargo build --locked --release --workspace`: passed.
- `cargo check --locked -p fgl-ui --target wasm32-unknown-unknown`: passed.
- Real Playwright browser smoke test executed against a running local server.
- Screenshots captured under `output/playwright/`.
- Phase 1 runtime checks: `/health/live` 200, `/health/ready` 200, direct SPA route 200, unknown API route 404, WASM 200 with `application/wasm`.
- Browser direct-navigation sweep verified `/`, `/login`, `/join/:code`, `/ready/:id`, `/waiting/:id`, `/room/:id`; protected `/admin/episodes` redirected to `/login` without a session.
- `cargo check-all`: passed.
- `cargo xtask validate-frontend`: passed.
- `cargo check --locked -p fgl-ui --target wasm32-unknown-unknown`: passed after Phase 4 media bindings.
- `cargo xtask frontend`: currently blocked in this environment because the installed Dioxus CLI 0.7.11 detects the published workspace Dioxus 0.7.10 mismatch and its automatic `wasm-bindgen-cli` bootstrap cannot download the GitHub artifact. The updated UI WASM was nevertheless compiled with Cargo and manually bound with the already-installed `wasm-bindgen 0.2.130`; `cargo xtask validate-frontend` passed against that bundle.
- Phase 4 browser media verification: not completed in this environment. The Playwright CLI package could not be launched because `npx` stalled while resolving the package, and the Dioxus CLI rebuild is blocked as above. No synthetic or fake media success was recorded.

## Pending features

- Participant profile image display inside participant rooms and final broadcast overlays.
- Full camera/microphone device checks and browser media onboarding; participant session creation, cookie persistence and `/api/participant/session` reconnection validation are implemented.
- Browser-level verification on real webcam/microphone hardware, including device switching, mute/camera toggles, speaker routing and cleanup after navigation.
- Actual Socket.IO room synchronization and WebRTC media negotiation.
- Independent browser recording ingestion, recovery and playback library.
- Audio enhancement, Whisper transcription, Hinglish captions, censorship review, segmentation, editing and final rendering.
- Full dashboard host/guest presence and OS CPU/RAM/GPU telemetry.

## Known blockers

- The installed Dioxus CLI is 0.7.11 while the latest published compatible workspace Dioxus dependencies available to Cargo are 0.7.10. An attempted 0.7.11 dependency alignment was rejected because that version is not published. The CLI's current rebuild also cannot bootstrap wasm-bindgen-cli because GitHub download access is unavailable in this environment.
- WebRTC remote-network validation requires reachable STUN/TURN infrastructure and browser media permissions.
- FFmpeg, local AI models and NVIDIA encoder availability must be validated on the deployment host before media claims are made.
- The browser build was validated with the installed CLI, but its development bundle still emits the Dioxus rebuild toast and browser-console noise; a production `dx build --release` bundle should be selected once the CLI/framework versions are intentionally aligned.

