# Founders Got Latent Engineering Rules

These rules govern every subsequent implementation phase of Founders Got Latent (FGL).

1. Inspect the existing repository before implementing anything.
2. Preserve working functionality and existing database records.
3. Use the already installed Dioxus CLI. Do not reinstall or downgrade it. Keep framework dependencies at published compatible versions.
4. Keep the implementation Rust-first. Use browser JavaScript interoperability only where required for browser APIs.
5. Never implement fake functionality, dummy API responses, simulated recording or hardcoded runtime metrics.
6. Every visible button must perform its advertised operation.
7. Every feature must have loading, success, failure and empty states where applicable.
8. Persist all important application state.
9. Use bounded concurrency, explicit resource limits and graceful shutdown.
10. Never block Tokio runtime workers with CPU-intensive processing.
11. Never expose credentials, invitation secrets or private media through logs.
12. Do not delete existing data to resolve migration failures.
13. Do not claim completion based solely on successful compilation.
14. Test actual browser workflows using the running application.
15. Keep README.md empty.
16. Maintain IMPLEMENTATION_STATUS.md with completed features, pending features, test results and known blockers.
17. Do not commit secrets, recordings, models or SQLite databases.
18. Preserve the existing dark production-studio design.
19. Run formatting, Clippy, relevant tests and actual frontend/backend builds after each phase.
20. Stop and report genuine blockers instead of hiding them behind placeholders.

## Existing technology and deployment targets

- Rust modular workspace with Axum, Tokio, SQLx/SQLite and Dioxus Web.
- Dioxus dependencies remain at the published compatible versions in Cargo manifests; use the installed Dioxus CLI rather than reinstalling or downgrading it.
- Socketioxide, browser WebRTC, local filesystem storage and Windows 11 are in scope.
- Target host: Intel Core Ultra 7 255H, 24 GB RAM, NVIDIA RTX 5050 8 GB VRAM.
- Application port: 7777.
- Public URL: https://record.bluelizard.sbs.

