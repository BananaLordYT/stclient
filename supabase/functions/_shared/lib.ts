// Shared helpers for the STClient storage Edge Functions.
// Storage is Backblaze B2 (S3-compatible API), private bucket "stclient-files" in EU Central.
// B2 credentials live ONLY in Supabase secrets (B2_KEY_ID, B2_APPLICATION_KEY); the launcher never sees them.
import { createClient } from "npm:@supabase/supabase-js@2";
import { AwsClient } from "npm:aws4fetch@^1.0.18";

export const MB = 1024 * 1024;
export const MAX_BYTES = 50 * MB; // hard limit for every file
export const IMG_MAX = 5 * MB; // thumbnails and screenshots
export const USER_QUOTA = 500 * MB; // verified bytes per non-staff user
export const MAX_PENDING = 5; // concurrent unfinished uploads per user
export const UPLOAD_URL_TTL = 900; // seconds
export const DOWNLOAD_URL_TTL = 300;

// ---------------------------------------------------------------- rules
export interface Rule {
  exts: string[];
  max: number;
  kind: "zip" | "image" | "any";
  check?: (names: string[]) => string | null; // extra content check for archives
}
const has = (names: string[], re: RegExp) => names.some((n) => re.test(n));

// Library "overrides" ZIPs may only touch these top-level entries (the launcher enforces the same list).
export const OVERRIDE_ROOTS = ["config", "resourcepacks", "shaderpacks", "options.txt"];
// Complete instance parts may contain anything except launcher-managed data (the launcher enforces the same list).
export const INSTANCE_DENY_ROOTS = ["versions", "libraries", "assets", "natives", "logs", "crash-reports", ".fabric", ".mixin.out", "instance.json"];

