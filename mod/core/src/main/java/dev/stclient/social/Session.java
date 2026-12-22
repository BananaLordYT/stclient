package dev.stclient.social;

import com.google.gson.JsonObject;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.nio.file.attribute.PosixFilePermission;
import java.util.EnumSet;
import java.util.HashMap;
import java.util.Map;

/**
 * Where the access token comes from, in order:
 *  1. The STClient launcher: while it runs the game it keeps config/stclient/launcher-session.json fresh
 *     with a short-lived ACCESS token only (no refresh token, no password), so nothing long-lived is
 *     handed to the game and the launcher's own session is never shared (refresh tokens are single-use).
 *  2. The mod's own session (config/stclient/session.json): created by signing in inside Minecraft.
 *     The password is sent once to STClient's sign-in server and never stored; only the mod's own
 *     refresh token is kept, readable by the user only.
 */
public final class Session {
    public enum Source { NONE, LAUNCHER, OWN }

    private final Path dir;
    private final Api api;
    private volatile String access;
    private volatile String refresh;
    private volatile long expiresAt;
    private volatile String userId = "";
    private volatile String deviceHash = "";
    private volatile Source source = Source.NONE;
    private long launcherMtime;

    public Session(Path dir, Api api) { this.dir = dir; this.api = api; }

    public Source source() { return source; }
    public String userId() { return userId; }
    public boolean signedIn() { return source != Source.NONE; }
    private static long now() { return System.currentTimeMillis() / 1000; }

    /** Loads whatever session is available. Returns true when signed in. */
    public synchronized boolean load() {
        if (readLauncher()) return true;
        Path own = dir.resolve("session.json");
        try {
            if (Files.exists(own)) {
                JsonObject o = Json.obj(Json.parse(new String(Files.readAllBytes(own), StandardCharsets.UTF_8)));
                refresh = Json.str(o, "refresh_token");
                access = Json.str(o, "access_token");
                expiresAt = Json.num(o, "expires_at");
                userId = Json.str(o, "user_id");
                if (!refresh.isEmpty() && !userId.isEmpty()) { source = Source.OWN; return true; }
            }
        } catch (IOException | RuntimeException e) {
            Social.log("could not read the saved session: " + e);
        }
        return false;
    }

    private boolean readLauncher() {
        Path f = dir.resolve("launcher-session.json");
        try {
            if (!Files.exists(f)) return false;
            long m = Files.getLastModifiedTime(f).toMillis();
            JsonObject o = Json.obj(Json.parse(new String(Files.readAllBytes(f), StandardCharsets.UTF_8)));
            String tok = Json.str(o, "access_token");
            long exp = Json.num(o, "expires_at");
            if (tok.isEmpty() || exp < now() + 30) return false;
            access = tok;
            expiresAt = exp;
            userId = Json.str(o, "user_id");
            deviceHash = Json.str(o, "device_hash");
            refresh = null;
            source = Source.LAUNCHER;
            launcherMtime = m;
            return true;
        } catch (IOException | RuntimeException e) {
            Social.log("could not read the launcher session: " + e);
            return false;
        }
    }

    public String deviceHash() { return deviceHash; }

    /** A valid access token, refreshed when needed. Throws Api.AuthException when signed out. */
    public synchronized String token() throws IOException {
        if (source == Source.LAUNCHER) {
            if (expiresAt > now() + 60) return access;
            // the launcher rewrites the file well before expiry while the game runs
            if (readLauncher() && expiresAt > now() + 60) return access;
            if (load() && source == Source.OWN) return token();
            source = Source.NONE;
            throw new Api.AuthException("The STClient launcher session ended. Sign in again in the STClient menu.");
        }
        if (source == Source.OWN) {
            // a launcher session appearing later (game started from STClient again) takes over
            if (expiresAt <= now() + 60) {
                JsonObject v = api.refresh(refresh);
                store(v);
            }
            return access;
        }
        throw new Api.AuthException("Not signed in");
    }

    /** The launcher wrote a newer session: switch to it. Cheap enough to call every few seconds. */
    public synchronized boolean launcherUpdated() {
        Path f = dir.resolve("launcher-session.json");
        try {
            if (!Files.exists(f)) return false;
            long m = Files.getLastModifiedTime(f).toMillis();
            if (m == launcherMtime) return false;
            String before = access;
            return readLauncher() && !access.equals(before);
        } catch (IOException e) { return false; }
    }

    public synchronized void signIn(String username, String password) throws IOException {
        JsonObject v = api.passwordLogin(username, password);
        store(v);
    }

    private void store(JsonObject v) throws IOException {
        access = Json.str(v, "access_token");
        refresh = Json.str(v, "refresh_token");
        long expIn = Json.num(v, "expires_in");
        long exp = Json.num(v, "expires_at");
        expiresAt = exp > 0 ? exp : now() + (expIn > 0 ? expIn : 3600);
        String uid = Json.str(Json.obj(v, "user"), "id");
        if (!uid.isEmpty()) userId = uid;
        if (access.isEmpty() || refresh.isEmpty()) throw new IOException("the sign-in server sent no session");
        source = Source.OWN;
        Files.createDirectories(dir);
        Path f = dir.resolve("session.json");
        Path tmp = dir.resolve("session.json.tmp");
        JsonObject o = Json.of("access_token", access, "refresh_token", refresh, "expires_at", expiresAt, "user_id", userId);
        Files.write(tmp, o.toString().getBytes(StandardCharsets.UTF_8));
        try { Files.setPosixFilePermissions(tmp, EnumSet.of(PosixFilePermission.OWNER_READ, PosixFilePermission.OWNER_WRITE)); }
        catch (UnsupportedOperationException | IOException ignored) { } // Windows: the user's profile folder is private already
        Files.move(tmp, f, StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE);
    }

    /** Signs the mod's own session out (the launcher's session is the launcher's to end). */
    public synchronized void signOut() {
        if (source == Source.OWN && access != null) {
            final String tok = access;
            try { api.logout(tok); } catch (IOException ignored) { }
        }
        try { Files.deleteIfExists(dir.resolve("session.json")); } catch (IOException e) { Social.log("could not delete the session: " + e); }
        access = null; refresh = null; expiresAt = 0; source = Source.NONE;
    }

    /** Headers for an authenticated request. */
    Map<String, String> headers() throws IOException {
        Map<String, String> h = new HashMap<>();
        h.put("apikey", api.key);
        h.put("Authorization", "Bearer " + token());
        return h;
    }

    /** The current token's expiry (unix seconds), for the live connection. */
    public long expiresAt() { return expiresAt; }
}
