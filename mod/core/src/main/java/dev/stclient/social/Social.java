package dev.stclient.social;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import java.io.IOException;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Collections;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ConcurrentLinkedQueue;
import java.util.concurrent.Executors;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.TimeUnit;
import java.util.function.Consumer;

/**
 * The mod's social state and every network action. All network work runs on one background thread;
 * screens read immutable snapshots (volatile fields) and never block the game.
 */
public final class Social {
    public static final String VERSION = "1.0.0";
    public enum Conn { SIGNED_OUT, CONNECTING, LIVE, OFFLINE }

    private static Social instance;
    public static synchronized Social get() { return instance; }
    public static synchronized Social init(Path configDir) {
        if (instance == null) { instance = new Social(configDir); instance.start(); }
        return instance;
    }
    public static void log(String s) { System.out.println("[STClient Social] " + s); }
    /** Set after an error in the in-game parts: they stop drawing and reacting, the game keeps running. */
    public static volatile boolean broken;
    /** Called by every Minecraft hook when something fails (also a missing class or method in this game version). */
    public static void failed(Throwable t) {
        // the self-test must fail loudly instead of carrying on without the mod
        String st = System.getProperty("stclient.social.selftest");
        if (st != null && !st.isEmpty()) throw new RuntimeException(t);
        if (broken) return;
        broken = true;
        log("turned off for this game session after an error: " + t);
        t.printStackTrace();
    }

    public final Config config;
    public final Api api = new Api();
    public final Session session;
    private final Realtime live;
    private final ScheduledExecutorService bg = Executors.newSingleThreadScheduledExecutor(r -> { Thread t = new Thread(r, "STClient-Social"); t.setDaemon(true); return t; });

    // snapshots for the UI
    private volatile Conn conn = Conn.SIGNED_OUT;
    private volatile Model.Person me;
    private volatile JsonObject privacy = new JsonObject();
    private volatile List<Model.Friend> friends = Collections.emptyList();
    private volatile List<Model.Conversation> convs = Collections.emptyList();
    private volatile Map<String, List<Model.Message>> messages = Collections.emptyMap();
    private volatile int unreadMessages, pendingRequests;
    private volatile boolean loaded;
    private volatile String status = "";
    private volatile String openConversation;
    private final ConcurrentLinkedQueue<Model.Notice> notices = new ConcurrentLinkedQueue<>();
    private final Set<String> seen = Collections.synchronizedSet(new LinkedHashSet<>());
    private final Map<String, String> lastRead = new HashMap<>();
    private volatile long changes; // bumps on every change, so screens can cheaply notice
    private long lastFull;

    private Social(Path dir) {
        this.config = Config.load(dir);
        this.session = new Session(dir, api);
        api.session = session;
        this.live = new Realtime(api, session, new Realtime.Handler() {
            @Override public void change(String table, String event, JsonObject rec, JsonObject old) { bg.execute(() -> onChange(table, event, rec, old)); }
            @Override public void state(boolean up) {
                if (session.signedIn()) conn = up ? Conn.LIVE : Conn.OFFLINE;
                if (up) bg.execute(() -> refreshCounts()); // catch up on anything missed while offline
                changes++;
            }
        });
    }

    // ------------------------------------------------------------------ getters for screens
    public Conn conn() { return conn; }
    public Model.Person me() { return me; }
    public JsonObject privacy() { return privacy; }
    public List<Model.Friend> friends() { return friends; }
    public List<Model.Conversation> conversations() { return convs; }
    public List<Model.Message> messages(String conv) { List<Model.Message> l = messages.get(conv); return l == null ? Collections.<Model.Message>emptyList() : l; }
    public boolean loaded() { return loaded; }
    public String status() { return status; }
    public long changes() { return changes; }
    public String liveError() { return live.lastError(); }
    /** The number on the badge: unread messages plus incoming friend requests. */
    public int badge() { return session.signedIn() ? unreadMessages + pendingRequests : 0; }
    public int unreadMessages() { return unreadMessages; }
    public int pendingRequests() { return pendingRequests; }
    /** The next pop-up to show, if any (called from the game thread). */
    public Model.Notice pollNotice() { return notices.poll(); }

