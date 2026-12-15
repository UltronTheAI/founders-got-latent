import JoinClient from "../../ui/join-client";
export default async function JoinPage({ params }: { params: Promise<{ token: string }> }) { const { token } = await params; return <JoinClient invite={token} />; }
