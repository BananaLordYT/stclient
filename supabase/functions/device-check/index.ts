// Called by the launcher right after every sign-in and periodically while signed in.
// Records the device hash and the caller's IP (seen by the server, not sent by the client),
// links IP-banned networks to the device, and reports ban / kick state.
//   POST { device_hash }  (Authorization: Bearer <user token>)  ->  { banned, kicked_at }
// Deploy: supabase functions deploy device-check --no-verify-jwt   (auth is verified inside)
import { admin, clientIp, DEVICE_RE, fail, getUser, json, preflight, readJson } from "../_shared/lib.ts";

Deno.serve(async (req) => {
  if (req.method === "OPTIONS") return preflight();
  if (req.method !== "POST") return fail(405, "POST only");
  try {
    const user = await getUser(req);
    if (!user) return fail(401, "sign in required");
    const body = await readJson(req);
    const device = String(body?.device_hash ?? "").toLowerCase();
    if (!DEVICE_RE.test(device)) return fail(400, "missing device id; update STClient");
    const ip = clientIp(req);

    const { error } = await admin.from("user_devices").upsert(
      { user_id: user.id, device_hash: device, last_ip: ip, last_seen: new Date().toISOString() },
      { onConflict: "user_id,device_hash" },
    );
    if (error) throw error;

    // A banned network also bans the device that shows up on it (so the ban follows the device).
    const { data: hit } = await admin.rpc("device_banned", { hash: device, addr: ip });
    if (hit === true) {
      const { data: known } = await admin.from("device_bans").select("id").eq("device_hash", device).limit(1);
      if (!known || known.length === 0) {
        await admin.from("device_bans").insert({ device_hash: device, ip, reason: "seen on a banned device/network" });
      }
    }
    const [{ data: banned }, { data: prof }] = await Promise.all([
      admin.rpc("is_banned", { uid: user.id }),
      admin.from("profiles").select("kicked_at").eq("id", user.id).maybeSingle(),
    ]);
    return json({ banned: banned === true, kicked_at: prof?.kicked_at ?? null });
  } catch (e) {
    console.error("device-check", e);
    return fail(500, "could not check this device");
  }
});
