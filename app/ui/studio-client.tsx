"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import { LocalAudioTrack, LocalVideoTrack } from "livekit-client";
import { Copy, LayoutGrid, LogOut, Mic, MicOff, MoreHorizontal, Radio, RefreshCw, ScreenShare, UserPlus, Users, Video, VideoOff } from "lucide-react";
import { useLiveKitRoom } from "./use-livekit-room";
import { RecordingCompositor } from "./recording-compositor";
import { acquireMediaStream, describeMediaError } from "./media-capture";

type State = { invite: string; requests: { id: string; name: string; status: string; role?: string }[]; users: { id: string; name: string; role: string; onStage: boolean }[]; layout: string; recording: boolean; ended: boolean };
type RecordingState = "idle" | "starting" | "recording" | "stopping" | "finalizing" | "completed" | "failed";
const initial: State = { invite: "", requests: [], users: [], layout: "grid", recording: false, ended: false };
function initials(name: string) { return name.split(" ").map((x) => x[0]).join("").slice(0, 2).toUpperCase(); }
function RemoteTrackView({ item, onPlaybackBlocked }: { item: { key: string; track: import("livekit-client").RemoteTrack; identity: string; name: string }; onPlaybackBlocked: () => void }) { const element = useRef<HTMLVideoElement & HTMLAudioElement>(null); useEffect(() => { const media = element.current; if (!media) return; item.track.attach(media); media.autoplay = true; media.setAttribute("playsinline", "true"); void media.play().catch(onPlaybackBlocked); return () => { item.track.detach(media); }; }, [item.track, onPlaybackBlocked]); return item.track.kind === "video" ? <video ref={element as React.RefObject<HTMLVideoElement>} className="remote-source" data-fgl-remote="true" data-fgl-identity={item.identity} autoPlay playsInline/> : <audio ref={element as React.RefObject<HTMLAudioElement>} data-fgl-remote="true" data-fgl-identity={item.identity} autoPlay/>; }

