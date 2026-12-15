import { randomToken } from "./auth";
export type Role = "guest" | "participant";
export type Layout = "grid" | "speaker" | "screen";
export type User = { id: string; name: string; role: Role; approved: boolean; onStage: boolean; joinedAt: number; muted: boolean };
export type JoinRequest = { id: string; name: string; status: "pending" | "approved" | "rejected"; role?: Role; createdAt: number };
export type Studio = { id: string; invite: string; requests: JoinRequest[]; users: User[]; layout: Layout; recording: boolean; ended: boolean; listeners: Set<(event: string) => void> };
const globalState = globalThis as typeof globalThis & { __fgStudio?: Studio };
export const studio: Studio = globalState.__fgStudio ?? (globalState.__fgStudio = { id: "main", invite: randomToken(), requests: [], users: [], layout: "grid", recording: false, ended: false, listeners: new Set() });
export function publicState() { return { invite: studio.invite, requests: studio.requests, users: studio.users, layout: studio.layout, recording: studio.recording, ended: studio.ended }; }
export function notify() { const payload = JSON.stringify(publicState()); studio.listeners.forEach((fn) => fn(payload)); }
export function findRequest(id: string) { return studio.requests.find((r) => r.id === id); }
