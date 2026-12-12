# Founders Got Latent Implementation Status

This file records verified implementation state. It must be updated as features change.

## Documentation

- Added a complete Markdown documentation set under `docs/` covering setup, architecture, configuration, security, episodes/invitations, WebRTC/media, recording/storage, AI processing, editing/rendering, operations, testing and production readiness.
- Replaced the empty README with a project overview, startup commands, documentation index and an explicit statement of current production blockers.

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
- Phase 5 signaling backend: Socketioxide 0.19.1 is mounted on the Axum service with cookie-authenticated namespace connections, authenticated episode room joins, bounded signaling payloads, presence snapshots, presence disconnect cleanup, private target forwarding for offers/answers/ICE/media-control events, and waiting-room isolation. Unauthenticated, cross-episode, unrelated-target and waiting-founder private-media signaling attempts are rejected.
- Phase 5 ICE configuration: authenticated `/api/participant/ice` returns configured STUN/TURN servers without exposing them to unauthenticated callers. `FGL_STUN_SERVERS`, `FGL_TURN_URL`, `FGL_TURN_USERNAME` and `FGL_TURN_CREDENTIAL` are supported; Cloudflare Tunnel is not used as a media relay.
- Phase 5 browser transport: Rust/WASM includes a Socket.IO Engine.IO WebSocket client and a bounded four-peer browser mesh wrapper with perfect-negotiation collision handling, SDP offer/answer, trickle ICE, remote stream attachment, connection-state reporting, sender track replacement and browser screen-share track termination fallback.
- Phase 6 queue persistence: episode queue entries now use an explicit lifecycle state machine with validated WAITING, INVITED, READY, ON_STAGE, PRESENTING, COMPLETED, SKIPPED, DISCONNECTED, DECLINED and RECALL_REQUESTED transitions.
- Phase 6 atomic admission: SQLite transactions and a partial unique active-founder index enforce at most one ON_STAGE/PRESENTING founder; concurrent admission is covered by an integration test.
- Phase 6 host controls: authenticated queue transition, reorder, randomize and announcement endpoints are Socket.IO-broadcast to authorized waiting and stage rooms. The obsolete unauthenticated queue-insertion endpoint was removed; founder queue entries are created during authorized invitation redemption.
- Phase 6 founder waiting UI: waiting founders can inspect their queue entry, send READY, leave the queue, use their pre-join media controls and receive authorized realtime status/announcement events. The studio exposes queue admission, reorder, randomize, return, recall and completion controls.
- Phase 7 private studio interface: replaced the placeholder studio composition with a dark broadcast control room containing a responsive 16:9 presentation surface, live local/remote media area, host accenting, participant roster, episode metadata, queue controls and layout selection for discussion, screen-share and focused-speaker modes.
- Phase 7 live controls: wired microphone/camera toggles, camera and microphone device switching, screen-share start/stop with sender restoration and track cleanup, remote participant volume, fullscreen preview, studio exit and honest media/signaling status reporting.
- Phase 7 authorization: added the authenticated host participant-removal service and `participant.removed` signaling notification. Waiting-room participants remain isolated from the private stage room.
- Phase 7 unavailable-feature handling: background effects remain visibly disabled until a segmentation model/service is configured. Phase 8 adds real browser MediaRecorder ingestion instead of a timer-only recording control.

## Phase 8: live recording

- Added additive SQLite recording manifests: `recording_sessions`, `recording_tracks` and `recording_chunks`, including unique active-session and per-track sequence constraints. Interrupted recording sessions are marked recoverable during database startup.
- Added authenticated recording lifecycle endpoints for start, pause, resume, stop, active-session lookup and status. Stop records elapsed duration before asynchronous finalization.
- Added authenticated track registration and bounded 8 MiB chunk upload endpoints. Chunk uploads include sequence, timestamp, duration and SHA-256 checksum metadata, use atomic storage finalization through the storage abstraction, and are idempotent for repeated identical uploads.
- Added participant authorization so a participant can only create/upload their own `participant` track; the authenticated host can create host and composited program tracks.
- Added browser WASM MediaRecorder integration using one-second WebM chunks, bounded upload queues, retry backoff, explicit upload errors and backpressure pausing. Recorder teardown waits for the final asynchronous data event before releasing the recorder.
- Added FFmpeg concat assembly and ffprobe validation for each recorded track. Finalization marks the durable session `FINALIZED` only after validation; failures remain visible as `FAILED` with a recovery status.
- Added server integration coverage for recording session creation, track registration, checksum verification, idempotent duplicate chunks, pause/resume state and persisted upload status. Workspace total is now 14 tests (9 core, 5 server).

