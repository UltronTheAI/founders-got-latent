# WebRTC and Browser Media

The frontend uses Rust/WASM bindings over browser media APIs. The media controller requests camera and microphone permission, enumerates devices, attaches previews, monitors microphone levels and tears down tracks when leaving.

Socketioxide provides authenticated Socket.IO-compatible signaling. The initial transport is a bounded four-participant mesh: host, two guests and one active founder. Events include SDP offers/answers, ICE candidates, media controls and presence.

The pre-join flow supports camera/microphone toggles, device selection, resolution fallback, speaker selection where supported, speaker test and recording consent. Screen sharing uses `getDisplayMedia` and detects ended tracks.

Configure STUN and, for restrictive networks, an independently reachable TURN service. Cloudflare Tunnel carries application HTTPS and WebSocket signaling only; it does not relay arbitrary WebRTC UDP media.

The browser media code and signaling authorization are statically checked. Real independent-browser audio/video, screen-share reception, reconnect and TURN relay tests remain outstanding because stable browser contexts, devices and public TURN infrastructure were unavailable.
