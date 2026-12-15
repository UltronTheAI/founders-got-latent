"use client";

import { useEffect, useRef, useState } from "react";
import { ConnectionState, Room, RoomEvent } from "livekit-client";

type AccessResponse = { token: string; url: string; identity: string };
export type RoomLifecycleState = "connecting" | "connected" | "reconnecting" | "disconnected" | "failed";

const accessRequests = new Map<string, Promise<AccessResponse>>();

function accessFor(scope: string) {
  const existing = accessRequests.get(scope);
  if (existing) return existing;
  const request = fetch("/api/studio/access", { cache: "no-store" }).then(async (response) => {
    if (!response.ok) throw new Error(response.status === 403 ? "Waiting for host approval" : `Access request failed (${response.status})`);
    return response.json() as Promise<AccessResponse>;
  }).catch((error) => {
    accessRequests.delete(scope);
    throw error;
  });
  accessRequests.set(scope, request);
  return request;
}

function diagnostic(event: string, details: Record<string, unknown> = {}) {
  console.debug("[FGL][LiveKit]", { event, at: new Date().toISOString(), ...details });
}

export function useLiveKitRoom(isHost: boolean) {
  const roomRef = useRef<Room | null>(null);
  const lifecycle = useRef<{ promise: Promise<Room | null> | null; generation: number; cleanupTimer: ReturnType<typeof setTimeout> | null; mounted: boolean }>({ promise: null, generation: 0, cleanupTimer: null, mounted: false });
  const [state, setState] = useState<RoomLifecycleState>("connecting");
  const [room, setRoom] = useState<Room | null>(null);
  const disconnect = async () => {
    const current = lifecycle.current;
    current.generation += 1;
    current.promise = null;
    const active = roomRef.current;
    roomRef.current = null;
    if (active) {
      diagnostic("manual-disconnect-start", { generation: current.generation });
      await active.disconnect();
    }
    setRoom(null);
    setState("disconnected");
  };

  useEffect(() => {
    const current = lifecycle.current;
    current.mounted = true;
    if (current.cleanupTimer) { clearTimeout(current.cleanupTimer); current.cleanupTimer = null; }
    const cleanup = () => {
      current.mounted = false;
      current.cleanupTimer = setTimeout(() => {
        if (current.mounted) return;
        current.generation += 1;
        const room = roomRef.current;
        roomRef.current = null;
        current.promise = null;
        if (room) {
          diagnostic("room-disconnect-start", { generation: current.generation });
          void room.disconnect().then(() => diagnostic("room-disconnected-cleanup"));
        }
        setRoom(null);
        setState("disconnected");
      }, 0);
    };
    if (current.promise || roomRef.current) return cleanup;

    const generation = current.generation;
    const scope = isHost ? "host" : "guest";
    const connection = (async () => {
      setState("connecting");
      diagnostic("access-request-start", { scope });
      const access = await accessFor(scope);
      if (!current.mounted || current.generation !== generation) return null;
      const room = new Room({ adaptiveStream: true, dynacast: true });
      roomRef.current = room;
      diagnostic("room-created", { scope, generation });
      room.on(RoomEvent.SignalConnected, () => diagnostic("signal-connected", { state: room.state }));
      room.on(RoomEvent.ConnectionStateChanged, (next) => { diagnostic("connection-state", { state: next }); if (next === ConnectionState.Connected) setState("connected"); else if (next === ConnectionState.Reconnecting || next === ConnectionState.SignalReconnecting) setState("reconnecting"); else if (next === ConnectionState.Disconnected) setState("disconnected"); });
      room.on(RoomEvent.Connected, () => { diagnostic("room-connected", { identity: access.identity, roomState: room.state }); setState("connected"); });
      room.on(RoomEvent.Reconnecting, () => { diagnostic("room-reconnecting", { roomState: room.state }); setState("reconnecting"); });
      room.on(RoomEvent.Reconnected, () => { diagnostic("room-reconnected", { roomState: room.state }); setState("connected"); });
      room.on(RoomEvent.Disconnected, (reason) => { diagnostic("room-disconnected", { reason: String(reason ?? "unknown") }); if (current.mounted) setState("disconnected"); });
      room.on(RoomEvent.ParticipantConnected, (participant) => diagnostic("participant-connected", { identity: participant.identity }));
      room.on(RoomEvent.ParticipantDisconnected, (participant, reason) => diagnostic("participant-disconnected", { identity: participant.identity, reason: String(reason ?? "unknown") }));
      room.on(RoomEvent.MediaDevicesError, (error, kind) => diagnostic("media-device-error", { kind, error: error.message }));
      room.on(RoomEvent.TrackSubscriptionFailed, (trackSid, participant, reason) => diagnostic("track-subscription-failed", { trackSid, identity: participant.identity, reason: String(reason ?? "unknown") }));
      room.on(RoomEvent.TrackSubscribed, (track, _publication, participant) => { diagnostic("track-subscribed", { kind: track.kind, identity: participant.identity }); const element = track.attach(); element.dataset.fglIdentity = participant.identity; element.dataset.fglTrackKind = track.kind; element.className = "hidden-track"; document.body.append(element); });
      room.on(RoomEvent.TrackUnsubscribed, (track) => { diagnostic("track-unsubscribed", { kind: track.kind }); track.detach().forEach((element) => element.remove()); });
      const manager = room.engine.pcManager;
      if (manager) manager.onStateChange = (transport, publisher, subscriber) => diagnostic("peer-connection-state", { transport, publisher, subscriber });
      try {
        diagnostic("connect-start", { url: access.url, generation });
        await room.connect(access.url, access.token);
        if (!current.mounted || current.generation !== generation || roomRef.current !== room) { diagnostic("stale-connect-disconnect", { generation }); await room.disconnect(); return null; }
        setRoom(room);
        return room;
      } catch (error) {
        diagnostic("connect-failed", { error: error instanceof Error ? error.message : String(error), roomState: room.state });
        if (roomRef.current === room) { roomRef.current = null; setRoom(null); }
        await room.disconnect().catch(() => undefined);
        throw error;
      }
    })();
    current.promise = connection;
    void connection.catch((error) => { if (current.mounted) { setState("failed"); diagnostic("lifecycle-failed", { error: error instanceof Error ? error.message : String(error) }); } }).finally(() => { if (current.promise === connection) current.promise = null; });
    return cleanup;
  }, [isHost]);

  return { room, state, disconnect };
}
