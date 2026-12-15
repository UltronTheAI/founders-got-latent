# Founders Got Latent

Minimal private browser recording studio for interviews and founder conversations.

## Run locally

```bash
copy .env.example .env.local
npm install
docker compose up -d
npm run dev
```

Open `http://localhost:3000`. The default development password is `change-this-password`; change it in `.env.local`. For a second device on the LAN, open the app through `http://192.168.1.4:3000` and set `NEXT_PUBLIC_LIVEKIT_URL=ws://192.168.1.4:7880`.

The host signs in, opens the studio, copies the invite link, approves guests, and records the stage. Invite URLs are single-studio, temporary in-memory state. Re-generating the invite invalidates the previous link.

## Deployment

Run the Next.js app as one persistent Node process (`npm run build && npm start`) because studio state is intentionally in memory. Put it behind HTTPS and expose LiveKit with a publicly reachable secure WebSocket URL, UDP/TCP WebRTC ports, and TURN for restrictive networks. The sample Compose file is suitable for development; production LiveKit networking and TLS must be configured for the deployment environment.

## Known limitations

- Recording uses the browser Canvas + MediaRecorder path. It downloads WebM when supported; MP4 is not fabricated. Long recordings should use a browser with the File System Access API for a production-grade chunk sink; this minimal build keeps the browser fallback in memory.
- The recording compositor uses live attached LiveKit video elements and a Web Audio mixed track. Browser support still determines available codecs, screen-share audio, autoplay behavior, and long-recording disk persistence.
- Self-hosted LiveKit on this Windows LAN advertises `192.168.1.4` and uses TCP 7881 plus UDP 7882. Windows Firewall must allow those ports. Use `wss://` and a TURN-capable configuration outside localhost/LAN.
