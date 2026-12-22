package dev.stclient.social;

import com.google.gson.JsonArray;
import com.google.gson.JsonObject;
import java.io.IOException;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.concurrent.atomic.AtomicLong;

/**
 * Live database changes from Supabase Realtime (Phoenix channels over a WebSocket), like the launcher's
 * realtime.rs: new/edited/deleted messages and friendship changes arrive instantly instead of by polling.
 * Row-level security applies, so only rows this user may read are delivered. Reconnects with backoff and
 * a fresh token; tables the server has not enabled for Realtime are dropped instead of failing forever.
 */
final class Realtime {
    interface Handler {
        void change(String table, String event, JsonObject record, JsonObject old);
        void state(boolean live);
    }

    private final Api api;
    private final Session session;
    private final Handler handler;
    private final List<String> tables = new ArrayList<>(Arrays.asList("messages", "friendships", "conversation_members"));
    private final AtomicLong ref = new AtomicLong(2);
    private volatile boolean stopped;
    private volatile WebSocket ws;
    private volatile String lastError = "";
    private Thread thread;

    Realtime(Api api, Session session, Handler handler) { this.api = api; this.session = session; this.handler = handler; }

    String lastError() { return lastError; }

    synchronized void start() {
        if (thread != null) return;
        stopped = false;
        thread = new Thread(this::loop, "STClient-Social-Live");
        thread.setDaemon(true);
        thread.start();
    }

    synchronized void stop() {
        stopped = true;
        WebSocket w = ws;
        if (w != null) w.close();
        if (thread != null) thread.interrupt();
        thread = null;
    }

    /** Drop the connection now (for example after signing in as someone else); the loop reconnects. */
    void reconnect() { WebSocket w = ws; if (w != null) w.close(); }

    private void loop() {
        long backoff = 2;
        while (!stopped) {
            long started = System.currentTimeMillis();
            try {
                session(); // returns when the connection ends
            } catch (Api.AuthException e) {
                lastError = e.getMessage();
                handler.state(false);
                sleep(30); // signed out: wait for a new session
                continue;
            } catch (IOException | RuntimeException e) {
                lastError = e.getMessage() == null ? e.toString() : e.getMessage();
                String bad = null;
                for (String t : tables) if (lastError.contains("table: " + t + ",")) bad = t;
                if (bad != null) { Social.log("live updates: " + bad + " is not live on this server; continuing without it"); tables.remove(bad); continue; }
            }
            handler.state(false);
            if (stopped) break;
            backoff = System.currentTimeMillis() - started > 60_000 ? 2 : Math.min(backoff * 2, 60);
            sleep(backoff);
        }
    }

    private void sleep(long s) { try { Thread.sleep(s * 1000); } catch (InterruptedException e) { Thread.currentThread().interrupt(); } }

    private void session() throws IOException {
        String token = session.token();
        lastError = "";
        String base = api.url.replaceFirst("^https://", "wss://").replaceFirst("^http://", "ws://");
        final Object lock = new Object();
        final String[] closedWhy = {null};
        WebSocket w = WebSocket.connect(base + "/realtime/v1/websocket?apikey=" + Http.enc(api.key) + "&vsn=1.0.0", new WebSocket.Listener() {
            @Override public void onText(String text) { message(text); }
            @Override public void onClosed(String reason) { synchronized (lock) { closedWhy[0] = reason == null ? "closed" : reason; lock.notifyAll(); } }
        });
        ws = w;
        JsonArray changes = new JsonArray();
        for (String t : tables) changes.add(Json.of("event", "*", "schema", "public", "table", t));
        JsonObject join = Json.of("topic", "realtime:stclient-mod", "event", "phx_join", "ref", "1", "join_ref", "1",
                "payload", Json.of("config", Json.of("broadcast", Json.of("self", false), "presence", Json.of("key", ""), "postgres_changes", changes), "access_token", token));
        w.sendText(join.toString());
        long nextBeat = System.currentTimeMillis() + 25_000;
        String sentToken = token;
        while (!stopped) {
            synchronized (lock) {
                if (closedWhy[0] != null) break;
                try { lock.wait(1000); } catch (InterruptedException e) { Thread.currentThread().interrupt(); break; }
                if (closedWhy[0] != null) break;
            }
            long now = System.currentTimeMillis();
            if (now >= nextBeat) {
                w.sendText(Json.of("topic", "phoenix", "event", "heartbeat", "payload", new JsonObject(), "ref", String.valueOf(ref.incrementAndGet())).toString());
                nextBeat = now + 25_000;
            }
            // a refreshed token (own refresh or the launcher's new file) goes to the open channel
            String t = session.token();
            if (!t.equals(sentToken)) {
                w.sendText(Json.of("topic", "realtime:stclient-mod", "event", "access_token", "payload", Json.of("access_token", t), "ref", String.valueOf(ref.incrementAndGet())).toString());
                sentToken = t;
            }
        }
        w.close();
        // the server refused the channel (bad table, expired token, ...): report why
        if (!lastError.isEmpty()) throw new IOException(lastError);
        if (closedWhy[0] != null && !closedWhy[0].contains("closed")) throw new IOException(closedWhy[0]);
    }

    private void message(String text) {
        JsonObject v = Json.obj(Json.parse(text));
        String ev = Json.str(v, "event");
        JsonObject payload = Json.obj(v, "payload");
        if ("phx_reply".equals(ev) && "1".equals(Json.str(v, "ref"))) {
            if ("ok".equals(Json.str(payload, "status"))) { lastError = ""; handler.state(true); }
            else { lastError = Json.obj(payload, "response").toString(); WebSocket w = ws; if (w != null) w.close(); }
        } else if ("postgres_changes".equals(ev)) {
            JsonObject d = Json.obj(payload, "data");
            handler.change(Json.str(d, "table"), Json.str(d, "type"), Json.obj(d, "record"), Json.obj(d, "old_record"));
        } else if ("system".equals(ev) && "error".equals(Json.str(payload, "status"))) {
            lastError = Json.str(payload, "message");
            WebSocket w = ws; if (w != null) w.close();
        } else if ("phx_error".equals(ev) || "phx_close".equals(ev)) {
            WebSocket w = ws; if (w != null) w.close();
        }
    }
}
