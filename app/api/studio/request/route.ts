import { NextResponse } from "next/server";
import { RoomServiceClient } from "livekit-server-sdk";
import { isAdminSession } from "../../../lib/auth";
import { findRequest, notify, studio } from "../../../lib/state";

const roomName = "founders-got-latent";
function roomService() { const base = process.env.NEXT_PUBLIC_LIVEKIT_URL || "ws://localhost:7880"; return new RoomServiceClient(base.replace(/^ws/, "http"), process.env.LIVEKIT_API_KEY || "devkey", process.env.LIVEKIT_API_SECRET || "change-this-secret"); }
async function updatePermissions(identity: string, role: "guest" | "participant") { try { const service = roomService(); const participants = await service.listParticipants(roomName); if (participants.some((participant) => participant.identity === identity)) await service.updateParticipant(roomName, identity, undefined, { canPublish: role === "guest", canSubscribe: true, canPublishData: true }); } catch { /* The access-token route enforces permissions before a not-yet-connected guest joins. */ } }

export async function POST(request: Request) {
  if (!(await isAdminSession())) return NextResponse.json({ error: "Unauthorized" }, { status: 401 });
  const { id, action, role } = await request.json().catch(() => ({}));
  const identity = String(id); const req = findRequest(identity);
  if (!req && action !== "remove" && action !== "role") return NextResponse.json({ error: "Request not found" }, { status: 404 });
  try {
    if (action === "reject" && req) req.status = "rejected";
    if (action === "approve" && req) { req.status = "approved"; req.role = role === "participant" ? "participant" : "guest"; const existing = studio.users.find((user) => user.id === req.id); if (!existing) studio.users.push({ id: req.id, name: req.name, role: req.role, approved: true, onStage: req.role === "guest", joinedAt: Date.now(), muted: false }); await updatePermissions(identity, req.role); }
    if (action === "remove") { studio.users.splice(studio.users.findIndex((user) => user.id === identity), 1); await roomService().removeParticipant(roomName, identity).catch(() => undefined); }
    if (action === "role") { const user = studio.users.find((item) => item.id === identity); if (user) { user.role = role === "participant" ? "participant" : "guest"; user.onStage = user.role === "guest"; await updatePermissions(identity, user.role); } }
    notify(); return NextResponse.json({ ok: true });
  } catch (error) { return NextResponse.json({ error: error instanceof Error ? error.message : "LiveKit permission update failed" }, { status: 502 }); }
}
