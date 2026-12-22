// Creates an STClient account from a username and password only (no email).
// Supabase Auth needs an email-shaped login, so the account gets a private, non-deliverable
// address derived from the username. Passwords are hashed by Supabase Auth (bcrypt); this
// function never stores or logs them.
//   POST { username, password, device_hash }  ->  { ok: true, login: "<derived email>" }
// Deploy: supabase functions deploy account-register --no-verify-jwt
import { admin, clientIp, DEVICE_RE, fail, json, preflight, readJson } from "../_shared/lib.ts";

const USERNAME = /^[A-Za-z0-9_]{3,32}$/;
export const loginEmail = (u: string) => `${u.toLowerCase()}@users.stclient.invalid`;
const MAX_PER_IP_PER_DAY = 3;

Deno.serve(async (req) => {
  if (req.method === "OPTIONS") return preflight();
  if (req.method !== "POST") return fail(405, "POST only");
  try {
    const body = await readJson(req);
    const username = String(body?.username ?? "").trim();
    const password = String(body?.password ?? "");
    const device = String(body?.device_hash ?? "").toLowerCase();
    if (!USERNAME.test(username)) return fail(400, "usernames are 3-32 letters, numbers or _");
    if (password.length < 8) return fail(400, "the password must be at least 8 characters");
    if (password.length > 72) return fail(400, "the password must be at most 72 characters");
    if (!DEVICE_RE.test(device)) return fail(400, "missing device id; update STClient");

    const { data: open } = await admin.from("system_settings").select("value").eq("key", "registration_open").maybeSingle();
    if (open && open.value === false) return fail(403, "registration is closed right now");

    const ip = clientIp(req);
    const { data: banned } = await admin.rpc("device_banned", { hash: device, addr: ip });
    if (banned === true) return fail(403, "this device cannot create accounts");

    if (ip) {
      const since = new Date(Date.now() - 86400_000).toISOString();
      const { count } = await admin.from("user_devices").select("user_id", { count: "exact", head: true })
        .eq("last_ip", ip).gte("first_seen", since);
      if ((count ?? 0) >= MAX_PER_IP_PER_DAY) return fail(429, "too many new accounts from your network today; try tomorrow");
    }

    const { data: taken } = await admin.from("profiles").select("id").ilike("username", username).maybeSingle();
    if (taken) return fail(409, "that username is taken");

    const { data, error } = await admin.auth.admin.createUser({
      email: loginEmail(username),
      password,
      email_confirm: true,
      user_metadata: { username },
    });
    if (error || !data.user) {
      const msg = /already/i.test(error?.message ?? "") ? "that username is taken" : "could not create the account";
      return fail(error && /already/i.test(error.message) ? 409 : 500, msg);
    }
    const uid = data.user.id;
    // the signup trigger may have altered the name if it raced with another signup; enforce the requested one
    const { data: prof } = await admin.from("profiles").select("username").eq("id", uid).maybeSingle();
    if (!prof || prof.username.toLowerCase() !== username.toLowerCase()) {
      await admin.auth.admin.deleteUser(uid);
      return fail(409, "that username is taken");
    }
    await admin.from("profiles").update({ account_kind: "password" }).eq("id", uid);
    await admin.from("user_devices").insert({ user_id: uid, device_hash: device, last_ip: ip });
    await admin.from("moderation_logs").insert({
      actor_id: uid, actor_name: prof.username, action: "registered", target: uid, subject_id: uid,
      subject_name: prof.username, summary: `${prof.username} created an STClient account`,
    });
    return json({ ok: true, login: loginEmail(username) });
  } catch (e) {
    console.error("account-register", e);
    return fail(500, "registration is temporarily unavailable; try again later");
  }
});
