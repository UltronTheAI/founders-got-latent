import { NextResponse } from "next/server";
import { isAdminSession, randomToken } from "../../lib/auth";
import { notify, publicState, studio } from "../../lib/state";
export async function GET() { if (!(await isAdminSession())) return NextResponse.json({ error: "Unauthorized" }, { status: 401 }); return NextResponse.json(publicState()); }
export async function POST(request: Request) { if (!(await isAdminSession())) return NextResponse.json({ error: "Unauthorized" }, { status: 401 }); const body = await request.json().catch(() => ({})); if (body.action === "regenerate") studio.invite = randomToken(); if (body.action === "layout" && ["grid", "speaker", "screen"].includes(body.layout)) studio.layout = body.layout; if (body.action === "recording") studio.recording = Boolean(body.value); if (body.action === "end") studio.ended = true; notify(); return NextResponse.json(publicState()); }
