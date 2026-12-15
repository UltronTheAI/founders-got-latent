"use client";

import type { RemoteTrackInfo } from "./use-livekit-room";

type Source = { video: HTMLVideoElement; track?: { attach: (element: HTMLMediaElement) => void; detach: (element: HTMLMediaElement) => void }; stream?: MediaStream };

export class RecordingCompositor {
  readonly canvas: HTMLCanvasElement;
  readonly output: MediaStream;
  readonly audioContext: AudioContext;
  private readonly destination: MediaStreamAudioDestinationNode;
  private readonly localStream: MediaStream | null;
  private remoteTracks: RemoteTrackInfo[];
  private onStage: Set<string>;
  private sources = new Map<string, MediaStreamAudioSourceNode>();
  private videos = new Map<string, Source>();
  private frame = 0;
  private frames = 0;
  private lastFpsAt = performance.now();
  private readonly reportFps: (fps: number) => void;
  fps = 0;

  constructor(canvas: HTMLCanvasElement, localStream: MediaStream | null, remoteTracks: RemoteTrackInfo[], onStage: Set<string>, onFps: (fps: number) => void) {
    this.canvas = canvas; this.localStream = localStream; this.remoteTracks = remoteTracks; this.onStage = onStage; this.reportFps = onFps;
    this.audioContext = new AudioContext(); this.destination = this.audioContext.createMediaStreamDestination();
    if (localStream) this.addAudioSource("local", localStream);
    this.output = new MediaStream([...canvas.captureStream(30).getVideoTracks(), ...this.destination.stream.getAudioTracks()]);
    this.render = this.render.bind(this);
  }

  async start() { await this.audioContext.resume(); this.sync(this.remoteTracks, this.onStage); this.frame = requestAnimationFrame(this.render); }

  sync(remoteTracks: RemoteTrackInfo[], onStage: Set<string>) {
    this.remoteTracks = remoteTracks; this.onStage = onStage;
    for (const item of remoteTracks) { if (!onStage.has(item.identity)) continue; if (item.track.kind === "audio") this.addAudioSource(item.key, new MediaStream([item.track.mediaStreamTrack])); if (item.track.kind === "video") this.ensureVideoSource(item.key, item.track); }
    for (const [key, source] of this.sources) if (key !== "local" && !remoteTracks.some((item) => item.key === key && item.track.kind === "audio" && onStage.has(item.identity))) { source.disconnect(); this.sources.delete(key); }
    for (const [key, source] of this.videos) if (key !== "local" && !remoteTracks.some((item) => item.key === key && item.track.kind === "video" && onStage.has(item.identity))) { source.track?.detach(source.video); source.video.srcObject = null; this.videos.delete(key); }
  }

  private addAudioSource(key: string, stream: MediaStream) { if (this.sources.has(key)) return; const source = this.audioContext.createMediaStreamSource(stream); source.connect(this.destination); this.sources.set(key, source); }

  private ensureVideoSource(key: string, track: RemoteTrackInfo["track"]) {
    if (this.videos.has(key)) return;
    const video = document.createElement("video"); video.autoplay = true; video.playsInline = true; video.muted = true; video.dataset.fglRecorderElement = key; track.attach(video);
    void video.play().catch((error: unknown) => { if (!(error instanceof DOMException && error.name === "AbortError")) console.debug("[FGL][recording-media] playback-failed", { trackSid: track.sid, errorName: error instanceof Error ? error.name : "UnknownError", message: error instanceof Error ? error.message : String(error) }); });
    this.videos.set(key, { video, track });
  }

  private ensureLocalVideo() {
    if (!this.localStream || this.videos.has("local")) return;
    const video = document.createElement("video"); video.autoplay = true; video.playsInline = true; video.muted = true; video.srcObject = this.localStream;
    void video.play().catch((error: unknown) => { if (!(error instanceof DOMException && error.name === "AbortError")) console.debug("[FGL][recording-media] local-playback-failed", { errorName: error instanceof Error ? error.name : "UnknownError", message: error instanceof Error ? error.message : String(error) }); });
    this.videos.set("local", { video, stream: this.localStream });
  }

  private render(now: number) {
    const context = this.canvas.getContext("2d"); if (!context) return; this.ensureLocalVideo(); const width = this.canvas.width; const height = this.canvas.height; context.fillStyle = "#101114"; context.fillRect(0, 0, width, height);
    const videos: { element: HTMLVideoElement; label: string }[] = []; const local = this.videos.get("local")?.video; if (local && local.readyState >= HTMLMediaElement.HAVE_CURRENT_DATA && local.videoWidth > 0) videos.push({ element: local, label: "Host" });
    for (const item of this.remoteTracks.filter((entry) => entry.track.kind === "video" && this.onStage.has(entry.identity))) { const video = this.videos.get(item.key)?.video; if (video && video.readyState >= HTMLMediaElement.HAVE_CURRENT_DATA && video.videoWidth > 0) videos.push({ element: video, label: item.name }); }
    const columns = videos.length > 1 ? 2 : 1; const rows = Math.max(1, Math.ceil(videos.length / columns)); const tileWidth = width / columns; const tileHeight = height / rows;
    videos.forEach(({ element, label }, index) => { const x = (index % columns) * tileWidth; const y = Math.floor(index / columns) * tileHeight; const scale = Math.max(tileWidth / element.videoWidth, tileHeight / element.videoHeight); const sourceWidth = tileWidth / scale; const sourceHeight = tileHeight / scale; const sx = (element.videoWidth - sourceWidth) / 2; const sy = (element.videoHeight - sourceHeight) / 2; context.drawImage(element, sx, sy, sourceWidth, sourceHeight, x, y, tileWidth, tileHeight); context.fillStyle = "#0009"; context.fillRect(x + 16, y + tileHeight - 48, context.measureText(label).width + 28, 30); context.fillStyle = "#fff"; context.font = "20px Arial"; context.fillText(label, x + 28, y + tileHeight - 27); });
    if (!videos.length) { context.fillStyle = "#a1a1aa"; context.font = "32px Arial"; context.fillText("Waiting for live video…", 80, 100); }
    this.frames += 1; if (now - this.lastFpsAt >= 1000) { this.fps = this.frames; this.frames = 0; this.lastFpsAt = now; this.reportFps(this.fps); } this.frame = requestAnimationFrame(this.render);
  }

  stopRendering() { cancelAnimationFrame(this.frame); for (const source of this.sources.values()) source.disconnect(); for (const source of this.videos.values()) { source.track?.detach(source.video); source.video.pause(); source.video.srcObject = null; } this.sources.clear(); this.videos.clear(); void this.audioContext.close(); }
}