## Phase 8 verification

- `cargo fmt --all`: passed.
- `cargo clippy --locked --workspace --all-targets -- -D warnings`: passed.
- `cargo test --locked --workspace`: passed, 14 tests total (9 core, 5 server).
- `cargo check --locked --workspace`: passed.
- `cargo check --locked -p fgl-ui --target wasm32-unknown-unknown`: passed.
- FFmpeg and ffprobe are installed on this Windows host and NVIDIA reports an RTX 5050 Laptop GPU with 8151 MiB VRAM. NVENC operation has not yet been exercised by an FGL export.
- A real multi-participant browser recording, screen-share capture, interrupted upload recovery and playable FGL-assembled output could not be validated in this environment: the available headless browser has no physical media devices, Playwright multi-context execution is unavailable, and the Dioxus CLI rebuild remains blocked by its version/download issue documented below. No synthetic browser result is presented as a real media success.

## Phase 9: local AI media processing

- Added a persistent bounded processing scheduler with configurable CPU and GPU semaphores. Defaults are four CPU workers and one heavy GPU worker; recording data is never modified in place.
- Added protected processing APIs for model availability, enqueue, list, status, cancellation and transcript metadata. Jobs have durable input references, resource class, progress, attempts, retry state and cancellation flags.
- Added local Whisper.cpp execution integration. The scheduler requires a real `whisper-cli`, `whisper-cpp` or installed whisper.cpp executable and a configured model file; missing dependencies produce failed jobs with actionable errors rather than fabricated transcripts.
- Added WAV preparation through FFmpeg, timestamped Whisper JSON handling, editable transcript metadata, SRT/VTT generation and a separate deterministic Roman-script derivation stage. Original transcript output remains preserved.
- Added verified external audio-enhancement integration for configured RNNoise/DeepFilterNet-compatible tools. The original audio remains untouched when the model or tool is unavailable or fails.
- Added explicit VAD and segmentation availability reporting. Central Silero/ONNX execution is not claimed when the runtime is absent; browser-local segmentation remains opt-in.
- Added a processing view to the Recordings page showing model availability, job state, resource class, progress, errors and cancellation.
- Reworked `scripts/install-models.ps1` so downloads are opt-in and require caller-supplied URLs plus SHA-256 checksums.

## Phase 9 verification

- `cargo fmt --all`: passed.
- `cargo clippy --locked --workspace --all-targets -- -D warnings`: passed.
- `cargo test --locked --workspace`: passed, 18 tests total (9 core, 9 server, including processing persistence/cancellation and caption derivative tests).
- `cargo check --locked --workspace`: passed.
- `cargo check --locked -p fgl-ui --target wasm32-unknown-unknown`: passed.
- Host detection found the RTX 5050 Laptop GPU (8151 MiB, driver 592.27), but no Whisper model, RNNoise/DeepFilterNet tool, Silero VAD model or segmentation model is installed.
- `ffmpeg` and `ffprobe` resolve to WinGet links that return access denied on this host, so no actual Whisper/audio-enhancement benchmark or GPU inference benchmark can honestly be reported.

## Phase 10: non-destructive editing

- Added persistent `editing_projects` and `editing_project_versions` tables. Every save creates a new immutable timeline version; raw recording chunks and transcript source files are never rewritten.
- Added protected APIs for recording-session listing, project creation/loading, versioned save, undo, redo, automatic edit generation and deterministic render-instruction export.
- Added timeline documents containing independent track references, layout events, transition durations, synchronized captions, overlap events, silence suggestions and reviewable censorship markers. Automatic edit generation consumes completed transcript timestamps and refuses to fabricate an edit when no completed transcript exists.
- Added the Recordings editor surface with session selection, project creation, automatic-edit, undo/redo, transition configuration, playhead scrubbing and version save controls.
- Added integration coverage proving timeline persistence, version navigation, deterministic render instructions and authorization.

### Phase 10 limitations