    // ------------------------------------------------------------------ lifecycle
    private void start() {
        if (!config.enabled) { status = "Social features are switched off in the settings."; return; }
        bg.execute(() -> {
            if (session.load()) { conn = Conn.CONNECTING; full(); live.start(); }
            else { conn = Conn.SIGNED_OUT; status = ""; }
            changes++;
        });
        // corrections: counts every minute (cheap), everything every 5 minutes; launcher token handover every 5 s
        bg.scheduleWithFixedDelay(() -> { if (session.signedIn() && config.enabled) refreshCounts(); }, 60, 60, TimeUnit.SECONDS);
        bg.scheduleWithFixedDelay(() -> {
            if (!config.enabled) return;
            if (session.launcherUpdated()) {
                // the game was (re)started from the launcher or the launcher refreshed the token
                if (conn == Conn.SIGNED_OUT) { conn = Conn.CONNECTING; full(); live.start(); }
            } else if (session.signedIn() && conn == Conn.OFFLINE && System.currentTimeMillis() - lastFull > 30_000) {
                // without live updates, poll gently until the connection is back
                refreshCounts();
            }
            if (session.signedIn() && System.currentTimeMillis() - lastFull > 300_000) full();
        }, 5, 5, TimeUnit.SECONDS);
    }

    public void setEnabled(boolean on) {
        config.enabled = on;
        config.save();
        if (on) { status = ""; bg.execute(() -> { if (session.load()) { conn = Conn.CONNECTING; full(); live.start(); } changes++; }); }
        else { live.stop(); conn = Conn.SIGNED_OUT; unreadMessages = 0; pendingRequests = 0; status = "Social features are switched off in the settings."; changes++; }
    }

    /** Sign in from the in-game form. `done` gets null or an error message (on the background thread). */
    public void signIn(String username, String password, Consumer<String> done) {
        bg.execute(() -> {
            try {
                session.signIn(username, password);
                JsonObject chk = new JsonObject();
                try { String d = deviceId(); chk = api.deviceCheck(d); } catch (IOException e) { log("device check failed: " + e.getMessage()); }
                if (Json.bool(chk, "banned")) { session.signOut(); done.accept("This account or device is banned."); return; }
                conn = Conn.CONNECTING;
                full();
                live.start();
                live.reconnect();
                done.accept(null);
            } catch (IOException e) {
                done.accept(e.getMessage());
            }
            changes++;
        });
    }

    public void signOut() {
        bg.execute(() -> {
            session.signOut();
            live.stop();
            conn = Conn.SIGNED_OUT; me = null; friends = Collections.emptyList(); convs = Collections.emptyList();
            messages = Collections.emptyMap(); unreadMessages = 0; pendingRequests = 0; loaded = false;
            changes++;
        });
    }

    /** A stable random id for this game folder when the launcher did not provide its device id. */
    private String deviceId() {
        String d = session.deviceHash();
        if (d != null && d.matches("[0-9a-f]{64}")) return d;
        byte[] b = new byte[32];
        new java.security.SecureRandom().nextBytes(b);
        StringBuilder sb = new StringBuilder();
        for (byte x : b) sb.append(String.format("%02x", x));
        return sb.toString();
    }

    private void fail(Throwable e) {
        if (e instanceof Api.AuthException) {
            conn = Conn.SIGNED_OUT;
            status = e.getMessage();
            live.stop();
        } else {
            status = "Can't reach STClient: " + e.getMessage();
            if (conn == Conn.LIVE || conn == Conn.CONNECTING) conn = Conn.OFFLINE;
        }
        changes++;
    }

    // ------------------------------------------------------------------ loading
    private void full() {
        lastFull = System.currentTimeMillis();
        try {
            JsonObject p = api.me();
            me = new Model.Person(p);
            privacy = p;
            loadFriends();
            loadConversations();
            refreshCounts();
            loaded = true;
            status = "";
            if (conn == Conn.CONNECTING && live.lastError().isEmpty()) { /* the live connection reports itself */ }
        } catch (IOException | RuntimeException e) {
            fail(e);
        }
        changes++;
    }

