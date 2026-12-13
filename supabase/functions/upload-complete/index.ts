// Step 2. After the launcher PUT the bytes to storage, the server checks them for real:
// measured size, file signature, ZIP structure and contents, and SHA-256. Only a file that
// passes is moved out of pending/ and marked ready. Failures delete the bytes and say why.
//   POST { file_id }  ->  { file_id, size, sha256, filename }
import { admin, extOf, fail, getUser, inspectZip, json, looksLike, mbText, preflight, storageCopy, storageDelete, storageGet, storageHead, readJson, RULES, sha256Hex } from "../_shared/lib.ts";

type Row = { id: string; owner_id: string; purpose: string; object_key: string; filename: string; declared_size: number; sha256: string; status: string };

async function reject(row: Row, reason: string, status = 422) {
  try { await storageDelete(row.object_key); } catch (e) { console.error("delete after reject", e); }
  await admin.from("file_objects").update({ status: "rejected", reject_reason: reason }).eq("id", row.id);
  return fail(status, reason);
}

Deno.serve(async (req) => {
  if (req.method === "OPTIONS") return preflight();
  if (req.method !== "POST") return fail(405, "POST only");
  try {
    const user = await getUser(req);
    if (!user) return fail(401, "sign in to upload");
    const body = await readJson(req);
    const fileId = String(body?.file_id ?? "");
    if (!/^[0-9a-f-]{36}$/.test(fileId)) return fail(400, "bad file_id");

    const { data } = await admin.from("file_objects").select("id, owner_id, purpose, object_key, filename, declared_size, sha256, status, size").eq("id", fileId).maybeSingle();
    const row = data as (Row & { size: number | null }) | null;
    if (!row || row.owner_id !== user.id) return fail(404, "upload not found");
    if (row.status === "ready") return json({ file_id: row.id, size: row.size, sha256: row.sha256, filename: row.filename }); // idempotent retry
    if (row.status !== "pending") return fail(409, "this upload was rejected; start a new one");

    const rule = RULES[row.purpose];
    const size = await storageHead(row.object_key);
    if (size === null) return fail(409, "no data arrived at storage for this upload; the upload may have been interrupted");
    if (size > rule.max) return await reject(row, `file is ${mbText(size)}; the limit is ${mbText(rule.max)}`, 413);
    if (size !== row.declared_size) return await reject(row, `the uploaded size (${size} bytes) differs from the declared size (${row.declared_size} bytes)`);

    const buf = await storageGet(row.object_key);
    if (!looksLike(rule.kind, buf)) {
      if (rule.kind === "any") return await reject(row, "programs cannot be sent in chat");
      return await reject(row, `the content is not a real ${rule.kind === "zip" ? ".jar/.zip" : "image"} file (${extOf(row.filename)} extension does not match)`);
    }

    if (rule.kind === "zip") {
      const z = inspectZip(buf);
      if (typeof z === "string") return await reject(row, z);
      const why = rule.check?.(z.names) ?? null;
      if (why) return await reject(row, why);
    }

    const actual = await sha256Hex(buf);
    if (actual !== row.sha256) return await reject(row, "the checksum does not match; the upload was corrupted in transit");

    // Verified. Move it to its permanent key and delete the pending copy.
    const finalKey = `files/${row.purpose}/${row.id}/${row.filename}`;
    await storageCopy(row.object_key, finalKey);
    await storageDelete(row.object_key);
    const { error } = await admin.from("file_objects").update({
      status: "ready", object_key: finalKey, size, completed_at: new Date().toISOString(),
    }).eq("id", row.id);
    if (error) throw error;

    return json({ file_id: row.id, size, sha256: actual, filename: row.filename });
  } catch (e) {
    console.error("upload-complete", e);
    return fail(500, "could not verify the upload; try again");
  }
});