export default function StudioClient({ isHost = false, displayName = "", initialStream = null }: { isHost?: boolean; displayName?: string; initialStream?: MediaStream | null }) {
  const [state, setState] = useState(initial);
  const [muted, setMuted] = useState(false);
  const [camera, setCamera] = useState(true);
  const [recording, setRecording] = useState(false);
  const [recordingState, setRecordingState] = useState<RecordingState>("idle");
  const [elapsed, setElapsed] = useState(0);
  const [notice, setNotice] = useState("");
  const canvas = useRef<HTMLCanvasElement>(null);
  const recorder = useRef<MediaRecorder | null>(null);
  const chunks = useRef<Blob[]>([]);
  const compositor = useRef<RecordingCompositor | null>(null);
  const { room, state: roomState, remoteTracks, disconnect } = useLiveKitRoom(isHost);
  const localVideo = useRef<HTMLVideoElement>(null);
  const localPreview = useRef<HTMLVideoElement>(null);
  const [localStream, setLocalStream] = useState<MediaStream | null>(initialStream);
  const [mediaErrorText, setMediaErrorText] = useState("");
  const [audioContextState, setAudioContextState] = useState("not-started");
  const [secureContext, setSecureContext] = useState("unknown");
  const [diagnosticsOpen, setDiagnosticsOpen] = useState(false);
  const [mediaStats, setMediaStats] = useState({ localAudio: 0, localVideo: 0, remoteAudio: 0, remoteVideo: 0, canvasFps: 0, bytes: 0, chunks: 0, recorder: "inactive", mime: "" });
  const localTracksPromise = useRef<Promise<MediaStream> | null>(null);
  const onPlaybackBlocked = useCallback(() => setNotice("Click a studio control to enable remote audio/video playback."), []);

  const refresh = useCallback(async () => { const response = await fetch("/api/studio", { cache: "no-store" }); if (response.ok) setState(await response.json()); }, []);
  useEffect(() => { const events = new EventSource("/api/studio/events"); events.onmessage = (event) => { const data = JSON.parse(event.data); if (data.invite) setState(data); }; return () => events.close(); }, []);
  useEffect(() => { if (!room) return; let cancelled = false; if (!localTracksPromise.current) { localTracksPromise.current = initialStream ? Promise.resolve(initialStream) : acquireMediaStream().then((result) => { const errors = [result.cameraError ? describeMediaError(result.cameraError, "camera") : "", result.microphoneError ? describeMediaError(result.microphoneError, "microphone") : ""].filter(Boolean).join(" "); if (errors) { setMediaErrorText(errors); setNotice(errors); } if (!result.stream.getTracks().length) throw new Error(errors || "No camera or microphone track is available."); return result.stream; }); } void localTracksPromise.current.then(async (stream) => { if (cancelled || room.state !== "connected") return; setLocalStream(stream); const audio = stream.getAudioTracks()[0]; const video = stream.getVideoTracks()[0]; if (audio && !room.localParticipant.audioTrackPublications.size) await room.localParticipant.publishTrack(new LocalAudioTrack(audio, undefined, true)); if (video && !room.localParticipant.videoTrackPublications.size) await room.localParticipant.publishTrack(new LocalVideoTrack(video, undefined, true)); setMediaStats((stats) => ({ ...stats, localAudio: audio ? 1 : 0, localVideo: video ? 1 : 0 })); }).catch((error) => { const message = error instanceof Error ? error.message : "Media capture failed."; setMediaErrorText(message); setNotice(message); }); return () => { cancelled = true; }; }, [room, initialStream]);
  useEffect(() => { for (const element of [localVideo.current, localPreview.current]) { if (!element || !localStream) continue; element.srcObject = localStream; element.muted = true; element.autoplay = true; element.playsInline = true; void element.play().catch(() => setNotice("Click a studio control to start local video playback.")); } }, [localStream]);
  useEffect(() => { if (!recording) return; const timer = setInterval(() => setElapsed((value) => value + 1), 1000); return () => clearInterval(timer); }, [recording]);
  useEffect(() => { queueMicrotask(() => setSecureContext(window.isSecureContext ? "yes" : "no")); }, []);
  useEffect(() => { if (!compositor.current || recordingState !== "recording") return; compositor.current.sync(remoteTracks, new Set(["host", ...state.users.filter((user) => user.onStage).map((user) => user.id)])); }, [remoteTracks, state.users, recordingState]);

  const action = async (body: object) => { const response = await fetch("/api/studio", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) }); if (response.ok) setState(await response.json()); };
  const requestAction = async (id: string, actionName: string, role?: string) => { await fetch("/api/studio/request", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ id, action: actionName, role }) }); refresh(); };
  const copy = async () => { await navigator.clipboard.writeText(`${location.origin}/join/${state.invite}`); setNotice("Invite link copied"); setTimeout(() => setNotice(""), 1800); };
  const startRecording = async () => {
    if (recordingState !== "idle" && recordingState !== "completed" && recordingState !== "failed") return;
    if (!canvas.current || !localVideo.current) return;
    setRecordingState("starting");
    try {
      const onStage = new Set(["host", ...state.users.filter((user) => user.onStage).map((user) => user.id)]);
      const nextCompositor = new RecordingCompositor(canvas.current, localVideo.current, localStream, remoteTracks, onStage, (fps) => setMediaStats((stats) => ({ ...stats, canvasFps: fps })));
      await nextCompositor.start();
      setAudioContextState(nextCompositor.audioContext.state);
      const stream = nextCompositor.output;
      if (!stream.getVideoTracks().some((track) => track.readyState === "live") || !stream.getAudioTracks().some((track) => track.readyState === "live")) throw new Error("Recording output did not contain live audio and video tracks.");
      const type = ["video/webm;codecs=vp9,opus", "video/webm;codecs=vp8,opus", "video/webm", "video/mp4"].find((candidate) => MediaRecorder.isTypeSupported(candidate)) || "";
      if (!type) throw new Error("This browser does not support a recording format.");
      const mediaRecorder = new MediaRecorder(stream, { mimeType: type, videoBitsPerSecond: 8_000_000, audioBitsPerSecond: 192_000 });
      recorder.current = mediaRecorder;
      compositor.current = nextCompositor;
      chunks.current = [];
      setMediaStats((stats) => ({ ...stats, bytes: 0, chunks: 0, recorder: "starting", mime: type }));
      mediaRecorder.onstart = () => { setRecordingState("recording"); setRecording(true); setMediaStats((stats) => ({ ...stats, recorder: "recording" })); void action({ action: "recording", value: true }); };
      mediaRecorder.ondataavailable = (event) => { if (event.data.size > 0) { chunks.current.push(event.data); setMediaStats((stats) => ({ ...stats, chunks: stats.chunks + 1, bytes: stats.bytes + event.data.size })); } };
      mediaRecorder.onerror = (event) => { setRecordingState("failed"); setRecording(false); setNotice(`Recording error: ${event.error?.message || "unknown MediaRecorder error"}`); nextCompositor.stopRendering(); };
      mediaRecorder.onstop = () => { setRecordingState("finalizing"); const blob = new Blob(chunks.current, { type: mediaRecorder.mimeType }); if (!blob.size) { setRecordingState("failed"); setNotice("Recording failed: the browser produced zero bytes."); nextCompositor.stopRendering(); return; } const link = document.createElement("a"); link.href = URL.createObjectURL(blob); link.download = `founders-got-latent-${new Date().toISOString().slice(0, 10)}.${mediaRecorder.mimeType.includes("mp4") ? "mp4" : "webm"}`; link.click(); setRecordingState("completed"); setRecording(false); setElapsed(0); setMediaStats((stats) => ({ ...stats, recorder: "inactive" })); nextCompositor.stopRendering(); void action({ action: "recording", value: false }); setTimeout(() => URL.revokeObjectURL(link.href), 60_000); };
      mediaRecorder.start(1000);
    } catch (error) { compositor.current?.stopRendering(); compositor.current = null; setRecordingState("failed"); setNotice(error instanceof Error ? error.message : "Recording could not start."); }
  };
  const stopRecording = () => { if (!recorder.current || recorder.current.state !== "recording") return; setRecordingState("stopping"); setMediaStats((stats) => ({ ...stats, recorder: "stopping" })); recorder.current.stop(); };

  return <main className="studio">
    <header className="topbar"><div className="brand-line"><div className="brand-mark small">F<span>G</span>L</div><strong>Founders Got Latent</strong><span className="live-pill"><i className={roomState === "connected" ? "green" : "yellow"}/> {roomState}</span></div><div className="top-actions">{recording && <span className="recording-pill"><i/> REC {String(Math.floor(elapsed / 60)).padStart(2, "0")}:{String(elapsed % 60).padStart(2, "0")}</span>}{isHost && <><button className="secondary" onClick={copy}><Copy size={15}/> Copy invite</button><button className="icon-button" title="Regenerate invite" onClick={() => action({ action: "regenerate" })}><RefreshCw size={15}/></button></>}</div></header>
    <section className="studio-body"><div className="stage-wrap"><div className="stage-head"><span>PROGRAM</span><span>{state.layout === "grid" ? "Automatic grid" : state.layout === "speaker" ? "Active speaker" : "Screen share"}</span></div><div className={`stage layout-${state.layout}`}><canvas ref={canvas} width="1920" height="1080" className="record-canvas"/><video ref={localVideo} className="local-source" data-fgl-local="true" autoPlay muted playsInline/><div className="host-tile"><video ref={localPreview} className="local-preview" autoPlay muted playsInline/><div className="avatar">{initials(isHost ? "Host" : displayName || "You")}</div><span>{isHost ? "Host" : displayName || "You"}</span><Mic size={13}/></div>{state.users.filter((user) => user.onStage).map((user) => <div className="person-tile" key={user.id}><div className="avatar">{initials(user.name)}</div><span>{user.name}</span><Mic size={13}/></div>)}{remoteTracks.map((item) => <RemoteTrackView key={item.key} item={item} onPlaybackBlocked={onPlaybackBlocked} />)}</div>{notice && <div className="notice">{notice}</div>}<div className="toolbar"><button className={muted ? "control" : "control active"} onClick={() => { void room?.startAudio(); setMuted(!muted); void room?.localParticipant.setMicrophoneEnabled(muted); }}>{muted ? <MicOff size={17}/> : <Mic size={17}/>} {muted ? "Unmute" : "Mute"}</button><button className={camera ? "control active" : "control"} onClick={() => { void room?.startVideo(); setCamera(!camera); void room?.localParticipant.setCameraEnabled(!camera); }}>{camera ? <Video size={17}/> : <VideoOff size={17}/>} Camera</button><button className="control" onClick={() => { void room?.startAudio(); void room?.localParticipant.setScreenShareEnabled(true, { audio: true }); }}><ScreenShare size={17}/> Share screen</button><div className="toolbar-spacer"/>{isHost && <button disabled={recordingState === "starting" || recordingState === "stopping" || recordingState === "finalizing"} className={recording ? "danger" : "primary"} onClick={recording ? stopRecording : startRecording}><Radio size={17}/>{recording ? "Stop recording" : recordingState === "starting" ? "Starting…" : "Start recording"}</button>}<button className="control" onClick={() => { void disconnect(); if (!isHost) location.href = "/"; }}><LogOut size={17}/> Leave</button></div></div>
      <aside className="sidebar"><div className="sidebar-section"><div className="section-title"><span>JOIN REQUESTS</span>{state.requests.filter((request) => request.status === "pending").length > 0 && <b>{state.requests.filter((request) => request.status === "pending").length}</b>}</div>{state.requests.filter((request) => request.status === "pending").map((request) => <div className="request" key={request.id}><div className="avatar sm">{initials(request.name)}</div><div className="request-info"><strong>{request.name}</strong><small>Wants to join</small></div><div className="request-buttons"><button title="Add as guest" onClick={() => requestAction(request.id, "approve", "guest")}><UserPlus size={14}/></button><button title="Add participant" onClick={() => requestAction(request.id, "approve", "participant")}><Users size={14}/></button><button className="reject" title="Reject" onClick={() => requestAction(request.id, "reject")}><MoreHorizontal size={15}/></button></div></div>)}{!state.requests.some((request) => request.status === "pending") && <p className="empty">No one is waiting.</p>}</div><div className="sidebar-section"><div className="section-title"><span>IN STUDIO</span><span className="count">{state.users.length + 1}</span></div><div className="user-row"><div className="avatar sm">H</div><span>Host</span><em>On stage</em></div>{state.users.map((user) => <div className="user-row" key={user.id}><div className="avatar sm">{initials(user.name)}</div><span>{user.name}</span><em>{user.role === "guest" ? "Guest" : "Participant"}</em>{isHost && <button className="remove" onClick={() => requestAction(user.id, "remove")}>Remove</button>}</div>)}</div>{isHost && <div className="sidebar-section layouts"><div className="section-title">RECORDING LAYOUT</div>{([["grid", "Automatic grid"], ["speaker", "Active speaker"], ["screen", "Screen share"]] as const).map(([value, label]) => <button key={value} className={state.layout === value ? "layout-choice selected" : "layout-choice"} onClick={() => action({ action: "layout", layout: value })}><LayoutGrid size={15}/>{label}</button>)}</div>}</aside>
    </section>
    {process.env.NODE_ENV !== "production" && <details className="diagnostics" open={diagnosticsOpen} onToggle={(event) => setDiagnosticsOpen((event.currentTarget as HTMLDetailsElement).open)}><summary>Developer diagnostics</summary><div className="diagnostics-grid"><span>Secure context</span><b>{secureContext}</b><span>LiveKit</span><b>{roomState}</b><span>Local tracks</span><b>{mediaStats.localAudio} audio · {mediaStats.localVideo} video</b><span>Remote tracks</span><b>{remoteTracks.filter((item) => item.track.kind === "audio").length} audio · {remoteTracks.filter((item) => item.track.kind === "video").length} video</b><span>AudioContext</span><b>{audioContextState}</b><span>Canvas FPS</span><b>{mediaStats.canvasFps}</b><span>Recorder</span><b>{mediaStats.recorder}</b><span>MIME</span><b>{mediaStats.mime || "—"}</b><span>Chunks / bytes</span><b>{mediaStats.chunks} / {mediaStats.bytes}</b><span>Last media error</span><b>{mediaErrorText || "—"}</b></div></details>}
  </main>;
}
