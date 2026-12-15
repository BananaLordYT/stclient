// CurseForge for every STClient player, without shipping the API key in the launcher.
// The key lives only here, as the secret CURSEFORGE_API_KEY:
//   supabase secrets set CURSEFORGE_API_KEY=<organization key>
//
// The launcher calls  GET /functions/v1/cf-proxy/v1/<path>?<query>  with the publishable key,
// exactly like https://api.curseforge.com/v1/<path>. Only the read-only Minecraft endpoints
// STClient uses are passed through; everything else is refused.

const CF = "https://api.curseforge.com";
const MINECRAFT = "432";
const ALLOWED: RegExp[] = [
  /^\/v1\/mods\/search$/,
  /^\/v1\/categories$/,
  /^\/v1\/mods\/\d{1,10}$/,
  /^\/v1\/mods\/\d{1,10}\/files$/,
  /^\/v1\/mods\/\d{1,10}\/files\/\d{1,12}$/,
  /^\/v1\/mods\/\d{1,10}\/files\/\d{1,12}\/download-url$/,
];
const CORS = { "Access-Control-Allow-Origin": "*", "Access-Control-Allow-Headers": "authorization, apikey, content-type" };
const fail = (status: number, error: string) =>
  new Response(JSON.stringify({ error }), { status, headers: { ...CORS, "Content-Type": "application/json" } });

Deno.serve(async (req) => {
  if (req.method === "OPTIONS") return new Response(null, { status: 204, headers: CORS });
  if (req.method !== "GET") return fail(405, "GET only");
  const key = Deno.env.get("CURSEFORGE_API_KEY");
  if (!key) return fail(503, "CurseForge is not set up on the STClient server yet");

  const url = new URL(req.url);
  const at = url.pathname.indexOf("/cf-proxy");
  const path = at < 0 ? "" : url.pathname.slice(at + "/cf-proxy".length);
  if (!ALLOWED.some((r) => r.test(path))) return fail(404, "not available through STClient");
  // searches and category lists stay on Minecraft
  if ((path === "/v1/mods/search" || path === "/v1/categories") && url.searchParams.get("gameId") !== MINECRAFT) {
    return fail(400, "only Minecraft is available");
  }
  if (url.search.length > 2000) return fail(414, "query too long");

  const upstream = await fetch(`${CF}${path}${url.search}`, { headers: { "x-api-key": key, Accept: "application/json" } });
  const body = await upstream.arrayBuffer();
  return new Response(body, {
    status: upstream.status,
    headers: { ...CORS, "Content-Type": "application/json", "Cache-Control": "public, max-age=120" },
  });
});