    private void loadFriends() throws IOException {
        JsonArray a = api.friendships();
        String meId = session.userId();
        List<Model.Friend> out = new ArrayList<>();
        int incoming = 0;
        for (JsonElement e : a) {
            JsonObject f = e.getAsJsonObject();
            boolean iAsked = meId.equals(Json.str(f, "requester"));
            Model.Person p = new Model.Person(Json.obj(f, iAsked ? "addr" : "req"));
            String kind = "accepted".equals(Json.str(f, "status")) ? "accepted" : iAsked ? "outgoing" : "incoming";
            if ("incoming".equals(kind)) {
                incoming++;
                String key = "fr:" + p.id + ":" + Json.str(f, "created_at");
                if (loaded && seen.add(key) && config.notifications) notices.add(new Model.Notice(key, "Friend request", p.name + " wants to be your friend", null, p.id, p.avatarId));
                else seen.add(key);
            }
            out.add(new Model.Friend(p, kind));
        }
        // online friends first, then by name
        out.sort((x, y) -> {
            int c = Boolean.compare(y.person.online(), x.person.online());
            return c != 0 ? c : x.person.name.compareToIgnoreCase(y.person.name);
        });
        friends = Collections.unmodifiableList(out);
        pendingRequests = incoming;
    }

    private void loadConversations() throws IOException {
        JsonArray a = api.conversations();
        List<Model.Conversation> out = new ArrayList<>();
        int total = 0;
        for (JsonElement e : a) {
            JsonObject row = e.getAsJsonObject();
            JsonObject c = Json.obj(row, "conversation");
            if (Json.str(c, "id").isEmpty()) continue;
            List<Model.Person> members = new ArrayList<>();
            for (JsonElement m : Json.arr(c, "members")) members.add(new Model.Person(Json.obj(m.getAsJsonObject(), "user")));
            String id = Json.str(c, "id");
            String read = Json.str(row, "last_read_at");
            synchronized (lastRead) { lastRead.put(id, read); }
            int unread = id.equals(openConversation) ? 0 : read.isEmpty() ? 0 : api.unreadSince(id, read);
            total += unread;
            out.add(new Model.Conversation(id, Json.str(c, "name"), Json.str(c, "created_by"), Json.bool(c, "is_group"), members, unread, Json.str(c, "created_at")));
        }
        sortConvs(out);
        convs = Collections.unmodifiableList(out);
        unreadMessages = total;
    }

    private static void sortConvs(List<Model.Conversation> l) {
        // unread first, then most recent activity
        l.sort((x, y) -> {
            int c = Boolean.compare(y.unread > 0, x.unread > 0);
            return c != 0 ? c : Long.compare(Time.parse(y.lastActivity), Time.parse(x.lastActivity));
        });
    }

    private void refreshCounts() {
        try {
            JsonObject c = api.counts();
            if (Json.bool(c, "banned")) {
                session.signOut();
                live.stop();
                conn = Conn.SIGNED_OUT;
                status = "Your STClient account was banned.";
                changes++;
                return;
            }
            int msgs = (int) Json.num(c, "unread_messages"), reqs = (int) Json.num(c, "pending_requests");
            boolean drift = msgs != unreadMessages || reqs != pendingRequests;
            unreadMessages = msgs;
            pendingRequests = reqs;
            if (drift && loaded) { loadConversations(); loadFriends(); }
            if (conn == Conn.CONNECTING) conn = Conn.OFFLINE; // until the live connection says it is up
            changes++;
        } catch (IOException | RuntimeException e) {
            fail(e);
        }
    }

    // ------------------------------------------------------------------ live changes
    private void onChange(String table, String event, JsonObject rec, JsonObject old) {
        try {
            if ("messages".equals(table)) onMessage(event, rec, old);
            else if ("friendships".equals(table)) { loadFriends(); }
            else if ("conversation_members".equals(table)) { loadConversations(); }
            changes++;
        } catch (IOException | RuntimeException e) {
            fail(e);
        }
    }