export const RULES: Record<string, Rule> = {
  mod: {
    exts: [".jar"], max: MAX_BYTES, kind: "zip",
    check: (n) =>
      has(n, /^(fabric\.mod\.json|quilt\.mod\.json|mcmod\.info|META-INF\/(neoforge\.)?mods\.toml)$/)
        ? null : "this JAR has no Fabric, Quilt, Forge or NeoForge mod metadata",
  },
  modpack: {
    exts: [".zip", ".mrpack"], max: MAX_BYTES, kind: "zip",
    check: (n) =>
      has(n, /^(modrinth\.index\.json|manifest\.json)$/) || has(n, /^overrides\//)
        ? null : "this does not look like a modpack (no modrinth.index.json, manifest.json or overrides/)",
  },
  resourcepack: {
    exts: [".zip"], max: MAX_BYTES, kind: "zip",
    check: (n) => (n.includes("pack.mcmeta") ? null : "pack.mcmeta must be at the top level of the ZIP"),
  },
  shader: {
    exts: [".zip"], max: MAX_BYTES, kind: "zip",
    check: (n) => (has(n, /^shaders\//) ? null : "a shader pack needs a top-level shaders/ folder"),
  },
  // A complete Library instance is uploaded as one or more independent ZIP parts (each <= 50 MB).
  instance: {
    exts: [".zip"], max: MAX_BYTES, kind: "zip",
    check: (n) => {
      for (const name of n) {
        const root = name.split("/")[0].toLowerCase();
        if (INSTANCE_DENY_ROOTS.includes(root)) return `"${name}" is launcher data, not instance content`;
        if (/\.(exe|dll|so|dylib|sh|bat|cmd|ps1|vbs|msi|scr|com)$/i.test(name)) return `"${name}" is an executable file and is not allowed`;
      }
      return null;
    },
  },
  library: {
    exts: [".zip"], max: MAX_BYTES, kind: "zip",
    check: (n) => {
      for (const name of n) {
        const root = name.split("/")[0];
        if (!OVERRIDE_ROOTS.includes(root)) return `"${name}" is outside the allowed folders (${OVERRIDE_ROOTS.join(", ")})`;
      }
      return null;
    },
  },
  thumbnail: { exts: [".png", ".jpg", ".jpeg", ".webp"], max: IMG_MAX, kind: "image" },
  banner: { exts: [".png", ".jpg", ".jpeg", ".webp"], max: IMG_MAX, kind: "image" },
  avatar: { exts: [".png", ".jpg", ".jpeg", ".webp"], max: 2 * MB, kind: "image" },
  screenshot: { exts: [".png", ".jpg", ".jpeg", ".webp"], max: IMG_MAX, kind: "image" },
  // Chat attachments (every STClient account): pictures and ordinary files, never programs.
  chat_image: { exts: [".png", ".jpg", ".jpeg", ".webp"], max: MAX_BYTES, kind: "image" },
  chat_file: {
    exts: [".zip", ".jar", ".mrpack", ".txt", ".log", ".json", ".toml", ".cfg", ".properties", ".pdf", ".gif", ".mp4", ".webm", ".mp3", ".ogg", ".wav", ".nbt", ".schem", ".schematic", ".litematic", ".mcworld", ".md", ".csv", ".png", ".jpg", ".jpeg", ".webp"],
    max: MAX_BYTES, kind: "any",
  },
};

// ---------------------------------------------------------------- http helpers
const CORS = {
  "Access-Control-Allow-Origin": "*",
  "Access-Control-Allow-Headers": "authorization, apikey, content-type, x-cleanup-secret",
  "Access-Control-Allow-Methods": "POST, OPTIONS",
};
export const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json", ...CORS } });
export const preflight = () => new Response(null, { status: 204, headers: CORS });
export const fail = (status: number, error: string) => json({ error }, status);

export async function readJson(req: Request): Promise<Record<string, unknown> | null> {
  try {
    const v = await req.json();
    return v && typeof v === "object" ? (v as Record<string, unknown>) : null;
  } catch {
    return null;
  }
}

// ---------------------------------------------------------------- supabase
function need(name: string): string {
  const v = Deno.env.get(name);
  if (!v) throw new Error(`${name} is not configured`);
  return v;
}
export const admin = createClient(need("SUPABASE_URL"), need("SUPABASE_SERVICE_ROLE_KEY"), {
  auth: { persistSession: false },
});

/** Verified user from the Bearer token, or null. The token is checked by Supabase Auth, not trusted. */
export async function getUser(req: Request) {
  const token = (req.headers.get("Authorization") ?? "").replace(/^Bearer\s+/i, "");
  if (!token) return null;
  const { data, error } = await admin.auth.getUser(token);
  return error || !data.user ? null : data.user;
}

export async function permsOf(uid: string) {
  const { data: p } = await admin.from("profiles").select("is_creator, role:roles(permissions)").eq("id", uid).maybeSingle();
  const role = Array.isArray(p?.role) ? p?.role[0] : p?.role;
  const perms = ((role as { permissions?: Record<string, boolean> } | null)?.permissions ?? {}) as Record<string, boolean>;
  const { data: b } = await admin.from("bans").select("until").eq("user_id", uid).maybeSingle();
  const banned = !!b && (b.until === null || new Date(b.until as string) > new Date());
  // device bans are part of is_banned() in the database
  const { data: isb } = await admin.rpc("is_banned", { uid });
  return {
    isCreator: !!p?.is_creator,
    staff: perms.admin === true || perms.manage_uploads === true,
    banned: banned || isb === true,
    admin: perms.admin === true || perms.owner === true,
  };
}

// ---------------------------------------------------------------- names
export function sanitizeName(n: string): string {
  const base = (n.split(/[\\/]/).pop() ?? "").replace(/[^A-Za-z0-9._ -]/g, "_").replace(/^\.+/, "");
  return base.slice(0, 100);
}
export const extOf = (n: string) => (n.lastIndexOf(".") < 0 ? "" : n.slice(n.lastIndexOf(".")).toLowerCase());
export const mbText = (n: number) => `${(n / MB).toFixed(1)} MB`;

// ---------------------------------------------------------------- Backblaze B2 (S3 API)
let _aws: AwsClient | null = null;
const region = () => Deno.env.get("B2_REGION") ?? "eu-central-003";
function aws(): AwsClient {
  if (!_aws) {
    _aws = new AwsClient({
      accessKeyId: need("B2_KEY_ID"),
      secretAccessKey: need("B2_APPLICATION_KEY"),
      service: "s3",
      region: region(),
    });
  }
  return _aws;
}
const bucket = () => Deno.env.get("B2_BUCKET") ?? "stclient-files";
const endpoint = () => Deno.env.get("B2_ENDPOINT") ?? `https://s3.${region()}.backblazeb2.com`;
const encKey = (key: string) => key.split("/").map(encodeURIComponent).join("/");
const objectUrl = (key: string) => `${endpoint()}/${bucket()}/${encKey(key)}`;  // path-style

/** Time-limited URL the launcher can use without any credentials. */
export async function storagePresign(method: "GET" | "PUT", key: string, expires: number, query: Record<string, string> = {}) {
  const url = new URL(objectUrl(key));
  url.searchParams.set("X-Amz-Expires", String(expires));
  for (const [k, v] of Object.entries(query)) url.searchParams.set(k, v);
  const signed = await aws().sign(new Request(url, { method }), { aws: { signQuery: true } });
  return signed.url;
}
/** Object size in bytes, or null when it does not exist. */
export async function storageHead(key: string): Promise<number | null> {
  const r = await aws().fetch(objectUrl(key), { method: "HEAD" });
  if (r.status === 404) return null;
  if (!r.ok) throw new Error(`storage HEAD failed (${r.status})`);
  return Number(r.headers.get("content-length") ?? 0);
}
export async function storageGet(key: string): Promise<Uint8Array> {
  const r = await aws().fetch(objectUrl(key));
  if (!r.ok) throw new Error(`storage GET failed (${r.status})`);
  return new Uint8Array(await r.arrayBuffer());
}
export async function storageCopy(from: string, to: string) {
  const r = await aws().fetch(objectUrl(to), { method: "PUT", headers: { "x-amz-copy-source": `/${bucket()}/${encKey(from)}` } });
  if (!r.ok) throw new Error(`storage copy failed (${r.status})`);
}
export async function storageDelete(key: string) {
  const r = await aws().fetch(objectUrl(key), { method: "DELETE" });
  if (!r.ok && r.status !== 404) throw new Error(`storage delete failed (${r.status})`);
}

// ---------------------------------------------------------------- content inspection
export async function sha256Hex(buf: Uint8Array): Promise<string> {
  const d = new Uint8Array(await crypto.subtle.digest("SHA-256", buf));
  return Array.from(d, (b) => b.toString(16).padStart(2, "0")).join("");
}

export function looksLike(kind: "zip" | "image" | "any", b: Uint8Array): boolean {
  if (kind === "any") {
    // no Windows/Linux/macOS programs disguised as something else
    const mz = b[0] === 0x4d && b[1] === 0x5a;
    const elf = b[0] === 0x7f && b[1] === 0x45 && b[2] === 0x4c && b[3] === 0x46;
    const macho = (b[0] === 0xcf || b[0] === 0xce) && b[1] === 0xfa && b[2] === 0xed && b[3] === 0xfe;
    return b.length > 0 && !mz && !elf && !macho;
  }
  if (kind === "zip") return b.length > 4 && b[0] === 0x50 && b[1] === 0x4b && b[2] === 0x03 && b[3] === 0x04;
  const png = b[0] === 0x89 && b[1] === 0x50 && b[2] === 0x4e && b[3] === 0x47;
  const jpg = b[0] === 0xff && b[1] === 0xd8 && b[2] === 0xff;
  const webp = b.length > 12 && String.fromCharCode(...b.subarray(0, 4)) === "RIFF" && String.fromCharCode(...b.subarray(8, 12)) === "WEBP";
  return png || jpg || webp;
}

/** Reads the ZIP central directory. Returns entry names, or an error message. */
export function inspectZip(buf: Uint8Array): { names: string[] } | string {
  if (buf.length < 22) return "the file is too small to be a ZIP/JAR";
  const dv = new DataView(buf.buffer, buf.byteOffset, buf.byteLength);
  let eocd = -1;
  for (let i = buf.length - 22; i >= Math.max(0, buf.length - 22 - 65535); i--) {
    if (dv.getUint32(i, true) === 0x06054b50) { eocd = i; break; }
  }
  if (eocd < 0) return "not a valid ZIP/JAR (no central directory; the file may be truncated)";
  const entries = dv.getUint16(eocd + 10, true);
  const cdSize = dv.getUint32(eocd + 12, true);
  const cdOff = dv.getUint32(eocd + 16, true);
  if (entries === 0) return "the archive is empty";
  if (entries === 0xffff || cdOff === 0xffffffff) return "ZIP64 archives are not supported";
  if (entries > 20000) return "the archive has too many entries";
  if (cdOff + cdSize > eocd) return "the ZIP directory is corrupted";
  const names: string[] = [];
  const dec = new TextDecoder();
  let p = cdOff;
  let total = 0;
  for (let n = 0; n < entries; n++) {
    if (p + 46 > buf.length || dv.getUint32(p, true) !== 0x02014b50) return "the ZIP directory is corrupted";
    total += dv.getUint32(p + 24, true);
    const nl = dv.getUint16(p + 28, true), el = dv.getUint16(p + 30, true), cl = dv.getUint16(p + 32, true);
    const name = dec.decode(buf.subarray(p + 46, p + 46 + nl));
    if (/(^|[\\/])\.\.([\\/]|$)/.test(name) || name.startsWith("/") || name.includes("\\")) {
      return `unsafe path in archive: ${name.slice(0, 60)}`;
    }
    names.push(name);
    p += 46 + nl + el + cl;
  }
  if (total > 1024 * MB) return "the archive expands to more than 1 GB";
  return { names };
}

// ---------------------------------------------------------------- devices
/** Caller IP as seen by the Supabase edge (not forgeable by the client). */
export function clientIp(req: Request): string | null {
  const f = req.headers.get("x-forwarded-for") ?? "";
  const ip = f.split(",")[0].trim() || req.headers.get("cf-connecting-ip") || req.headers.get("x-real-ip") || "";
  return /^[0-9a-fA-F.:]{3,45}$/.test(ip) ? ip : null;
}
export const DEVICE_RE = /^[0-9a-f]{64}$/;