- A real browser video playback compositor, physical-media preview and final FFmpeg render using recorded media were not validated because this host still lacks usable FFmpeg/ffprobe execution and recorded source fixtures.
- Automatic active-speaker accuracy, VAD-derived silence detection and word-level caption editing require completed local model jobs. The server emits no guessed speaker or silence events when those inputs are absent.
- Host-approved censorship is represented as editable `review` markers in the versioned timeline; final beep/mute application remains a downstream rendering operation and is not claimed as validated.

## Phase 11: final rendering and export

- Added persistent render jobs through the existing bounded CPU/GPU scheduler. Render jobs reference an editing project and recording session without modifying raw tracks.
- Added FFmpeg rendering with configured 1920x1080/30 FPS output, H.264 encoding, AAC audio, fast-start MP4 metadata and CPU fallback. NVENC is selected only when the actual FFmpeg encoder list contains `h264_nvenc`.
- Added real FFmpeg progress parsing from `-progress pipe:1`, persisted job progress, cancellation checks, retry/failure state and atomic `.rendering.mp4` publication.
- Added ffprobe validation requiring a video stream at the configured resolution and an audio stream before an export is marked complete.
- Added thumbnail extraction and an authenticated export download endpoint with path confinement and HTTP range support through Axum's file service.
- Added a Render final video action to the editor and render-job integration coverage through the editing workflow.

### Phase 11 limitations

- The current renderer consumes the selected program track, or the first available video track, and applies deterministic scale/pad/fps composition. Full multi-track participant grid/layout animation, nameplate overlays, intro/outro assets and approved beep/mute filtergraph application remain pending validated media fixtures.
- No real export speed, GPU utilization, file-size, synchronization or playback benchmark could be reported. FFmpeg/ffprobe on this host resolve to inaccessible WinGet links, and no complete multi-participant recording fixture is available.
- Hardware detection did verify an NVIDIA GeForce RTX 5050 Laptop GPU with 8151 MiB reported VRAM and driver 592.27. NVENC selection remains runtime-gated on FFmpeg's encoder list; it was not validated because the local FFmpeg executable cannot start (`Access is denied`).

## Phase 12: production readiness audit

- Added explicit state-changing HTTP Origin validation for configured public, LAN and local origins.
- Added route-level 5 MiB multipart limits for host and participant profile image uploads.
- Host profile uploads now decode image content, enforce decoded dimensions, resize to a bounded thumbnail and normalize to PNG before storage.
- Added `PRODUCTION_READINESS.md` with the evidence packet, security findings, resource observations, release gates and final decision.

### Phase 12 decision

- **NO-GO.** Rust compilation, static checks and persistence/authentication tests pass, but real multi-participant WebRTC, recording, AI processing, FFmpeg export, TURN/public HTTPS and 60-minute soak evidence remain unavailable or blocked in this environment. No production readiness claim is made from compilation alone.

## Last verified tests and builds

