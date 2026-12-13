// Returns a short-lived presigned download URL for a file in the private B2 bucket.
// Anyone may download PUBLISHED entries (offline accounts included); owners and staff may also
// fetch their own unpublished/removed entries. Download counts are incremented server-side.
//   POST { upload_id }                          -> the upload's file
//   POST { library_id, part: n }                -> part n of a complete Library instance
//   POST { library_id }                         -> legacy overrides ZIP of a Library entry
//   POST { library_id | upload_id, thumbnail: true } / { library_id, banner: true }
//   POST { profile_id, image: "avatar" | "banner" }
//   POST { version_banner: "1.21" }               -> the admin-chosen banner of a Minecraft version
//   -> { url, filename, size, sha256, expires_in, parts? }
import { admin, DOWNLOAD_URL_TTL, fail, getUser, json, permsOf, preflight, readJson, storagePresign } from "../_shared/lib.ts";

const UUID = /^[0-9a-f-]{36}$/;

async function signed(fileId: string, count?: () => Promise<unknown>) {
  const { data: f } = await admin.from("file_objects").select("object_key, filename, size, sha256, status").eq("id", fileId).maybeSingle();
  if (!f || f.status !== "ready") return fail(404, "the file is not available");
  const safeName = String(f.filename).replace(/"/g, "");
  const url = await storagePresign("GET", f.object_key as string, DOWNLOAD_URL_TTL, {
    "response-content-disposition": `attachment; filename="${safeName}"`,
  });
  if (count) await count();
  return { url, filename: f.filename, size: f.size, sha256: f.sha256, expires_in: DOWNLOAD_URL_TTL };
}

Deno.serve(async (req) => {
  if (req.method === "OPTIONS") return preflight();
  if (req.method !== "POST") return fail(405, "POST only");
  try {
    const body = await readJson(req);
    if (!body) return fail(400, "bad request");

    // ---- version banners: public (shown on instance cards, also for offline accounts)
    if (body.version_banner) {
      const ver = String(body.version_banner);
      if (!/^[0-9]+(\.[0-9]+){1,2}$/.test(ver)) return fail(400, "bad version");
      const { data: v } = await admin.from("version_banners").select("file_id").eq("version", ver).maybeSingle();
      if (!v?.file_id) return fail(404, "no banner for this version");
      const r = await signed(v.file_id as string);
      return r instanceof Response ? r : json(r);
    }

    // ---- profile images: public for every profile
    if (body.profile_id) {
      const pid = String(body.profile_id);
      if (!UUID.test(pid)) return fail(400, "bad profile_id");
      const col = body.image === "banner" ? "banner_id" : "avatar_id";
      const { data: p } = await admin.from("profiles").select(col).eq("id", pid).maybeSingle();
      const fid = (p as Record<string, string | null> | null)?.[col];
      if (!fid) return fail(404, "no image");
      const r = await signed(fid);
      return r instanceof Response ? r : json(r);
    }

    // ---- chat attachments: members of the conversation only
    if (body.message_id) {
      const mid = String(body.message_id);
      if (!UUID.test(mid)) return fail(400, "bad message_id");
      const user = await getUser(req);
      if (!user) return fail(401, "sign in to see attachments");
      const { data: m } = await admin.from("messages").select("conversation_id, file_id").eq("id", mid).maybeSingle();
      if (!m?.file_id) return fail(404, "no attachment");
      const { data: mem } = await admin.from("conversation_members").select("user_id").eq("conversation_id", m.conversation_id).eq("user_id", user.id).maybeSingle();
      if (!mem) return fail(404, "no attachment");
      const { data: hidden } = await admin.from("message_hidden").select("message_id").eq("message_id", mid).eq("user_id", user.id).maybeSingle();
      if (hidden) return fail(404, "no attachment");
      const r = await signed(m.file_id as string);
      return r instanceof Response ? r : json(r);
    }

    const uploadId = body.upload_id ? String(body.upload_id) : null;
    const libraryId = body.library_id ? String(body.library_id) : null;
    const id = uploadId ?? libraryId;
    if (!id || !UUID.test(id)) return fail(400, "upload_id, library_id or profile_id required");

    const table = uploadId ? "uploads" : "library_instances";
    const cols = uploadId ? "id, status, creator_id, file_id, thumbnail_id" : "id, status, creator_id, file_id, thumbnail_id, banner_id, part_ids";
    const { data: entry } = await admin.from(table).select(cols).eq("id", id).maybeSingle();
    if (!entry) return fail(404, "not found");
    const e = entry as Record<string, unknown>;

    const user = await getUser(req); // optional
    const isOwner = !!user && user.id === e.creator_id;
    const staff = user ? (await permsOf(user.id)).staff : false;
    if (e.status !== "published" && !isOwner && !staff) return fail(404, "not found");

    const parts = (e.part_ids as string[] | undefined) ?? [];
    let fileId: string | null = null;
    let countIt = false;
    if (body.thumbnail === true) fileId = e.thumbnail_id as string | null;
    else if (body.banner === true) fileId = (e.banner_id as string | null) ?? null;
    else if (libraryId && typeof body.part === "number") {
      const n = body.part as number;
      if (!Number.isInteger(n) || n < 0 || n >= parts.length) return fail(400, "no such part");
      fileId = parts[n];
      countIt = n === 0; // one download per complete install
    } else {
      fileId = e.file_id as string | null;
      countIt = true;
    }
    if (!fileId) return fail(404, "this entry has no such file");

    const count = countIt && !isOwner
      ? () => admin.rpc(uploadId ? "increment_download" : "increment_library_download", uploadId ? { upload: id } : { lib: id })
      : undefined;
    const r = await signed(fileId, count);
    if (r instanceof Response) return r;
    return json({ ...r, parts: parts.length });
  } catch (e) {
    console.error("file-url", e);
    return fail(500, "storage is temporarily unavailable; try again later");
  }
});