    private void onMessage(String event, JsonObject rec, JsonObject old) throws IOException {
        String cid = Json.str("DELETE".equals(event) ? old : rec, "conversation_id");
        if (cid.isEmpty()) { if ("DELETE".equals(event)) reloadOpen(); return; }
        Model.Conversation conv = null;
        for (Model.Conversation c : convs) if (c.id.equals(cid)) conv = c;
        if (conv == null) { loadConversations(); return; }
        if ("INSERT".equals(event)) {
            Model.Message m = new Model.Message(rec, false);
            Model.Person sender = null;
            for (Model.Person p : conv.members) if (p.id.equals(m.senderId)) sender = p;
            m = new Model.Message(m, sender == null ? "?" : sender.name, sender == null ? "" : sender.avatarId);
            appendMessage(m);
            boolean mine = m.senderId.equals(session.userId());
            if (!mine) {
                boolean viewing = cid.equals(openConversation);
                if (viewing) { markRead(cid); }
                else {
                    bumpUnread(cid, 1, m.createdAt);
                    if (seen.add("msg:" + m.id) && config.notifications) {
                        String title = conv.group ? m.senderName + " in " + conv.title(session.userId()) : m.senderName;
                        String text = m.body.isEmpty() ? (m.hasFile ? "sent " + ("image".equals(m.fileKind) ? "an image" : "a file") : "") : m.body;
                        notices.add(new Model.Notice("msg:" + m.id, title, text, cid, m.senderId, m.senderAvatar));
                    }
                }
            }
        } else {
            reload(cid);
        }
    }

    private void appendMessage(Model.Message m) {
        List<Model.Message> l = messages.get(m.conversation);
        if (l == null) return; // not loaded yet: opening the chat loads it
        List<Model.Message> n = new ArrayList<>(l.size() + 1);
        for (Model.Message x : l) if (!x.id.equals(m.id) && !(x.pending && x.body.equals(m.body) && x.senderId.equals(m.senderId))) n.add(x);
        n.add(m);
        Map<String, List<Model.Message>> all = new HashMap<>(messages);
        all.put(m.conversation, Collections.unmodifiableList(n));
        messages = all;
    }

    private void bumpUnread(String cid, int by, String when) {
        List<Model.Conversation> l = new ArrayList<>();
        for (Model.Conversation c : convs) l.add(c.id.equals(cid) ? c.withUnread(Math.max(0, c.unread + by), when) : c);
        sortConvs(l);
        convs = Collections.unmodifiableList(l);
        unreadMessages = Math.max(0, unreadMessages + by);
    }

    // ------------------------------------------------------------------ actions (from screens)
    /** The chat being looked at: loads it, keeps it read while open. null when the chat closes. */
    public void open(String conversation) {
        openConversation = conversation;
        if (conversation == null) return;
        bg.execute(() -> { reload(conversation); markRead(conversation); });
    }

    private void reloadOpen() { String o = openConversation; if (o != null) reload(o); }

    private void reload(String cid) {
        try {
            JsonArray a = api.messages(cid, 80);
            List<Model.Message> l = new ArrayList<>();
            for (int i = a.size() - 1; i >= 0; i--) l.add(new Model.Message(a.get(i).getAsJsonObject(), false));
            Map<String, List<Model.Message>> all = new HashMap<>(messages);
            all.put(cid, Collections.unmodifiableList(l));
            messages = all;
            changes++;
        } catch (IOException | RuntimeException e) { fail(e); }
    }

    private void markRead(String cid) {
        int had = 0;
        for (Model.Conversation c : convs) if (c.id.equals(cid)) had = c.unread;
        if (had > 0) bumpUnread(cid, -had, null);
        try { api.markRead(cid); synchronized (lastRead) { lastRead.put(cid, Time.nowIso()); } }
        catch (IOException | RuntimeException e) { log("mark read failed: " + e.getMessage()); }
        changes++;
    }

