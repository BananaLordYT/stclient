// Scheduled housekeeping (every ~30 minutes). Deletes from storage, then from Supabase:
// abandoned uploads, rejected rows, files of deleted/removed entries, and verified files
// that never got linked to an entry. If storage fails for a file, its row is kept and retried next run.
// Protected by a shared secret header, not by user auth.
//   POST (header x-cleanup-secret)  ->  { purged, failed }
import { admin, fail, json, preflight, storageDelete } from "../_shared/lib.ts";

Deno.serve(async (req) => {
  if (req.method === "OPTIONS") return preflight();
  const secret = Deno.env.get("CLEANUP_SECRET");
  if (!secret || req.headers.get("x-cleanup-secret") !== secret) return fail(401, "unauthorized");
  try {
    const { data, error } = await admin.rpc("purge_candidates");
    if (error) throw error;
    let purged = 0;
    const failed: string[] = [];
    for (const row of (data ?? []) as { id: string; object_key: string }[]) {
      try {
        await storageDelete(row.object_key);
        const { error: derr } = await admin.from("file_objects").delete().eq("id", row.id);
        if (derr) throw derr;
        purged++;
      } catch (e) {
        console.error("purge failed", row.id, e);
        failed.push(row.id);
      }
    }
    return json({ purged, failed });
  } catch (e) {
    console.error("file-cleanup", e);
    return fail(500, "cleanup failed");
  }
});
