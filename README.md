# Founders Got Latent

Founders Got Latent (FGL) is a Rust-first, self-hosted interview production platform for episode management, participant invitations, browser media capture, WebRTC signaling, recording, local AI processing, editing and video export.

## Quick start

```powershell
Copy-Item .env.example .env
# Set FGL_ADMIN_TOKEN to a unique random value of at least 32 characters.
cargo run --release -p fgl-server
```

The native server listens on port `7777` by default. It loads the root `.env`, initializes SQLite and serves the Dioxus frontend and Axum APIs from one process.

## Important status

The project builds and its Rust test suite passes, but it is not production-approved yet. Real multi-participant WebRTC, TURN/public HTTPS, physical browser media, local AI models and FFmpeg export still require deployment-host validation. See [docs/production-readiness.md](docs/production-readiness.md).

## Documentation

- [Getting started](docs/getting-started.md)
- [Architecture](docs/architecture.md)
- [Configuration](docs/configuration.md)
- [Authentication and security](docs/security.md)
- [Episodes, participants and invitations](docs/episodes-and-invitations.md)
- [WebRTC and media capture](docs/webrtc-and-media.md)
- [Recording and storage](docs/recording-and-storage.md)
- [AI processing](docs/ai-processing.md)
- [Editing and rendering](docs/editing-and-rendering.md)
- [Operations and recovery](docs/operations.md)
- [Testing and validation](docs/testing.md)
- [Production-readiness report](docs/production-readiness.md)

## License

MIT. See [LICENSE](LICENSE).
