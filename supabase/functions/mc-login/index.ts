// Verifies a Minecraft access token with Mojang, then hands back a one-time token
// the launcher exchanges for a normal Supabase session. No passwords anywhere.
//
// Deploy:  supabase functions deploy mc-login --no-verify-jwt
// (SUPABASE_URL and SUPABASE_SERVICE_ROLE_KEY are provided automatically.)
import { createClient } from "npm:@supabase/supabase-js@2";

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });

Deno.serve(async (req) => {
  if (req.method !== "POST") return json({ error: "POST only" }, 405);

  let mcToken: string | undefined;
  try {
    ({ mc_token: mcToken } = await req.json());
  } catch {
    return json({ error: "bad request" }, 400);
  }
  if (!mcToken) return json({ error: "mc_token required" }, 400);

  // Proof of ownership: only the real account holder has a token Mojang accepts.
  const pr = await fetch("https://api.minecraftservices.com/minecraft/profile", {
    headers: { Authorization: `Bearer ${mcToken}` },
  });
  if (!pr.ok) return json({ error: "Minecraft token rejected" }, 401);
  const prof = (await pr.json()) as { id?: string; name?: string };
  if (!prof.id || !prof.name) return json({ error: "no Minecraft profile" }, 401);

  const admin = createClient(Deno.env.get("SUPABASE_URL")!, Deno.env.get("SUPABASE_SERVICE_ROLE_KEY")!, {
    auth: { persistSession: false },
  });
  const email = `${prof.id}@mc.stclient.invalid`;

  const { data: existing } = await admin.from("profiles").select("id").eq("mc_uuid", prof.id).maybeSingle();
  let userId = existing?.id as string | undefined;
  if (!userId) {
    const { data, error } = await admin.auth.admin.createUser({
      email,
      email_confirm: true,
      user_metadata: { username: prof.name },
    });
    if (error || !data.user) return json({ error: error?.message ?? "could not create user" }, 500);
    userId = data.user.id;
  }
  // Keep the current Minecraft name fresh (names can change).
  await admin.from("profiles").update({ mc_uuid: prof.id, mc_name: prof.name }).eq("id", userId);

  // Bootstrap admins, matched on the Mojang-verified name.
  const { data: boot } = await admin.from("bootstrap_admins").select("mc_name").eq("mc_name", prof.name.toLowerCase()).maybeSingle();
  if (boot) {
    const { data: role } = await admin.from("roles").select("id").eq("name", "Admin").single();
    if (role) await admin.from("profiles").update({ role_id: role.id, is_creator: true }).eq("id", userId);
  }

  const { data: link, error: linkErr } = await admin.auth.admin.generateLink({ type: "magiclink", email });
  if (linkErr || !link) return json({ error: linkErr?.message ?? "could not create session" }, 500);
  return json({ token_hash: link.properties.hashed_token });
});
