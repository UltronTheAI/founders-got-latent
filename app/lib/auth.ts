import { cookies } from "next/headers";
import { createHmac, randomBytes, timingSafeEqual } from "node:crypto";
const secret = () => process.env.SESSION_SECRET || "development-only-session-secret";
const sign = (value: string) => createHmac("sha256", secret()).update(value).digest("base64url");
export function makeSession(role: "admin" | "guest", id: string, ttl = 60 * 60 * 12) { const body = `${role}.${id}.${Date.now() + ttl * 1000}`; return `${body}.${sign(body)}`; }
export function verifySession(value: string | undefined) { if (!value) return null; const parts = value.split("."); if (parts.length !== 4) return null; const body = parts.slice(0, 3).join("."); const expected = sign(body); if (parts[3].length !== expected.length || !timingSafeEqual(Buffer.from(parts[3]), Buffer.from(expected))) return null; if (Number(parts[2]) < Date.now()) return null; return { role: parts[0] as "admin" | "guest", id: parts[1] }; }
export async function isAdminSession() { return verifySession((await cookies()).get("fg_admin")?.value)?.role === "admin"; }
export function randomToken() { return randomBytes(24).toString("base64url"); }
