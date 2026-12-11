// Deletes a file's bytes from storage and its metadata row.
// Owners may delete their own files; staff (manage_uploads) may delete any.
// A file that belongs to a PUBLISHED upload/library entry cannot be deleted directly:
// delete or remove the entry first (that schedules the file for deletion too).
//   POST { file_id }  ->  { ok: true }
import { admin, fail, getUser, json, permsOf, preflight, storageDelete, readJson } from "../_shared/lib.ts";

Deno.serve(async (req) => {
  if (req.method === "OPTIONS") return preflight();
  if (req.method !== "POST") return fail(405, "POST only");
  try {
    const user = await getUser(req);
    if (!user) return fail(401, "sign in required");
    const body = await readJson(req);
    const fileId = String(body?.file_id ?? "");
    if (!/^[0-9a-f-]{36}$/.test(fileId)) return fail(400, "bad file_id");

    const { data: f } = await admin.from("file_objects").select("id, owner_id, object_key").eq("id", fileId).maybeSingle();
    if (!f) return json({ ok: true }); // already gone
    const staff = (await permsOf(user.id)).staff;
    if (f.owner_id !== user.id && !staff) return fail(403, "you can only delete your own files");

    const filter = `file_id.eq.${fileId},thumbnail_id.eq.${fileId}`;
    const [u, l] = await Promise.all([
      admin.from("uploads").select("id").or(filter).eq("status", "published").limit(1),
      admin.from("library_instances").select("id").or(filter).eq("status", "published").limit(1),
    ]);
    if ((u.data?.length ?? 0) > 0 || (l.data?.length ?? 0) > 0) {
      return fail(409, "this file belongs to a published entry; delete or remove the entry first");
    }

    await storageDelete(f.object_key as string);
    const { error } = await admin.from("file_objects").delete().eq("id", fileId);
    if (error) throw error;
    return json({ ok: true });
  } catch (e) {
    console.error("file-delete", e);
    return fail(500, "could not delete the file; it will be retried automatically");
  }
});
