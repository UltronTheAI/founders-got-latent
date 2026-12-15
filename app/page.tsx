import { redirect } from "next/navigation";
import LoginForm from "./ui/login-form";
import { isAdminSession } from "./lib/auth";

export default async function Home() {
  if (await isAdminSession()) redirect("/studio");
  return <LoginForm />;
}
