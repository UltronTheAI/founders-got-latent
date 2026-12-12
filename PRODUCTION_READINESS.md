# Founders Got Latent Production Readiness Audit

Audit date: 2026-12-12

Decision: **NO-GO**

Risk class: High. The application crosses authentication, private media, browser permissions, WebRTC, local recording, AI processing and filesystem trust boundaries.

## Decision basis

The Rust application compiles and its persistence/authentication/queue unit and integration coverage passes, but the release cannot be approved until real media and deployment evidence exists. The most important missing evidence is a complete multi-participant recording rendered to a validated MP4, real WebRTC across independent browser contexts, TURN/public HTTPS validation, and a 60-minute recording soak.

## Verified

- `cargo fmt --all -- --check`: passed.
- `cargo check --locked --workspace`: passed.
- `cargo clippy --locked --workspace --all-targets -- -D warnings`: passed.
- `cargo test --locked --workspace`: 19 passed, 0 failed.
- `cargo check --locked -p fgl-ui --target wasm32-unknown-unknown`: passed.
- `cargo build --locked --release -p fgl-server`: passed.
- Authentication/session, invitation redemption, expiration, duplicate redemption, episode lifecycle, queue capacity, concurrent single-founder admission, recording manifest/chunk idempotency, processing jobs and editing timeline tests passed.
- Runtime GPU detection: NVIDIA GeForce RTX 5050 Laptop GPU, 8151 MiB reported VRAM, driver 592.27.
- Security hardening added: state-changing Origin validation, route-level 5 MiB multipart limits, decoded image validation and normalized PNG profile storage.
- Storage path traversal protections and protected administrative routes are covered by existing tests and route middleware.

## Required evidence not obtained

| Area | Result | Reason |
|---|---|---|
| Native `cargo run --release -p fgl-server` | Blocked | Automatic frontend rebuild is blocked by the installed Dioxus CLI/download path in this environment. |
| Real camera/microphone capture | Not run | No physical media devices available to the browser runner. |
| Multi-context WebRTC | Not run | Stable independent browser contexts/media devices unavailable. |
| Screen sharing | Not run | Browser permission/device environment unavailable. |
| TURN/public HTTPS | Not run | Requires externally reachable TURN and deployed Cloudflare credentials/domain. |
| Live recording recovery | Not run | No real browser media session. |
| 60-minute soak | Not run | No validated recording pipeline/fixture. |
| Whisper/RNNoise/DeepFilterNet/VAD | Blocked | Models/tools are not installed. |
| FFmpeg/ffprobe rendering | Blocked | Resolved WinGet executables return `Access is denied` when invoked. |
| Final MP4 playback/sync benchmark | Not run | Depends on usable FFmpeg and a complete real recording. |

## Security findings and mitigations

- Admin sessions use hashed, expiring SQLite-backed tokens and HttpOnly SameSite cookies.
- Administrative APIs and signaling connections require server-side authorization.
- Invitation secrets are protected at rest and redemption is transactional/single-use.
- Origin validation now rejects disallowed origins on state-changing HTTP requests when an Origin header is present. Same-origin requests without an Origin header remain supported for native/integration clients.
- Profile image uploads are bounded to 5 MiB at the route boundary, decoded as actual images, dimension-limited and normalized to PNG before storage.
- Filesystem object paths are confined by the storage abstraction and export download paths are confined to the exports directory.
- Remaining security evidence gap: external penetration testing, deployed HTTPS cookie verification, TURN credential lifecycle validation and WebSocket origin testing on the public deployment remain outstanding.

## Capacity and resource evidence

- Configured processing defaults: one GPU job and four CPU jobs.
- Detected GPU: RTX 5050 Laptop GPU, 8151 MiB reported VRAM.
- Actual CPU, RAM, disk, GPU utilization, VRAM utilization, network usage and render speed were not measured in a sustained production workload.
- No 60-minute recording storage growth or minimum-free-disk behavior was validated.

## Deployment requirements

Native Windows startup:

```powershell
Copy-Item .env.example .env
# Set a unique FGL_ADMIN_TOKEN of at least 32 characters in .env.
cargo run --release -p fgl-server
```

The production tunnel is separate from the native server:

```powershell
$env:CLOUDFLARE_TUNNEL_TOKEN = '<token>'
docker compose up -d cloudflared
```

Cloudflare Tunnel carries HTTPS application traffic and WebSocket signaling; it is not a WebRTC UDP relay. A separately reachable STUN/TURN service is required for restrictive NAT/firewall paths.

## Release gates before changing to GO

1. Repair or explicitly provision executable FFmpeg and ffprobe, then run a real export and capture ffprobe output, file size, duration, FPS, codecs and playback evidence.
2. Install and validate the selected Whisper/audio/VAD/segmentation models with checksums and record actual processing timings.
3. Run independent browser contexts with real or approved synthetic browser media and verify received audio samples/video frames, screen share and reconnect behavior.
4. Validate Cloudflare HTTPS, secure cookies, WebSocket signaling and TURN relay from a separate network.
5. Run recording interruption, restart recovery, disk-pressure and minimum 60-minute soak tests.
6. Measure CPU, RAM, disk, network, GPU and VRAM usage during recording and rendering.
7. Re-run this report with artifacts and assign a human release approver.

