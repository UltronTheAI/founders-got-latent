import { NextResponse } from "next/server";
import { cookies } from "next/headers";
import { AccessToken } from "livekit-server-sdk";
import { isAdminSession, verifySession } from "../../../lib/auth";
import { studio } from "../../../lib/state";
export async function GET() { const admin = await isAdminSession(); const guest = verifySession((await cookies()).get("fg_guest")?.value); const user = guest ? studio.users.find((x) => x.id === guest.id && x.approved) : null; if (!admin && !user) return NextResponse.json({ error: "Not approved" }, { status: 403 }); const identity = admin ? "host" : user!.id; const token = new AccessToken(process.env.LIVEKIT_API_KEY || "devkey", process.env.LIVEKIT_API_SECRET || "change-this-secret", { identity, name: admin ? "Host" : user!.name, ttl: "2h" }); token.addGrant({ roomJoin: true, room: "founders-got-latent", canPublish: admin || user!.role === "guest", canSubscribe: true, canPublishData: true }); return NextResponse.json({ token: await token.toJwt(), url: process.env.NEXT_PUBLIC_LIVEKIT_URL || "ws://localhost:7880", identity }); }
