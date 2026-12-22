package dev.stclient.social;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicReference;
import java.util.function.BooleanSupplier;

/**
 * End-to-end test of the core against test-backend/fake_supabase.py (started by the Gradle task):
 * sign-in, loading, unread counts, live messages and friend requests, sending, reading, privacy, avatars.
 * Run: ./gradlew :core:selfTest
 */
public final class CoreSelfTest {
    static int failures;
    static void check(boolean ok, String what) {
        System.out.println((ok ? "  PASS " : "  FAIL ") + what);
        if (!ok) failures++;
    }
    static boolean waitFor(BooleanSupplier c, int seconds) throws InterruptedException {
        long end = System.currentTimeMillis() + seconds * 1000L;
        while (System.currentTimeMillis() < end) { if (c.getAsBoolean()) return true; Thread.sleep(50); }
        return c.getAsBoolean();
    }
    static String post(String base, String path, String body) throws IOException {
        return Http.request("POST", base + path, null, body).text();
    }

    public static void main(String[] args) throws Exception {
        String base = args[0];
        System.setProperty("stclient.social.url", base);
        System.setProperty("stclient.social.key", "test-key");
        Path dir = Files.createTempDirectory("stclient-social-test");

        System.out.println("WebSocket handshake value (RFC 6455 example)");
        check(WebSocket.expectedAccept("dGhlIHNhbXBsZSBub25jZQ==").equals("s3pPLMBiTxaQ9kYGzzhZRbK+xOo="), "Sec-WebSocket-Accept matches the RFC");
        check(Time.parse("2026-12-01T10:00:00.123+02:00") == Time.parse("2026-12-01T08:00:00+00:00"), "timestamps with offsets");

        Social s = Social.init(dir);
        check(s.conn() == Social.Conn.SIGNED_OUT, "starts signed out with no session");

        System.out.println("Sign in");
        AtomicReference<String> err = new AtomicReference<>("pending");
        CountDownLatch l1 = new CountDownLatch(1);
        s.signIn("tester", "wrong-password", e -> { err.set(e); l1.countDown(); });
        l1.await(10, TimeUnit.SECONDS);
        check("Wrong username or password".equals(err.get()), "a wrong password is refused: " + err.get());
        CountDownLatch l2 = new CountDownLatch(1);
        s.signIn("tester", "test-password-1", e -> { err.set(e); l2.countDown(); });
        l2.await(10, TimeUnit.SECONDS);
        check(err.get() == null, "signs in: " + err.get());
        String saved = new String(Files.readAllBytes(dir.resolve("session.json")), "UTF-8");
        check(saved.contains("ref-test") && !saved.contains("test-password-1"), "keeps the refresh token, never the password");
        check(waitFor(() -> s.conn() == Social.Conn.LIVE, 10), "live connection is up (" + s.conn() + " " + s.liveError() + ")");

        System.out.println("Loading");
        check(s.me() != null && "tester".equals(s.me().name), "own profile loaded");
        check(s.friends().size() == 3, "3 friends: " + s.friends().size());
        check(s.friends().get(0).person.online(), "online friends first");
        boolean danaOffline = false;
        for (Model.Friend f : s.friends()) if (f.person.name.equals("Dana")) danaOffline = !f.person.online() && f.person.presence().startsWith("Last seen");
        check(danaOffline, "offline friends show when they were last seen");
        check(s.conversations().size() == 2, "2 chats");
        check(s.unreadMessages() == 3, "3 unread (1 direct + 2 group): " + s.unreadMessages());
        check(s.badge() == 3, "badge 3");

        System.out.println("Live message from a friend");
        long before = s.changes();
        post(base, "/_test/incoming", "{\"from\":\"Alex\",\"body\":\"are you there?\"}");
        check(waitFor(() -> s.unreadMessages() == 4, 5), "unread goes up at once: " + s.unreadMessages());
        Model.Notice n = null;
        for (int i = 0; i < 50 && n == null; i++) { n = s.pollNotice(); if (n == null) Thread.sleep(50); }
        check(n != null && n.title.equals("Alex") && n.text.equals("are you there?"), "a pop-up for the message");
        check(s.pollNotice() == null, "no duplicate pop-up");
        check(s.changes() > before, "screens are told something changed");

        System.out.println("Reading a chat");
        String dm = null;
        for (Model.Conversation c : s.conversations()) if (!c.group) dm = c.id;
        final String dmId = dm;
        s.open(dmId);
        check(waitFor(() -> s.messages(dmId).size() == 4, 5), "messages load: " + s.messages(dmId).size());
        check(waitFor(() -> s.unreadMessages() == 2, 5), "opening a chat marks it read (2 group left): " + s.unreadMessages());
        post(base, "/_test/incoming", "{\"from\":\"Alex\",\"body\":\"cool\"}");
        check(waitFor(() -> s.messages(dmId).size() == 5, 5), "a message in the open chat appears");
        Thread.sleep(300);
        check(s.unreadMessages() == 2, "...and does not count as unread");
        check(s.pollNotice() == null, "...and does not pop up");

        System.out.println("Sending");
        CountDownLatch l3 = new CountDownLatch(1);
        s.send(dmId, "on my way", e -> { err.set(e); l3.countDown(); });
        List<Model.Message> now = s.messages(dmId);
        check(now.get(now.size() - 1).pending && now.get(now.size() - 1).body.equals("on my way"), "shows the message immediately");
        l3.await(10, TimeUnit.SECONDS);
        check(err.get() == null, "sent: " + err.get());
        check(waitFor(() -> { List<Model.Message> m = s.messages(dmId); Model.Message last = m.get(m.size() - 1); return !last.pending && last.body.equals("on my way") && m.size() == 6; }, 5),
                "the server's copy replaces the pending one (no duplicate)");
        s.open(null);

        System.out.println("Friend requests");
        post(base, "/_test/request", "{\"from\":\"Bob\"}");
        check(waitFor(() -> s.pendingRequests() == 1, 5), "an incoming request counts");
        check(s.badge() == 3, "badge = 2 unread + 1 request: " + s.badge());
        Model.Notice fr = null;
        for (int i = 0; i < 50 && fr == null; i++) { fr = s.pollNotice(); if (fr == null) Thread.sleep(50); }
        check(fr != null && fr.title.equals("Friend request"), "a pop-up for the request");
        Model.Person bob = null;
        for (Model.Friend f : s.friends()) if (f.kind.equals("incoming")) bob = f.person;
        CountDownLatch l4 = new CountDownLatch(1);
        s.accept(bob, e -> { err.set(e); l4.countDown(); });
        l4.await(10, TimeUnit.SECONDS);
        check(err.get() == null && waitFor(() -> s.pendingRequests() == 0 && s.friends().size() == 4, 5), "accepting makes Bob a friend: " + err.get());

        System.out.println("Privacy (PATCH)");
        CountDownLatch l5 = new CountDownLatch(1);
        s.setPrivacy("friends_only_messages", new com.google.gson.JsonPrimitive(true), e -> { err.set(e); l5.countDown(); });
        l5.await(10, TimeUnit.SECONDS);
        check(err.get() == null && Json.bool(s.privacy(), "friends_only_messages"), "privacy setting saved: " + err.get());

        System.out.println("Avatars");
        check(waitFor(() -> s.avatar(s.friends().get(0).person.id, "a1") != null, 5), "avatar downloads");

        System.out.println("Restart with the saved session");
        check(new Session(dir, s.api).load(), "a new game session signs in from the saved file");

        System.out.println(failures == 0 ? "ALL PASSED" : failures + " FAILED");
        System.exit(failures == 0 ? 0 : 1);
    }
}
