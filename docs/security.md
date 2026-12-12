# Authentication and Security

The admin token is server-only. It must be at least 32 characters and must not be a placeholder. Login creates a random expiring session; only its hash is persisted. The raw admin token is never placed in URLs, browser storage, frontend assets or logs.

Admin sessions use HttpOnly SameSite cookies. Protected APIs validate the server-side session on every request. State-changing requests with an Origin header are checked against configured public, LAN and local origins.

Invitation secrets use secure randomness, hashed verification and encrypted redisplay storage. Invitations are episode-scoped, expiring, revocable and single-use. Redemption is transactional and rate-limited.

Socket.IO connections authenticate from session cookies. Room joins are episode- and role-scoped. Waiting founders cannot forward private stage media. Signaling payloads and target identifiers are bounded.

Profile uploads have a route-level 5 MiB limit, actual image decoding, dimension checks and normalized PNG storage. Object keys and export paths are confined by the storage abstraction.

Outstanding deployment evidence includes external penetration testing, HTTPS cookie verification, TURN credential lifecycle testing and public WebSocket-origin testing.
