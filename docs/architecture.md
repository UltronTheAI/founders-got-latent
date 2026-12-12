# Architecture

FGL is a modular Rust monolith.

## Components

- `fgl-server`: Tokio/Axum HTTP server, routing, Socket.IO signaling, authorization and orchestration.
- `fgl-core`: configuration, SQLite migrations, sessions, invitations, queue transitions and filesystem storage.
- `fgl-ui`: Dioxus Web frontend compiled to WebAssembly, routing, forms, media APIs and recording controls.
- `fgl-xtask`: frontend/build validation and workspace convenience commands.
- `processing`: bounded CPU/GPU post-production scheduler inside `fgl-server`.

SQLite is the durable source of truth. Moka and DashMap provide bounded cache and ephemeral presence state. Large media files are stored on the local filesystem, with metadata and manifests in SQLite.

## Startup flow

1. `main` loads `.env`, validates configuration, creates directories and initializes logging.
2. Frontend assets are validated and served from the configured bundle directory.
3. SQLite migrations run with WAL and foreign-key enforcement.
4. Axum exposes health, invitation, participant and protected admin routes.
5. Socketioxide authenticates session cookies before registering signaling handlers.
6. Background processing claims persistent jobs using bounded CPU/GPU semaphores.

## Routing

The server separates `/api/*`, `/health/*`, `/assets/*` and `/wasm/*` from SPA fallback. Frontend routes are served by Dioxus so direct navigation and refresh work without exposing unknown API paths as HTML.

## Data boundaries

SQLite stores durable application metadata. Raw media is not stored as SQLite BLOB data. Editing projects refer to source tracks without rewriting them, and exports are separate files.
