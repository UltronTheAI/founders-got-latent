# Operations and Recovery

`/health/live` indicates process responsiveness. `/health/ready` checks application readiness. Neither endpoint proves camera, WebRTC, FFmpeg, model or TURN readiness.

SQLite migrations are additive and use WAL/foreign keys. Sessions expire by time. Interrupted recording sessions are marked for recovery. Persistent processing jobs remain in SQLite after restart.

Back up SQLite together with referenced media using a consistent backup strategy. Never delete raw recordings automatically.

Run only the pinned Cloudflare Tunnel container from `compose.yaml`; keep the Rust server native on Windows. Supply `CLOUDFLARE_TUNNEL_TOKEN` through the environment.

Incident checks: inspect health endpoints, structured logs without secrets, SQLite integrity, disk space, recording recovery status and processing job errors. Preserve raw media before reprocessing.
