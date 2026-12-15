import { redirect } from "next/navigation";
import { isAdminSession } from "../lib/auth";
import StudioClient from "../ui/studio-client";
export default async function StudioPage() { if (!(await isAdminSession())) redirect("/"); return <StudioClient isHost />; }
