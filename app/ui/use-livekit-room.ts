"use client";

import { useEffect, useState } from "react";
import type { RemoteTrack } from "livekit-client";
import { Track } from "livekit-client";

export type AccessResponse = { token: string; url: string; identity: string };
export type RoomLifecycleState = "connecting" | "connected" | "reconnecting" | "disconnected" | "failed";
export type RemoteTrackInfo = { key: string; track: RemoteTrack; identity: string; name: string; source: Track.Source };
const accessRequests = new Map<string, Promise<AccessResponse>>();

function accessFor(scope: string) {
  const existing = accessRequests.get(scope);
  if (existing) return existing;
  const request = fetch("/api/studio/access", { cache: "no-store" }).then(async (response) => { if (!response.ok) throw new Error(response.status === 403 ? "Waiting for host approval" : `Access request failed (${response.status})`); return response.json() as Promise<AccessResponse>; }).catch((error) => { accessRequests.delete(scope); throw error; });
  accessRequests.set(scope, request);
  return request;
}

export function useLiveKitRoom(isHost: boolean) {
  const [access, setAccess] = useState<AccessResponse | null>(null);
  const [state, setState] = useState<RoomLifecycleState>("connecting");
  useEffect(() => { let active = true; const scope = isHost ? "host" : "guest"; void accessFor(scope).then((value) => { if (active) { setAccess(value); setState("connecting"); } }).catch((error) => { if (active) setState("failed"); console.debug("[FGL][LiveKit] access-failed", { message: error instanceof Error ? error.message : String(error) }); }); return () => { active = false; }; }, [isHost]);
  return { access, state };
}
