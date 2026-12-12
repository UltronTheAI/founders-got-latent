# Configuration

Configuration precedence is process environment, then root `.env`, then built-in defaults.

| Variable | Default | Purpose |
|---|---|---|
| `FGL_HOST` | `0.0.0.0` | Bind address. |
| `FGL_PORT` | `7777` | HTTP/WebSocket port. |
| `FGL_PUBLIC_URL` | `https://record.bluelizard.sbs` | Public invitation origin. |
| `FGL_LAN_URL` | configured LAN URL | LAN invitation origin. |
| `FGL_ADMIN_TOKEN` | none | Required secure admin secret. |
| `FGL_DATA_DIR` | `data` | Persistent storage root. |
| `FGL_DATABASE_URL` | SQLite under data | SQLite connection URL. |
| `FGL_GPU_ENABLED` | `true` | Permit GPU-class jobs. |
| `FGL_MAX_GPU_JOBS` | `1` | GPU concurrency limit. |
| `FGL_MAX_CPU_JOBS` | `4` | CPU concurrency limit. |
| `FGL_SESSION_TTL` | `12` | Session lifetime in hours. |

Recording defaults are 1920x1080 at 30 FPS. Model paths use `FGL_WHISPER_MODEL`, `FGL_AUDIO_MODEL`, `FGL_VAD_MODEL` and `FGL_SEGMENTATION_MODEL`.

WebRTC uses `FGL_STUN_SERVERS`, `FGL_TURN_URL`, `FGL_TURN_USERNAME` and `FGL_TURN_CREDENTIAL`. Never commit credentials.