- `cargo test --locked --workspace`: 19 tests passed (9 core, 10 server; UI and xtask crates currently have no unit tests), including versioned editing, render-job enqueueing, invalid queue transitions and concurrent admission.
- `cargo clippy --locked --workspace --all-targets -- -D warnings`: passed.
- `cargo build --locked --release -p fgl-server`: passed.
- `cargo check --locked -p fgl-ui --target wasm32-unknown-unknown`: passed.
- Real Playwright browser smoke test executed against a running local server.
- Screenshots captured under `output/playwright/`.
- Phase 1 runtime checks: `/health/live` 200, `/health/ready` 200, direct SPA route 200, unknown API route 404, WASM 200 with `application/wasm`.
- Browser direct-navigation sweep verified `/`, `/login`, `/join/:code`, `/ready/:id`, `/waiting/:id`, `/room/:id`; protected `/admin/episodes` redirected to `/login` without a session.
- `cargo check-all`: passed.
- `cargo xtask validate-frontend`: passed.
- `cargo check --locked -p fgl-ui --target wasm32-unknown-unknown`: passed after Phase 4 media bindings.
- `cargo check --locked --workspace`: passed after Socketioxide and Phase 5 changes.
- `cargo clippy --locked --workspace --all-targets -- -D warnings`: passed after Phase 5 changes.
- `cargo test --locked --workspace`: 11 tests passed after Phase 5 dependency integration.
- `cargo build --locked --release --workspace`: passed after Phase 5 changes.
- Runtime smoke: release server started on `127.0.0.1:7777`; `/health/live` returned 200 and unauthenticated `/api/participant/ice` returned 401.
- Phase 6 runtime smoke: release server started on `127.0.0.1:7777`; live/readiness returned 200, SPA refresh returned 200, and the protected queue API rejected unauthenticated access.
- Phase 6 Chromium smoke: authenticated admin login, episode creation, episode detail navigation and verification of nine generated invitation slots succeeded against the running server. Screenshots were captured in the ignored `target/` validation area. This run used a manually WASM-bound bundle because `dx build` was blocked by unavailable dependency downloads.
- Phase 7 Chromium smoke: authenticated browser navigation reached an episode-specific `/admin/studio/{id}` route and verified the private program-output composition, layout selector, fullscreen action, no-screen-share state and recording limitation. Headless Chromium correctly reported media capture unavailable; no fake camera or recording success was claimed. Screenshot captured in the ignored `target/phase7-studio.png` file.
- `cargo xtask frontend`: currently blocked in this environment because the installed Dioxus CLI 0.7.11 detects the published workspace Dioxus 0.7.10 mismatch and its automatic `wasm-bindgen-cli` bootstrap cannot download the GitHub artifact. The updated UI WASM was nevertheless compiled with Cargo and manually bound with the already-installed `wasm-bindgen 0.2.130`; `cargo xtask validate-frontend` passed against that bundle.
- Phase 4 browser media verification: not completed in this environment. The Playwright CLI package could not be launched because `npx` stalled while resolving the package, and the Dioxus CLI rebuild is blocked as above. No synthetic or fake media success was recorded.

## Pending features

- Participant profile image display inside participant rooms and final broadcast overlays.
- Duplicate-tab ownership, automatic browser signaling reconnect/ICE restart UI, and multi-context queue admission/reconnect browser validation.
- Real hardware studio validation with multiple connected participants, live remote tracks and screen-share reception.
- Full camera/microphone device checks and browser media onboarding; participant session creation, cookie persistence and `/api/participant/session` reconnection validation are implemented.
- Browser-level verification on real webcam/microphone hardware, including device switching, mute/camera toggles, speaker routing and cleanup after navigation.
- Independent-browser WebRTC transmission, screen-share reception, disconnect/reconnect and TURN relay validation.
- Independent browser recording ingestion, recovery and playback library validation on physical/synthetic browser media devices.
- Audio enhancement, Whisper transcription, Hinglish captions, censorship review, segmentation, editing and final rendering.
- Full dashboard host/guest presence and OS CPU/RAM/GPU telemetry.

## Known blockers

- The installed Dioxus CLI is 0.7.11 while the latest published compatible workspace Dioxus dependencies available to Cargo are 0.7.10. An attempted 0.7.11 dependency alignment was rejected because that version is not published. The CLI's current rebuild also cannot bootstrap wasm-bindgen-cli because GitHub download access is unavailable in this environment.
- WebRTC remote-network validation requires reachable STUN/TURN infrastructure and browser media permissions.
- Phase 5 browser validation is not claimed: Playwright could not be launched because `npx` stalled resolving the CLI package in this environment. Actual remote-network validation additionally requires a reachable TURN service for restrictive NAT/firewall paths; Cloudflare Tunnel only carries HTTP/WebSocket signaling.
- The requested multi-context Phase 6 browser test was not completed: the installed Chromium Python runner could authenticate and create an episode, but the environment did not provide a stable second independent participant context/media-device run. No WebRTC or queue admission browser success is claimed from that partial smoke.
- FFmpeg, local AI models and NVIDIA encoder availability must be validated on the deployment host before media claims are made.
- The release executable builds successfully, but `cargo run --release -p fgl-server` attempted the required stale-asset rebuild and was blocked because `dx` could not download the missing `generator` crate from `static.crates.io`. The executable therefore did not reach its HTTP listener in this environment. Existing manually bound bundles remain available under ignored `target/` paths for controlled smoke tests.
- The browser build was validated with the installed CLI, but its development bundle still emits the Dioxus rebuild toast and browser-console noise; a production `dx build --release` bundle should be selected once the CLI/framework versions are intentionally aligned.

