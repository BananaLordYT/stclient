package dev.stclient.social;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import java.io.IOException;
import java.util.HashMap;
import java.util.Map;
import java.util.regex.Pattern;

/** STClient's Supabase backend: the same tables, functions and row-level security as the launcher. */
public final class Api {
    public static final class AuthException extends IOException { public AuthException(String m) { super(m); } }
    public static final class ApiException extends IOException {
        public final int code;
        public ApiException(int code, String m) { super(m); this.code = code; }
    }

    private static final String LIVE_URL = "https://yfnlozbmbbmiteomvycf.supabase.co";
    // the public "publishable" key every STClient launcher contains (not a secret)
    private static final String LIVE_KEY = "sb_publishable_cI843EsjwWlZvj2lhy_jqQ_3yVARrk1";
    private static final Pattern UUID = Pattern.compile("^[0-9a-fA-F-]{36}$");
    private static final Pattern NAME = Pattern.compile("^[A-Za-z0-9_]{3,32}$");

    public final String url;
    public final String key;
    Session session;

    public Api() {
        // tests point the mod at a local fake backend; never set in normal play
        String u = System.getProperty("stclient.social.url");
        String k = System.getProperty("stclient.social.key");
        this.url = u != null && !u.isEmpty() ? u : LIVE_URL;
        this.key = k != null && !k.isEmpty() ? k : LIVE_KEY;
    }

    static String uuid(String s) throws IOException { if (s == null || !UUID.matcher(s).matches()) throw new IOException("bad id"); return s; }
    public static String cleanName(String s) throws IOException {
        String n = s == null ? "" : s.trim();
        if (!NAME.matcher(n).matches()) throw new IOException("Usernames are 3-32 letters, numbers or _");
        return n;
    }

    private static String message(Http.Response r) {
        JsonObject o = Json.obj(Json.parse(r.text().startsWith("{") ? r.text() : "{}"));
        String m = Json.str(o, "error_description");
        if (m.isEmpty()) m = Json.str(o, "msg");
        if (m.isEmpty()) m = Json.str(o, "message");
        if (m.isEmpty()) m = Json.str(o, "error");
        if (m.contains("Invalid login")) return "Wrong username or password";
        if (m.isEmpty()) m = "request failed (" + r.code + ")";
        return m;
    }

    private JsonElement call(String method, String path, String body, Map<String, String> extra) throws IOException {
        Map<String, String> h = session.headers();
        if (extra != null) h.putAll(extra);
        Http.Response r = "PATCH".equals(method) ? Http.patch(url + path, h, body) : Http.request(method, url + path, h, body);
        if (r.code == 401) throw new AuthException("Your STClient session ended. Sign in again.");
        if (!r.ok()) throw new ApiException(r.code, message(r));
        return Json.parse(r.text());
    }
    JsonElement get(String path) throws IOException { return call("GET", path, null, null); }
    JsonElement post(String path, JsonElement body) throws IOException { return call("POST", path, body.toString(), null); }
    JsonElement rpc(String fn, JsonObject args) throws IOException { return post("/rest/v1/rpc/" + fn, args); }

    // ------------------------------------------------------------------ auth (no session needed)
    private JsonObject auth(String path, JsonObject body) throws IOException {
        Map<String, String> h = new HashMap<>();
        h.put("apikey", key);
        Http.Response r = Http.request("POST", url + path, h, body.toString());
        if (!r.ok()) throw (r.code == 400 || r.code == 401) ? new AuthException(message(r)) : new ApiException(r.code, message(r));
        return Json.obj(Json.parse(r.text()));
    }
    JsonObject passwordLogin(String username, String password) throws IOException {
        String name = cleanName(username);
        return auth("/auth/v1/token?grant_type=password", Json.of("email", name.toLowerCase(java.util.Locale.ROOT) + "@users.stclient.invalid", "password", password));
    }
    JsonObject refresh(String refreshToken) throws IOException {
        if (refreshToken == null || refreshToken.isEmpty()) throw new AuthException("Not signed in");
        return auth("/auth/v1/token?grant_type=refresh_token", Json.of("refresh_token", refreshToken));
    }
    void logout(String accessToken) throws IOException {
        Map<String, String> h = new HashMap<>();
        h.put("apikey", key);
        h.put("Authorization", "Bearer " + accessToken);
        Http.request("POST", url + "/auth/v1/logout", h, "{}");
    }

