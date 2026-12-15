"use client";

import { useEffect, useRef, useState } from "react";
import { Camera, CameraOff, Check, Mic, MicOff } from "lucide-react";
import StudioClient from "./studio-client";
import { acquireMediaStream, describeMediaError } from "./media-capture";
import type { MediaCaptureResult } from "./media-capture";

export default function JoinClient({ invite }: { invite: string }) {
  const [name, setName] = useState("");
  const [preview, setPreview] = useState<MediaStream | null>(null);
  const [mic, setMic] = useState(true);
  const [cam, setCam] = useState(true);
  const [requestId, setRequestId] = useState("");
  const [status, setStatus] = useState<"form" | "waiting" | "rejected" | "approved">("form");
  const [mediaErrorText, setMediaErrorText] = useState("");
  const [deviceCounts, setDeviceCounts] = useState({ cameras: 0, microphones: 0 });
  const video = useRef<HTMLVideoElement>(null);
  const mediaPromise = useRef<Promise<MediaCaptureResult> | null>(null);

  useEffect(() => {
    let active = true;
    if (!navigator.mediaDevices?.getUserMedia) { queueMicrotask(() => setMediaErrorText("Camera and microphone require a secure browser context with mediaDevices support.")); return; }
    if (!mediaPromise.current) mediaPromise.current = acquireMediaStream();
    void mediaPromise.current.then(async (result) => { if (!active) return; setDeviceCounts({ cameras: result.cameras, microphones: result.microphones }); const errors = [result.cameraError ? describeMediaError(result.cameraError, "camera") : "", result.microphoneError ? describeMediaError(result.microphoneError, "microphone") : ""].filter(Boolean).join(" "); if (errors) setMediaErrorText(errors); if (result.stream.getTracks().length) { setPreview(result.stream); if (video.current) { video.current.srcObject = result.stream; await video.current.play().catch(() => undefined); } } }).catch((error) => { if (active) setMediaErrorText(error instanceof Error ? error.message : "Media capture failed."); });
    return () => { active = false; };
  }, []);

  useEffect(() => { if (!requestId) return; const events = new EventSource("/api/studio/events"); events.onmessage = (event) => { const data = JSON.parse(event.data); const request = data.requests?.find((item: { id: string }) => item.id === requestId); if (request?.status === "approved") setStatus("approved"); if (request?.status === "rejected") setStatus("rejected"); }; return () => events.close(); }, [requestId]);
  if (status === "approved") return <StudioClient displayName={name} initialStream={preview} />;
  if (status === "waiting" || status === "rejected") return <main className="join-shell"><div className="join-card"><div className="brand-mark small">F<span>G</span>L</div>{status === "waiting" ? <><h1>Waiting for the host</h1><p className="muted">The host will let you in when they’re ready.</p><div className="pulse-dot"/></> : <><h1>Request declined</h1><p className="muted">The host did not approve this request.</p><button className="secondary" onClick={() => { setStatus("form"); setRequestId(""); }}>Try again</button></>}</div></main>;
  return <main className="join-shell"><div className="join-card wide"><div className="brand-row"><div className="brand-mark small">F<span>G</span>L</div><span className="eyebrow">YOU’RE INVITED</span></div><h1>Join the conversation</h1><p className="muted">Check your setup before requesting access.</p><div className="preview"><video ref={video} autoPlay muted playsInline/><div className="preview-label">Preview · {deviceCounts.cameras} camera{deviceCounts.cameras === 1 ? "" : "s"} · {deviceCounts.microphones} mic{deviceCounts.microphones === 1 ? "" : "s"}</div></div>{mediaErrorText && <p className="error">{mediaErrorText}</p>}<label htmlFor="name">Display name</label><input id="name" value={name} onChange={(event) => setName(event.target.value)} placeholder="Your name" maxLength={60}/><div className="join-actions"><button className={mic ? "control active" : "control"} onClick={() => { setMic(!mic); preview?.getAudioTracks().forEach((track) => { track.enabled = !mic; }); }}>{mic ? <Mic size={16}/> : <MicOff size={16}/>} Mic</button><button className={cam ? "control active" : "control"} onClick={() => { setCam(!cam); preview?.getVideoTracks().forEach((track) => { track.enabled = !cam; }); }}>{cam ? <Camera size={16}/> : <CameraOff size={16}/>} Camera</button></div><button className="primary full" disabled={!name.trim()} onClick={async () => { const response = await fetch("/api/studio/join", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ name, invite }) }); const data = await response.json(); if (response.ok) { setRequestId(data.requestId); setStatus("waiting"); } else setMediaErrorText(data.error || "Unable to request access."); }}>Request to join <Check size={16}/></button></div></main>;
}
