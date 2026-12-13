// Step 1 of an upload. Checks who you are, what you may upload and how big it is,
// records the file in Supabase, and returns a short-lived presigned storage URL.
//   POST { purpose, filename, size, sha256 }  ->  { file_id, upload_url, expires_in, max_bytes }
// Deploy: supabase functions deploy upload-init --no-verify-jwt   (auth is verified inside)
import { admin, extOf, fail, getUser, json, MAX_PENDING, mbText, permsOf, preflight, storagePresign, readJson, RULES, sanitizeName, UPLOAD_URL_TTL, USER_QUOTA } from "../_shared/lib.ts";

Deno.serve(async (req) => {
  if (req.method === "OPTIONS") return preflight();
  if (req.method !== "POST") return fail(405, "POST only");
  try {
    const user = await getUser(req);
    if (!user) return fail(401, "sign in to upload");
    const body = await readJson(req);
    if (!body) return fail(400, "bad request");

    const purpose = String(body.purpose ?? "");
    const rule = RULES[purpose];
    if (!rule) return fail(400, `unknown upload type "${purpose}"`);

    const who = await permsOf(user.id);
    if (who.banned) return fail(403, "your account is banned from uploading");
    // Profile pictures/banners: every STClient account. Banners for a Library entry, instance parts and
    // other community files: approved creators and staff only (suspended creators have is_creator = false).
    const personal = purpose === "avatar" || purpose === "chat_image" || purpose === "chat_file" || (purpose === "banner" && body.for_profile === true);
    if (!personal && !who.isCreator && !who.staff) {
      return fail(403, "only approved creators can publish; apply for creator permissions in Library");
    }

    const name = sanitizeName(String(body.filename ?? ""));
    if (!name) return fail(400, "missing file name");
    const ext = extOf(name);
    if (!rule.exts.includes(ext)) return fail(400, `a ${purpose} must be ${rule.exts.join(" or ")} (got "${ext || "no extension"}")`);

    const size = Number(body.size);
    if (!Number.isInteger(size) || size < 1) return fail(400, "invalid file size");
    if (size > rule.max) return fail(413, `file is ${mbText(size)}; the limit for this type is ${mbText(rule.max)}`);

    const sha = String(body.sha256 ?? "").toLowerCase();
    if (!/^[0-9a-f]{64}$/.test(sha)) return fail(400, "sha256 is required (64 hex characters)");

    // quotas
    const { data: rows, error: qerr } = await admin.from("file_objects").select("size, status").eq("owner_id", user.id).in("status", ["ready", "pending"]);
    if (qerr) throw qerr;
    const pending = (rows ?? []).filter((r) => r.status === "pending").length;
    const used = (rows ?? []).reduce((a, r) => a + (r.status === "ready" ? Number(r.size ?? 0) : 0), 0);
    if (pending >= MAX_PENDING) return fail(429, "too many unfinished uploads; wait a few minutes and try again");
    if (!who.staff && used + size > USER_QUOTA) return fail(413, `storage quota reached (${mbText(used)} used of ${mbText(USER_QUOTA)})`);

    const id = crypto.randomUUID();
    const key = `pending/${user.id}/${id}`; // unverified bytes live under pending/ only
    const { error } = await admin.from("file_objects").insert({
      id, owner_id: user.id, purpose, object_key: key, filename: name, declared_size: size, sha256: sha, status: "pending",
    });
    if (error) throw error;

    const url = await storagePresign("PUT", key, UPLOAD_URL_TTL);
    return json({ file_id: id, upload_url: url, expires_in: UPLOAD_URL_TTL, max_bytes: rule.max });
  } catch (e) {
    console.error("upload-init", e);
    return fail(500, "storage is temporarily unavailable; try again later");
  }
});