    // ------------------------------------------------------------------ data
    public JsonObject me() throws IOException {
        JsonArray a = Json.arr(get("/rest/v1/profiles?select=id,username,avatar_id,status,custom_status,about,friends_only_messages,friend_requests,share_server&id=eq." + uuid(session.userId())));
        if (a.size() == 0) throw new IOException("this account has no STClient profile");
        return a.get(0).getAsJsonObject();
    }
    public JsonObject counts() throws IOException { return Json.obj(rpc("social_counts", new JsonObject())); }
    public JsonArray friendships() throws IOException {
        String p = "id,username,status,activity,last_seen,about,custom_status,avatar_id,created_at";
        String me = uuid(session.userId());
        return Json.arr(get("/rest/v1/friendships?select=requester,addressee,status,created_at,req:profiles!friendships_requester_fkey(" + p + "),addr:profiles!friendships_addressee_fkey(" + p + ")"
                + "&or=" + Http.enc("(requester.eq." + me + ",addressee.eq." + me + ")")));
    }
    public JsonArray conversations() throws IOException {
        return Json.arr(get("/rest/v1/conversation_members?select=last_read_at,conversation:conversations(id,is_group,name,created_at,created_by,members:conversation_members(user:profiles(id,username,avatar_id,status,last_seen,activity)))&user_id=eq." + uuid(session.userId())));
    }
    /** Messages from others in a conversation newer than `since`, counted by the server. */
    public int unreadSince(String conversation, String since) throws IOException {
        Map<String, String> h = new HashMap<>();
        h.put("Prefer", "count=exact");
        h.put("Range", "0-0");
        Map<String, String> head = session.headers();
        head.putAll(h);
        Http.Response r = Http.request("GET", url + "/rest/v1/messages?select=id&conversation_id=eq." + uuid(conversation) + "&sender_id=neq." + uuid(session.userId())
                + "&created_at=gt." + Http.enc(since), head, null);
        if (r.code == 401) throw new AuthException("Your STClient session ended. Sign in again.");
        if (!r.ok() && r.code != 206) throw new ApiException(r.code, message(r));
        String cr = r.contentRange == null ? "" : r.contentRange;
        int slash = cr.lastIndexOf('/');
        try { return slash >= 0 ? Integer.parseInt(cr.substring(slash + 1).trim()) : Json.arr(Json.parse(r.text())).size(); }
        catch (NumberFormatException e) { return 0; }
    }
    public JsonArray messages(String conversation, int limit) throws IOException {
        return Json.arr(get("/rest/v1/messages?select=" + Http.enc("*,sender:profiles!messages_sender_id_fkey(id,username,avatar_id)")
                + "&conversation_id=eq." + uuid(conversation) + "&order=created_at.desc&limit=" + limit));
    }
    public void send(String conversation, String text) throws IOException {
        post("/rest/v1/messages", Json.of("conversation_id", uuid(conversation), "sender_id", uuid(session.userId()), "body", text));
    }
    public void markRead(String conversation) throws IOException { rpc("mark_conversation_read", Json.of("cid", uuid(conversation))); }
    public String idOf(String username) throws IOException {
        JsonArray a = Json.arr(get("/rest/v1/profiles?select=id&username=ilike." + Http.enc(cleanName(username))));
        if (a.size() == 0) throw new IOException("No user named '" + username + "'");
        return Json.str(a.get(0).getAsJsonObject(), "id");
    }
    public String startDm(String username) throws IOException {
        JsonElement v = rpc("start_dm", Json.of("other", idOf(username)));
        if (v == null || !v.isJsonPrimitive()) throw new IOException("no conversation id");
        return v.getAsString();
    }
    public void friendRequest(String username) throws IOException {
        post("/rest/v1/friendships", Json.of("requester", uuid(session.userId()), "addressee", idOf(username)));
    }
    public void friendAccept(String requesterId) throws IOException {
        call("PATCH", "/rest/v1/friendships?requester=eq." + uuid(requesterId) + "&addressee=eq." + uuid(session.userId()),
                Json.of("status", "accepted").toString(), null);
    }
    /** Declines an incoming request, cancels an outgoing one or removes a friend. */
    public void friendRemove(String otherId) throws IOException {
        String me = uuid(session.userId()), o = uuid(otherId);
        call("DELETE", "/rest/v1/friendships?or=" + Http.enc("(and(requester.eq." + me + ",addressee.eq." + o + "),and(requester.eq." + o + ",addressee.eq." + me + "))"), null, null);
    }
    public JsonObject publicProfile(String username) throws IOException {
        JsonElement v = rpc("public_profile", Json.of("uname", cleanName(username)));
        if (v == null || !v.isJsonObject()) throw new IOException("No user named '" + username + "'");
        return v.getAsJsonObject();
    }
    /** Allowed keys only: friends_only_messages, friend_requests, share_server. */
    public void updatePrivacy(JsonObject patch) throws IOException {
        JsonObject clean = new JsonObject();
        for (String k : new String[]{"friends_only_messages", "friend_requests", "share_server"}) if (patch.has(k)) clean.add(k, patch.get(k));
        if (clean.size() == 0) return;
        call("PATCH", "/rest/v1/profiles?id=eq." + uuid(session.userId()), clean.toString(), null);
    }
    /** A short-lived download link for someone's avatar. */
    public String avatarUrl(String profileId) throws IOException {
        JsonObject v = Json.obj(post("/functions/v1/file-url", Json.of("profile_id", uuid(profileId), "image", "avatar")));
        String u = Json.str(v, "url");
        if (!u.startsWith("https://") && !(u.startsWith("http://127.0.0.1") && System.getProperty("stclient.social.url") != null)) throw new IOException("no download link");
        return u;
    }
    public byte[] download(String link) throws IOException {
        Http.Response r = Http.request("GET", link, null, null);
        if (!r.ok()) throw new ApiException(r.code, "download failed (" + r.code + ")");
        return r.body;
    }
    public JsonObject deviceCheck(String deviceHash) throws IOException {
        return Json.obj(post("/functions/v1/device-check", Json.of("device_hash", deviceHash)));
    }
}