    /** Sends a message; shows it at once and confirms it when the server's copy arrives. */
    public void send(String cid, String text, Consumer<String> done) {
        final String body = text.trim();
        if (body.isEmpty() || body.length() > 2000) { done.accept(body.isEmpty() ? null : "Messages can be at most 2000 characters"); return; }
        Model.Person m = me;
        JsonObject o = Json.of("id", "pending-" + System.nanoTime(), "conversation_id", cid, "sender_id", session.userId(), "body", body, "created_at", Time.nowIso(),
                "sender", Json.of("id", session.userId(), "username", m == null ? "" : m.name, "avatar_id", m == null ? "" : m.avatarId));
        appendMessage(new Model.Message(o, true));
        changes++;
        bg.execute(() -> {
            try {
                api.send(cid, body);
                if (conn != Conn.LIVE) reload(cid); // without live updates, fetch our own message back
                done.accept(null);
            } catch (IOException | RuntimeException e) {
                reload(cid); // drops the unconfirmed copy
                done.accept(e.getMessage());
                if (e instanceof Api.AuthException) fail(e);
            }
            changes++;
        });
    }

    private void act(Action a, Consumer<String> done, Runnable after) {
        bg.execute(() -> {
            try { a.run(); if (after != null) after.run(); done.accept(null); }
            catch (IOException | RuntimeException e) { done.accept(e.getMessage()); if (e instanceof Api.AuthException) fail(e); }
            changes++;
        });
    }
    private interface Action { void run() throws IOException; }
    private Runnable reloadFriends() { return () -> { try { loadFriends(); } catch (IOException e) { fail(e); } }; }

    public void accept(Model.Person p, Consumer<String> done) { act(() -> api.friendAccept(p.id), done, reloadFriends()); }
    public void removeFriend(Model.Person p, Consumer<String> done) { act(() -> api.friendRemove(p.id), done, reloadFriends()); }
    public void addFriend(String username, Consumer<String> done) { act(() -> api.friendRequest(username), done, reloadFriends()); }
    public void refreshNow() { bg.execute(this::full); }

    /** Opens (or creates) a direct chat; `done` gets the conversation id or null with an error message. */
    public void startDm(String username, java.util.function.BiConsumer<String, String> done) {
        bg.execute(() -> {
            try { String id = api.startDm(username); loadConversations(); done.accept(id, null); }
            catch (IOException | RuntimeException e) { done.accept(null, e.getMessage()); }
            changes++;
        });
    }

    public void profile(String username, java.util.function.BiConsumer<JsonObject, String> done) {
        bg.execute(() -> {
            try { done.accept(api.publicProfile(username), null); } catch (IOException | RuntimeException e) { done.accept(null, e.getMessage()); }
        });
    }

    public void setPrivacy(String key, JsonElement value, Consumer<String> done) {
        act(() -> {
            api.updatePrivacy(Json.of(key, value));
            JsonObject p = new JsonObject();
            for (Map.Entry<String, JsonElement> e : privacy.entrySet()) p.add(e.getKey(), e.getValue());
            p.add(key, value);
            privacy = p;
        }, done, null);
    }

    // ------------------------------------------------------------------ avatars
    private final Map<String, byte[]> avatars = Collections.synchronizedMap(new LinkedHashMap<String, byte[]>(64, 0.75f, true) {
        @Override protected boolean removeEldestEntry(Map.Entry<String, byte[]> e) { return size() > 128; }
    });
    private final Set<String> loadingAvatars = Collections.synchronizedSet(new LinkedHashSet<>());

    /** PNG bytes of someone's avatar once downloaded (null until then, or if they have none). */
    public byte[] avatar(String personId, String avatarId) {
        if (personId == null || personId.isEmpty() || avatarId == null || avatarId.isEmpty()) return null;
        String key = personId + ":" + avatarId;
        byte[] b = avatars.get(key);
        if (b != null || !session.signedIn()) return b != null && b.length > 0 ? b : null;
        if (loadingAvatars.add(key)) bg.execute(() -> {
            try { avatars.put(key, api.download(api.avatarUrl(personId))); }
            catch (IOException | RuntimeException e) { avatars.put(key, new byte[0]); }
            finally { loadingAvatars.remove(key); changes++; }
        });
        return null;
    }
}
