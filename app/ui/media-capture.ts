"use client";

export type MediaCaptureResult = { stream: MediaStream; cameraError?: unknown; microphoneError?: unknown; cameras: number; microphones: number };

export function describeMediaError(error: unknown, kind: "camera" | "microphone") {
  const name = error instanceof DOMException ? error.name : "UnknownError";
  const device = kind === "camera" ? "camera" : "microphone";
  if (name === "NotAllowedError" || name === "SecurityError") return `${device} permission was denied. Allow it in the browser address bar.`;
  if (name === "NotFoundError") return `No ${device} device was found.`;
  if (name === "NotReadableError") return `The ${device} is busy or unavailable to the browser.`;
  if (name === "OverconstrainedError") return `The selected ${device} constraints are not supported.`;
  if (name === "AbortError") return `${device} acquisition was interrupted. Try again.`;
  return `${device} could not be acquired${error instanceof Error ? `: ${error.message}` : "."}`;
}

export async function acquireMediaStream(): Promise<MediaCaptureResult> {
  if (!window.isSecureContext || !navigator.mediaDevices?.getUserMedia) throw new Error("Camera and microphone require HTTPS or localhost with mediaDevices support.");
  const stream = new MediaStream();
  let cameraError: unknown;
  let microphoneError: unknown;
  try { const camera = await navigator.mediaDevices.getUserMedia({ video: { width: { ideal: 1280 }, height: { ideal: 720 }, frameRate: { ideal: 30, max: 30 } } }); camera.getVideoTracks().forEach((track) => stream.addTrack(track)); } catch (error) { cameraError = error; }
  try { const microphone = await navigator.mediaDevices.getUserMedia({ audio: { echoCancellation: true, noiseSuppression: true, autoGainControl: true } }); microphone.getAudioTracks().forEach((track) => stream.addTrack(track)); } catch (error) { microphoneError = error; }
  const devices = await navigator.mediaDevices.enumerateDevices().catch(() => [] as MediaDeviceInfo[]);
  return { stream, cameraError, microphoneError, cameras: devices.filter((device) => device.kind === "videoinput").length, microphones: devices.filter((device) => device.kind === "audioinput").length };
}
