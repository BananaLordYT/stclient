// Returns a short-lived presigned download URL for a PUBLISHED entry's file, and counts the download.
// Anyone may download published files (offline accounts included). Owners and staff may also fetch
// their own unpublished/removed entries.
//   POST { upload_id | library_id, thumbnail?: true }  ->  { url, filename, size, sha256, expires_in }
import { admin, DOWNLOAD_URL_TTL, fail, getUser, json, permsOf, preflight, r2Presign, readJson } from "../_shared/lib.ts";

const UUID = /^[0-9a-f-]{36}$/;

Deno.serve(async (req) => {
  if (req.method === "OPTIONS") return preflight();
  if (req.method !== "POST") return fail(405, "POST only");
  try {
    const body = await readJson(req);
    if (!body) return fail(400, "bad request");
    const uploadId = body.upload_id ? String(body.upload_id) : null;
    const libraryId = body.library_id ? String(body.library_id) : null;
    const thumb = body.thumbnail === true;
    const id = uploadId ?? libraryId;
    if (!id || !UUID.test(id)) return fail(400, "upload_id or library_id required");

    const table = uploadId ? "uploads" : "library_instances";
    const { data: entry } = await admin.from(table).select("id, status, creator_id, file_id, thumbnail_id").eq("id", id).maybeSingle();
    if (!entry) return fail(404, "not found");

    const user = await getUser(req); // optional
    const isOwner = !!user && user.id === entry.creator_id;
    const staff = user ? (await permsOf(user.id)).staff : false;
    if (entry.status !== "published" && !isOwner && !staff) return fail(404, "not found");

    const fileId = thumb ? entry.thumbnail_id : entry.file_id;
    if (!fileId) return fail(404, thumb ? "this entry has no thumbnail" : "this entry has no file in R2");

    const { data: f } = await admin.from("file_objects").select("object_key, filename, size, sha256, status").eq("id", fileId).maybeSingle();
    if (!f || f.status !== "ready") return fail(404, "the file is not available");

    const safeName = String(f.filename).replace(/"/g, "");
    const url = await r2Presign("GET", f.object_key as string, DOWNLOAD_URL_TTL, {
      "response-content-disposition": `attachment; filename="${safeName}"`,
    });

    if (!thumb && !isOwner) {
      // counted server-side so the number cannot be faked from the client
      await admin.rpc(uploadId ? "increment_download" : "increment_library_download", uploadId ? { upload: id } : { lib: id });
    }
    return json({ url, filename: f.filename, size: f.size, sha256: f.sha256, expires_in: DOWNLOAD_URL_TTL });
  } catch (e) {
    console.error("file-url", e);
    return fail(500, "storage is temporarily unavailable; try again later");
  }
});
