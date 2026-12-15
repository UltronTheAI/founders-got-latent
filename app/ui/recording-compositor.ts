"use client";

import type { RemoteTrackInfo } from "./use-livekit-room";

export class RecordingCompositor {
  readonly canvas: HTMLCanvasElement;
  readonly output: MediaStream;
  readonly audioContext: AudioContext;
  private readonly destination: MediaStreamAudioDestinationNode;
  private readonly localVideo: HTMLVideoElement;
  private remoteTracks: RemoteTrackInfo[] = [];
  private onStage = new Set<string>();
  private sources = new Map<string, MediaStreamAudioSourceNode>();
  private frame = 0;
  private frames = 0;
  private lastFpsAt = performance.now();
  fps = 0;

  constructor(canvas: HTMLCanvasElement, localVideo: HTMLVideoElement, localStream: MediaStream | null, remoteTracks: RemoteTrackInfo[], onStage: Set<string>, onFps: (fps: number) => void) {
    this.canvas = canvas;
    this.localVideo = localVideo;
    this.remoteTracks = remoteTracks;
    this.onStage = onStage;
    this.audioContext = new AudioContext();
    this.destination = this.audioContext.createMediaStreamDestination();
    if (localStream) this.addAudioSource("local", localStream);
    this.output = new MediaStream([...canvas.captureStream(30).getVideoTracks(), ...this.destination.stream.getAudioTracks()]);
    this.render = this.render.bind(this);
    this.reportFps = onFps;
  }

  private reportFps: (fps: number) => void;
  async start() { await this.audioContext.resume(); this.sync(this.remoteTracks, this.onStage); this.frame = requestAnimationFrame(this.render); }
  sync(remoteTracks: RemoteTrackInfo[], onStage: Set<string>) { this.remoteTracks = remoteTracks; this.onStage = onStage; for (const item of remoteTracks.filter((item) => item.track.kind === "audio" && onStage.has(item.identity))) this.addAudioSource(item.key, new MediaStream([item.track.mediaStreamTrack])); for (const [key, source] of this.sources) if (key !== "local" && !remoteTracks.some((item) => item.key === key && item.track.kind === "audio" && onStage.has(item.identity))) { source.disconnect(); this.sources.delete(key); } }
  private addAudioSource(key: string, stream: MediaStream) { if (this.sources.has(key)) return; const source = this.audioContext.createMediaStreamSource(stream); source.connect(this.destination); this.sources.set(key, source); }
  private render(now: number) { const context = this.canvas.getContext("2d"); if (!context) return; const width = this.canvas.width; const height = this.canvas.height; context.fillStyle = "#101114"; context.fillRect(0, 0, width, height); const videos: { element: HTMLVideoElement; label: string }[] = []; if (this.localVideo.readyState >= HTMLMediaElement.HAVE_CURRENT_DATA && this.localVideo.videoWidth > 0) videos.push({ element: this.localVideo, label: "Host" }); for (const item of this.remoteTracks.filter((item) => item.track.kind === "video" && this.onStage.has(item.identity))) { const element = document.querySelector<HTMLVideoElement>(`video[data-fgl-remote="true"][data-fgl-identity="${CSS.escape(item.identity)}"]`); if (element && element.readyState >= HTMLMediaElement.HAVE_CURRENT_DATA && element.videoWidth > 0) videos.push({ element, label: item.name }); } const columns = videos.length > 1 ? 2 : 1; const rows = Math.max(1, Math.ceil(videos.length / columns)); const tileWidth = width / columns; const tileHeight = height / rows; videos.forEach(({ element, label }, index) => { const x = (index % columns) * tileWidth; const y = Math.floor(index / columns) * tileHeight; const scale = Math.max(tileWidth / element.videoWidth, tileHeight / element.videoHeight); const sourceWidth = tileWidth / scale; const sourceHeight = tileHeight / scale; const sx = (element.videoWidth - sourceWidth) / 2; const sy = (element.videoHeight - sourceHeight) / 2; context.drawImage(element, sx, sy, sourceWidth, sourceHeight, x, y, tileWidth, tileHeight); context.fillStyle = "#0009"; context.fillRect(x + 16, y + tileHeight - 48, context.measureText(label).width + 28, 30); context.fillStyle = "#fff"; context.font = "20px Arial"; context.fillText(label, x + 28, y + tileHeight - 27); }); if (!videos.length) { context.fillStyle = "#a1a1aa"; context.font = "32px Arial"; context.fillText("Waiting for live video…", 80, 100); } this.frames += 1; if (now - this.lastFpsAt >= 1000) { this.fps = this.frames; this.frames = 0; this.lastFpsAt = now; this.reportFps(this.fps); } this.frame = requestAnimationFrame(this.render); }
  stopRendering() { cancelAnimationFrame(this.frame); for (const source of this.sources.values()) source.disconnect(); this.sources.clear(); void this.audioContext.close(); }
}
