package dev.stclient.social.ui;

import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonPrimitive;
import dev.stclient.social.Json;
import dev.stclient.social.Model;
import dev.stclient.social.Session;
import dev.stclient.social.Social;
import dev.stclient.social.Time;
import java.util.ArrayList;
import java.util.Collections;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

/** The in-game social screen: chats, friends, profiles and settings. Version-independent. */
public final class SocialUi {
    public enum Tab { CHATS, FRIENDS, SETTINGS }

    public final Im im = new Im();
    private int w, h;
    public Tab tab = Tab.CHATS;
    private String chat;          // open conversation
    private String person;        // username whose profile is open
    private String openedChat;    // what Social was told is on screen
    private final Map<String, JsonObject> profiles = new HashMap<>();
    private final Map<String, String> profileErrors = new HashMap<>();
    private final Map<String, Integer> lastMax = new HashMap<>();
    /** Package-visible so the self-test can read what was typed. */
    final TextField msg = new TextField("message"), add = new TextField("add-friend"), dm = new TextField("new-chat"),
            user = new TextField("username"), pass = new TextField("password");
    private final List<TextField> fields = new ArrayList<>();
    private volatile String flash = "";       // short feedback line ("Copied", errors)
    private volatile int flashColor = Ui.WEAK;
    private volatile long flashUntil;
    private volatile boolean busy;
    private String confirmRemove;            // second click removes
    private long confirmUntil;

    public SocialUi() {
        msg.hint = "Message"; msg.maxLength = 2000; msg.onEnter = this::send;
        add.hint = "Add friend by username"; add.maxLength = 32; add.onEnter = this::addFriend;
        dm.hint = "Message a username"; dm.maxLength = 32; dm.onEnter = this::newChat;
        user.hint = "Username"; user.maxLength = 32;
        pass.hint = "Password"; pass.password = true; pass.maxLength = 128; pass.onEnter = this::signIn;
        user.onEnter = () -> focus(pass);
        Collections.addAll(fields, msg, add, dm, user, pass);
    }

    /** Opens straight into a chat (from a pop-up or the badge). */
    public void openChat(String conversation) { tab = Tab.CHATS; chat = conversation; person = null; }

    public void init(int w, int h) { this.w = w; this.h = h; }

    private void say(String s, int color) { flash = s == null ? "" : s; flashColor = color; flashUntil = System.currentTimeMillis() + 5000; }
    /** The feedback line (self-test). */
    String flashText() { return flash; }
    private void focus(TextField f) { for (TextField x : fields) x.focus(x == f); }

    // ================================================================== frame
    public void render(Gfx g, int mx, int my) {
        im.begin(g, mx, my);
        Social s = Social.get();
        int pw = Math.min(w - 8, 640), ph = Math.min(h - 8, 420);
        int px = (w - pw) / 2, py = (h - ph) / 2;
        g.fill(px, py, px + pw, py + ph, Ui.PANEL);
        Ui.border(g, px, py, px + pw, py + ph, Ui.LINE);
        header(g, s, px, py, pw);
        String visible = null;
        if (s == null) {
            g.text("STClient Social did not start.", px + 8, py + 30, Ui.RED, false);
        } else if (!s.config.enabled) {
            disabledView(g, s, px, py + 22, pw, ph - 22);
        } else if (s.conn() == Social.Conn.SIGNED_OUT) {
            signInView(g, s, px, py + 22, pw, ph - 22);
        } else {
            int ty = py + 22;
            tabs(g, s, px + 4, ty, pw - 8);
            int by = ty + 18;
            if (s.conn() == Social.Conn.OFFLINE && !s.status().isEmpty()) {
                String t = Ui.trunc(g, s.status() + " Retrying...", pw - 16);
                g.fill(px + 4, by, px + pw - 4, by + 12, 0x40D29922);
                g.text(t, px + 8, by + 2, Ui.YELLOW, false);
                by += 14;
            }
            int bottom = py + ph - 4 - (flashShown() ? 12 : 0);
            switch (tab) {
                case CHATS: visible = chats(g, s, px + 4, by, pw - 8, bottom - by); break;
                case FRIENDS: friends(g, s, px + 4, by, pw - 8, bottom - by); break;
                default: settings(g, s, px + 4, by, pw - 8, bottom - by);
            }
        }
        if (flashShown()) g.text(Ui.trunc(g, flash, pw - 16), px + 8, py + ph - 13, flashColor, false);
        if (s != null && !java.util.Objects.equals(visible, openedChat)) { openedChat = visible; s.open(visible); }
        Overlay.render(g, w, h, true);
        im.end();
        if (SelfTest.active()) SelfTest.afterFrame(this);
    }

    private boolean flashShown() { return !flash.isEmpty() && System.currentTimeMillis() < flashUntil; }

    private void header(Gfx g, Social s, int px, int py, int pw) {
        g.logo(px + 4, py + 3, 16);
        int closeX = px + pw - 18;
        im.button("close", closeX, py + 3, 14, 14, "x", true, Im.Style.QUIET, Ui.platform::close);
        String st; int c;
        Social.Conn conn = s == null ? Social.Conn.SIGNED_OUT : s.conn();
        if (s == null || !s.config.enabled) { st = "Off"; c = Ui.FAINT; }
        else switch (conn) {
            case LIVE: st = "Live"; c = Ui.ACCENT; break;
            case CONNECTING: st = "Connecting..."; c = Ui.YELLOW; break;
            case OFFLINE: st = "Offline"; c = Ui.YELLOW; break;
            default: st = "Signed out"; c = Ui.FAINT;
        }
        int sw = g.width(st);
        int sx = closeX - 6 - sw;
        Ui.dot(g, sx - 8, py + 8, c);
        g.text(st, sx, py + 7, c, false);
        String title = "STClient Social";
        Model.Person me = s == null ? null : s.me();
        if (me != null && conn != Social.Conn.SIGNED_OUT) title += "  \u00b7  " + me.name;
        g.text(Ui.trunc(g, title, sx - 12 - (px + 24)), px + 24, py + 7, Ui.TEXT, true);
        g.fill(px + 1, py + 20, px + pw - 1, py + 21, Ui.LINE);
    }

    private void tabs(Gfx g, Social s, int x, int y, int width) {
        String[] names = {"Chats", "Friends", "Settings"};
        int[] counts = {s.unreadMessages(), s.pendingRequests(), 0};
        Tab[] ts = Tab.values();
        int tw = Math.min(110, width / 3);
        for (int i = 0; i < 3; i++) {
            int tx = x + i * tw;
            boolean sel = tab == ts[i], hov = im.hover(tx, y, tx + tw - 2, y + 16);
            if (sel || hov) Ui.round(g, tx, y, tx + tw - 2, y + 16, sel ? 0xFF262C34 : 0x18FFFFFF);
            if (sel) g.fill(tx + 2, y + 15, tx + tw - 4, y + 16, Ui.ACCENT);
            int pill = counts[i] > 0 ? Math.max(10, g.width(counts[i] > 99 ? "99+" : String.valueOf(counts[i])) + 5) + 3 : 0;
            String label = Ui.trunc(g, names[i], tw - 10 - pill);
            int lw = g.width(label) + pill;
            int lx = tx + (tw - 2 - lw) / 2;
            g.text(label, lx, y + 4, sel ? Ui.TEXT : Ui.WEAK, false);
            if (pill > 0) Ui.pill(g, lx + lw, y + 3, counts[i], i == 1 ? Ui.BLUE : Ui.RED);
            final Tab t = ts[i];
            im.region("tab-" + t.name().toLowerCase(), tx, y, tx + tw - 2, y + 16, b -> { Ui.platform.sound("click"); tab = t; confirmRemove = null; });
        }
    }

    // ================================================================== signed out / off
    private void disabledView(Gfx g, Social s, int px, int py, int pw, int ph) {
        int cw = Math.min(260, pw - 16), cx = px + (pw - cw) / 2, y = py + Math.max(8, (ph - 70) / 2);
        g.text("Social features are off", cx, y, Ui.TEXT, true);
        y += 14;
        for (String l : Ui.wrap(g, "Turn them on to chat with friends and see who is online.", cw)) { g.text(l, cx, y, Ui.WEAK, false); y += Ui.LINE_H; }
        im.button("turn-on", cx, y + 6, 80, 18, "Turn on", true, Im.Style.PRIMARY, () -> s.setEnabled(true));
    }

    private void signInView(Gfx g, Social s, int px, int py, int pw, int ph) {
        int cw = Math.min(240, pw - 16), cx = px + (pw - cw) / 2;
        List<String> intro = Ui.wrap(g, "Start Minecraft from the STClient launcher to sign in automatically, or use your STClient username and password.", cw);
        int need = 14 + intro.size() * Ui.LINE_H + 6 + 20 + 20 + 26 + 30;
        int y = py + Math.max(6, (ph - need) / 2);
        g.text("Sign in to STClient", cx, y, Ui.TEXT, true);
        y += 14;
        for (String l : intro) { g.text(l, cx, y, Ui.WEAK, false); y += Ui.LINE_H; }
        y += 6;
        user.draw(im, cx, y, cw, 16); y += 20;
        pass.draw(im, cx, y, cw, 16); y += 22;
        im.button("sign-in", cx, y, cw, 18, busy ? "Signing in..." : "Sign in", !busy, Im.Style.PRIMARY, this::signIn);
        y += 24;
        String err = s.status();
        if (!err.isEmpty() && !busy) for (String l : Ui.wrap(g, err, cw)) { g.text(l, cx, y, Ui.RED, false); y += Ui.LINE_H; }
        for (String l : Ui.wrap(g, "Your password is only sent to STClient's sign-in server and is never saved. No account? Make one in the STClient launcher.", cw)) {
            if (y + 9 > py + ph) break;
            g.text(l, cx, y, Ui.FAINT, false); y += Ui.LINE_H;
        }
        if (!user.focused() && !pass.focused() && user.text().isEmpty()) focus(user);
    }

    private void signIn() {
        Social s = Social.get();
        if (s == null || busy) return;
        if (user.text().trim().isEmpty() || pass.text().isEmpty()) { say("Enter your username and password", Ui.RED); return; }
        busy = true;
        s.signIn(user.text().trim(), pass.text(), err -> {
            busy = false;
            pass.set(""); // the password is not kept anywhere
            if (err != null) say(err, Ui.RED); else say("Signed in", Ui.ACCENT);
        });
    }

    // ================================================================== chats
    /** Returns the conversation shown on screen (for read tracking). */
    private String chats(Gfx g, Social s, int x, int y, int width, int height) {
        boolean narrow = width < 380;
        if (chat != null && find(s, chat) == null && s.loaded()) chat = null;
        if (narrow) {
            if (chat == null) { chatList(g, s, x, y, width, height); return null; }
            chatView(g, s, x, y, width, height, true);
            return chat;
        }
        int lw = Math.max(110, Math.min(180, width * 34 / 100));
        chatList(g, s, x, y, lw, height);
        g.fill(x + lw + 2, y, x + lw + 3, y + height, Ui.LINE);
        int cx = x + lw + 6;
        if (chat == null) {
            String t = s.conversations().isEmpty() ? "No chats yet. Message a friend to start one." : "Pick a chat on the left.";
            int ty = y + height / 2 - 10;
            for (String l : Ui.wrap(g, t, width - lw - 16)) { g.text(l, cx + (width - lw - 6 - g.width(l)) / 2, ty, Ui.WEAK, false); ty += Ui.LINE_H; }
            return null;
        }
        chatView(g, s, cx, y, width - lw - 6, height, false);
        return chat;
    }

    private static Model.Conversation find(Social s, String id) { for (Model.Conversation c : s.conversations()) if (c.id.equals(id)) return c; return null; }

    private void chatList(Gfx g, Social s, int x, int y, int width, int height) {
        int bw = g.width("+") + 12;
        dm.draw(im, x, y, width - bw - 2, 16);
        im.button("new-chat-go", x + width - bw, y, bw, 16, "+", !dm.text().trim().isEmpty(), Im.Style.NORMAL, this::newChat);
        int ly = y + 20, lh = height - 20;
        List<Model.Conversation> cs = s.conversations();
        int rowH = 24, content = cs.size() * rowH;
        int off = im.offset("chat-list", content - lh);
        im.scrollArea("chat-list", x, ly, x + width, ly + lh, Math.max(0, content - lh));
        im.clip(x, ly, x + width, ly + lh);
        if (cs.isEmpty()) g.text(Ui.trunc(g, s.loaded() ? "No chats yet" : "Loading...", width - 4), x + 4, ly + 6, Ui.FAINT, false);
        String meId = s.me() == null ? "" : s.me().id;
        for (int i = 0; i < cs.size(); i++) {
            int ry = ly + i * rowH - off;
            if (ry + rowH < ly || ry > ly + lh) continue;
            Model.Conversation c = cs.get(i);
            boolean sel = c.id.equals(chat), hov = im.hover(x, ry, x + width, ry + rowH - 2);
            if (sel || hov) Ui.round(g, x, ry, x + width - 4, ry + rowH - 2, sel ? Ui.ROW_SEL : Ui.ROW_HOVER);
            String title = Ui.clean(c.title(meId));
            Model.Person other = c.group ? null : c.other(meId);
            if (other != null) Ui.avatar(g, other.id + ":" + other.avatarId, s.avatar(other.id, other.avatarId), other.name, x + 3, ry + 3, 16);
            else Ui.avatar(g, "", null, title, x + 3, ry + 3, 16);
            int pillW = c.unread > 0 ? Math.max(10, g.width(c.unread > 99 ? "99+" : String.valueOf(c.unread)) + 5) + 4 : 0;
            int tx = x + 23, tw = width - 23 - 6 - pillW;
            g.text(Ui.trunc(g, title, tw), tx, ry + 3, c.unread > 0 ? Ui.TEXT : 0xFFC9D1D9, false);
            String sub = c.group ? c.members.size() + " members" : other == null ? "" : other.presence();
            int subC = other != null && other.online() ? (other.playing() ? Ui.ACCENT : Ui.WEAK) : Ui.FAINT;
            g.text(Ui.trunc(g, sub, tw), tx, ry + 13, subC, false);
            if (c.unread > 0) Ui.pill(g, x + width - 6, ry + 7, c.unread, Ui.RED);
            final String id = c.id;
            im.region("chat-" + i, x, ry, x + width - 4, ry + rowH - 2, b -> { chat = id; focus(msg); });
        }
        im.unclip();
        im.scrollbar(x + width, ly, ly + lh, off, content);
    }

    private static final class Row {
        final Model.Message m; final boolean head; final List<String> lines; final int height;
        Row(Model.Message m, boolean head, List<String> lines) { this.m = m; this.head = head; this.lines = lines; this.height = (head ? 14 : 0) + lines.size() * Ui.LINE_H + (head ? 2 : 1); }
    }

    private void chatView(Gfx g, Social s, int x, int y, int width, int height, boolean back) {
        Model.Conversation c = find(s, chat);
        String meId = s.me() == null ? "" : s.me().id;
        int hx = x;
        if (back) hx += im.button("chat-back", x, y, 18, 16, "<", true, Im.Style.NORMAL, () -> chat = null) + 4;
        String title = c == null ? "Chat" : Ui.clean(c.title(meId));
        Model.Person other = c == null || c.group ? null : c.other(meId);
        String sub = c == null ? "" : c.group ? c.members.size() + " members" : other == null ? "" : other.presence();
        int titleW = g.width(title);
        int room = x + width - hx;
        g.text(Ui.trunc(g, title, room), hx, y + 4, Ui.TEXT, true);
        if (other != null) {
            final String name = other.name;
            im.region("chat-title-profile", hx, y + 2, hx + Math.min(titleW, room), y + 14, b -> openProfile(name));
        }
        if (titleW + 10 < room) {
            int sx = hx + titleW + 8;
            g.text(Ui.trunc(g, sub, x + width - sx), sx, y + 4, other != null && other.online() ? Ui.ACCENT : Ui.FAINT, false);
        }
        g.fill(x, y + 17, x + width, y + 18, Ui.LINE);

        int iy = y + height - 16;
        int sendW = g.width("Send") + 12;
        msg.draw(im, x, iy, width - sendW - 3, 16);
        im.button("send", x + width - sendW, iy, sendW, 16, "Send", !msg.text().trim().isEmpty(), Im.Style.PRIMARY, this::send);

        int vy = y + 20, vh = iy - 4 - vy, tw = width - 26;
        List<Model.Message> ms = s.messages(chat);
        List<Row> rows = new ArrayList<>();
        Model.Message prev = null;
        int content = 0;
        for (Model.Message m : ms) {
            boolean head = prev == null || !prev.senderId.equals(m.senderId) || Time.parse(m.createdAt) - Time.parse(prev.createdAt) > 7 * 60;
            String body = Ui.clean(m.body);
            if (m.hasFile) body = (body.isEmpty() ? "" : body + "\n") + "[" + ("image".equals(m.fileKind) ? "image" : "file") + (m.fileName.isEmpty() ? "" : ": " + Ui.clean(m.fileName)) + " - open the launcher to view]";
            if (!m.editedAt.isEmpty()) body += " (edited)";
            Row r = new Row(m, head, Ui.wrap(g, body, tw));
            rows.add(r);
            content += r.height;
            prev = m;
        }
        content += 4;
        int max = Math.max(0, content - vh);
        String key = "chat:" + chat;
        Integer lm = lastMax.get(key);
        int off = im.offset(key, max);
        if (lm == null || off >= lm - 2) { off = max; im.setOffset(key, max); } // follow new messages while at the bottom
        lastMax.put(key, max);
        im.scrollArea(key, x, vy, x + width, vy + vh, max);
        im.clip(x, vy, x + width, vy + vh);
        if (ms.isEmpty()) g.text(s.loaded() ? "No messages yet. Say hi!" : "Loading...", x + 4, vy + 4, Ui.FAINT, false);
        int ry = vy + 2 - off + Math.max(0, vh - content);
        for (int i = 0; i < rows.size(); i++) {
            Row r = rows.get(i);
            if (ry + r.height >= vy && ry <= vy + vh) drawRow(g, s, r, i, x, ry, width);
            ry += r.height;
        }
        im.unclip();
        im.scrollbar(x + width, vy, vy + vh, off, content);
    }

    private void drawRow(Gfx g, Social s, Row r, int i, int x, int y, int width) {
        Model.Message m = r.m;
        boolean hov = im.hover(x, y, x + width, y + r.height);
        if (hov) g.fill(x, y, x + width - 4, y + r.height, 0x0CFFFFFF);
        int ty = y;
        String name = Ui.clean(m.senderName.isEmpty() ? "?" : m.senderName);
        if (r.head) {
            Ui.avatar(g, m.senderId + ":" + m.senderAvatar, s.avatar(m.senderId, m.senderAvatar), name, x + 2, y + 2, 16);
            int nx = g.text(Ui.trunc(g, name, width - 90), x + 24, y + 2, Ui.nameColor(name), true);
            g.text(Time.stamp(m.createdAt), nx + 6, y + 2, Ui.FAINT, false);
            final String n = name;
            im.region("msg-author-" + i, x, y, Math.min(nx, x + width), y + 18, b -> openProfile(n));
            ty += 14;
        }
        int bodyColor = m.pending ? Ui.FAINT : 0xFFDCE3EA;
        for (String l : r.lines) { g.text(l, x + 24, ty, bodyColor, false); ty += Ui.LINE_H; }
        final String text = m.body;
        // right-click copies the message
        im.region("msg-" + i, x + 24, r.head ? y + 14 : y, x + width - 4, y + r.height, b -> {
            if (b == 1) { Ui.platform.setClipboard(text); say("Message copied", Ui.WEAK); }
        });
    }

    private void send() {
        Social s = Social.get();
        if (s == null || chat == null) return;
        String t = msg.text().trim();
        if (t.isEmpty()) return;
        msg.set("");
        im.setOffset("chat:" + chat, Integer.MAX_VALUE / 2);
        s.send(chat, t, err -> { if (err != null) { say("Not sent: " + err, Ui.RED); if (msg.text().isEmpty()) msg.set(t); } });
    }

    private void newChat() {
        Social s = Social.get();
        String n = dm.text().trim();
        if (s == null || n.isEmpty()) return;
        s.startDm(n, (id, err) -> {
            if (err != null) { say(err, Ui.RED); return; }
            dm.set(""); tab = Tab.CHATS; chat = id; focus(msg);
        });
    }

    // ================================================================== friends & profiles
    private void openProfile(String name) {
        tab = Tab.FRIENDS; person = name; confirmRemove = null;
    }

    private void friends(Gfx g, Social s, int x, int y, int width, int height) {
        boolean narrow = width < 380;
        if (narrow) {
            if (person == null) friendList(g, s, x, y, width, height);
            else profileView(g, s, x, y, width, height, true);
            return;
        }
        int lw = Math.max(120, Math.min(190, width * 36 / 100));
        friendList(g, s, x, y, lw, height);
        g.fill(x + lw + 2, y, x + lw + 3, y + height, Ui.LINE);
        if (person == null) {
            String t = s.friends().isEmpty() ? "Add friends by their STClient username." : "Pick someone to see their profile.";
            int ty = y + height / 2 - 6;
            for (String l : Ui.wrap(g, t, width - lw - 16)) { g.text(l, x + lw + 6 + (width - lw - 6 - g.width(l)) / 2, ty, Ui.WEAK, false); ty += Ui.LINE_H; }
        } else profileView(g, s, x + lw + 8, y, width - lw - 8, height, false);
    }

    private void friendList(Gfx g, Social s, int x, int y, int width, int height) {
        int bw = g.width("Add") + 12;
        add.draw(im, x, y, width - bw - 2, 16);
        im.button("add-friend-go", x + width - bw, y, bw, 16, "Add", !add.text().trim().isEmpty(), Im.Style.NORMAL, this::addFriend);
        List<Model.Friend> in = new ArrayList<>(), on = new ArrayList<>(), off = new ArrayList<>(), out = new ArrayList<>();
        for (Model.Friend f : s.friends()) {
            if (f.kind.equals("incoming")) in.add(f);
            else if (f.kind.equals("outgoing")) out.add(f);
            else if (f.person.online()) on.add(f);
            else off.add(f);
        }
        int ly = y + 20, lh = height - 20, rowH = 24, secH = 13;
        int content = (in.isEmpty() ? 0 : secH + in.size() * rowH) + secH + on.size() * rowH + (off.isEmpty() ? 0 : secH + off.size() * rowH) + (out.isEmpty() ? 0 : secH + out.size() * rowH);
        int scroll = im.offset("friend-list", content - lh);
        im.scrollArea("friend-list", x, ly, x + width, ly + lh, Math.max(0, content - lh));
        im.clip(x, ly, x + width, ly + lh);
        int ry = ly - scroll;
        int[] idx = {0};
        ry = section(g, s, x, ry, width, "Friend requests", in, rowH, idx, ly, lh);
        ry = section(g, s, x, ry, width, "Online \u2014 " + on.size(), on, rowH, idx, ly, lh);
        if (on.isEmpty() && s.loaded()) { /* the heading alone says 0 */ }
        ry = section(g, s, x, ry, width, "Offline \u2014 " + off.size(), off, rowH, idx, ly, lh);
        section(g, s, x, ry, width, "Sent requests", out, rowH, idx, ly, lh);
        im.unclip();
        im.scrollbar(x + width, ly, ly + lh, scroll, content);
    }

    private int section(Gfx g, Social s, int x, int y, int width, String title, List<Model.Friend> list, int rowH, int[] idx, int ly, int lh) {
        if (list.isEmpty() && !title.startsWith("Online")) return y;
        g.text(Ui.trunc(g, title.toUpperCase(), width - 4), x + 2, y + 3, Ui.FAINT, false);
        y += 13;
        for (Model.Friend f : list) {
            int i = idx[0]++;
            if (y + rowH >= ly && y <= ly + lh) friendRow(g, s, f, i, x, y, width, rowH);
            y += rowH;
        }
        return y;
    }

    private void friendRow(Gfx g, Social s, Model.Friend f, int i, int x, int y, int width, int rowH) {
        Model.Person p = f.person;
        boolean sel = p.name.equalsIgnoreCase(person == null ? "" : person), hov = im.hover(x, y, x + width, y + rowH - 2);
        if (sel || hov) Ui.round(g, x, y, x + width - 4, y + rowH - 2, sel ? Ui.ROW_SEL : Ui.ROW_HOVER);
        Ui.avatar(g, p.id + ":" + p.avatarId, s.avatar(p.id, p.avatarId), p.name, x + 3, y + 3, 16);
        if (f.kind.equals("accepted")) {
            int dc = p.playing() ? Ui.ACCENT : p.online() ? ("away".equals(p.status) ? Ui.YELLOW : Ui.ACCENT) : 0xFF484F58;
            g.fill(x + 14, y + 14, x + 21, y + 21, Ui.PANEL);
            Ui.dot(g, x + 15, y + 15, dc);
        }
        int actions = 0;
        final String name = p.name;
        im.region("friend-" + i, x, y, x + width - 4, y + rowH - 2, b -> openProfile(name));
        if (f.kind.equals("incoming")) {
            int bx = x + width - 6 - 14;
            im.button("decline-" + i, bx, y + 4, 14, 14, "x", true, Im.Style.DANGER, () -> s.removeFriend(p, err -> say(err == null ? "Declined " + p.name : err, err == null ? Ui.WEAK : Ui.RED)));
            im.button("accept-" + i, bx - 16, y + 4, 14, 14, "\u2714", true, Im.Style.PRIMARY, () -> s.accept(p, err -> say(err == null ? p.name + " is now your friend" : err, err == null ? Ui.ACCENT : Ui.RED)));
            actions = 34;
        }
        int tw = width - 23 - 6 - actions;
        g.text(Ui.trunc(g, Ui.clean(p.name), tw), x + 23, y + 3, Ui.TEXT, false);
        String sub = f.kind.equals("incoming") ? "Wants to be friends" : f.kind.equals("outgoing") ? "Request sent" : p.customStatus.isEmpty() ? p.presence() : Ui.clean(p.customStatus);
        g.text(Ui.trunc(g, sub, tw), x + 23, y + 13, p.playing() ? Ui.ACCENT : Ui.FAINT, false);
    }

    private void addFriend() {
        Social s = Social.get();
        String n = add.text().trim();
        if (s == null || n.isEmpty()) return;
        s.addFriend(n, err -> { if (err == null) { add.set(""); say("Friend request sent to " + n, Ui.ACCENT); } else say(friendly(err), Ui.RED); });
    }

    private static String friendly(String err) {
        if (err == null) return "";
        if (err.contains("duplicate") || err.contains("23505")) return "You already sent a request or are friends";
        if (err.contains("row-level security") || err.contains("42501")) return "That user doesn't accept friend requests";
        return err;
    }

    private Model.Friend friendship(Social s, String name) {
        for (Model.Friend f : s.friends()) if (f.person.name.equalsIgnoreCase(name)) return f;
        return null;
    }

    private void profileView(Gfx g, Social s, int x, int y, int width, int height, boolean back) {
        final String name = person;
        JsonObject p = profiles.get(name.toLowerCase());
        if (p == null && !profileErrors.containsKey(name.toLowerCase())) {
            profiles.put(name.toLowerCase(), new JsonObject()); // loading marker
            s.profile(name, (v, err) -> {
                if (v != null) profiles.put(name.toLowerCase(), v);
                else { profiles.remove(name.toLowerCase()); profileErrors.put(name.toLowerCase(), err == null ? "Not found" : err); }
            });
            p = profiles.get(name.toLowerCase());
        }
        int cy = y;
        if (back) { im.button("profile-back", x, cy, 18, 16, "<", true, Im.Style.NORMAL, () -> person = null); cy += 22; }
        String err = profileErrors.get(name.toLowerCase());
        if (err != null) {
            g.text(Ui.trunc(g, err, width), x, cy + 4, Ui.RED, false);
            im.button("profile-retry", x, cy + 18, 50, 16, "Retry", true, Im.Style.NORMAL, () -> profileErrors.remove(name.toLowerCase()));
            return;
        }
        Model.Friend f = friendship(s, name);
        Model.Person fp = f == null ? null : f.person;
        String id = p == null ? "" : Json.str(p, "id");
        String avatarId = p == null ? "" : Json.str(p, "avatar_id");
        if (id.isEmpty() && fp != null) { id = fp.id; avatarId = fp.avatarId; }
        String shownName = p != null && !Json.str(p, "username").isEmpty() ? Json.str(p, "username") : fp != null ? fp.name : name;
        Ui.avatar(g, id + ":" + avatarId, s.avatar(id, avatarId), shownName, x, cy, 32);
        int tx = x + 38, tw = width - 38;
        g.text(Ui.trunc(g, Ui.clean(shownName), tw), tx, cy + 2, Ui.nameColor(shownName), true);
        JsonObject role = p == null ? new JsonObject() : Json.obj(p, "role");
        int ly = cy + 13;
        if (!Json.str(role, "name").isEmpty()) {
            String rn = Ui.clean(Json.str(role, "name"));
            int rc = parseColor(Json.str(role, "color"), Ui.BLUE);
            g.text(Ui.trunc(g, rn, tw), tx, ly, rc, false);
            ly += Ui.LINE_H;
        }
        Model.Person pres = p != null && p.size() > 0 ? new Model.Person(p) : fp;
        if (pres != null) g.text(Ui.trunc(g, pres.presence(), tw), tx, ly, pres.online() ? Ui.ACCENT : Ui.FAINT, false);
        cy += 38;
        if (p != null && p.size() == 0) { g.text("Loading profile...", x, cy, Ui.FAINT, false); cy += 14; }

        // actions
        Model.Person me = s.me();
        boolean self = me != null && me.name.equalsIgnoreCase(name);
        int bx = x, bh = 16;
        if (!self) {
            String kind = f == null ? "none" : f.kind;
            final Model.Person target = fp;
            if (kind.equals("incoming")) {
                bx += im.button("profile-accept", bx, cy, 0, bh, "Accept", true, Im.Style.PRIMARY, () -> s.accept(target, e -> say(e == null ? "You are now friends" : e, e == null ? Ui.ACCENT : Ui.RED))) + 4;
                bx += im.button("profile-decline", bx, cy, 0, bh, "Decline", true, Im.Style.NORMAL, () -> s.removeFriend(target, e -> say(e == null ? "Declined" : e, Ui.WEAK))) + 4;
            } else if (kind.equals("none")) {
                bx += im.button("profile-add", bx, cy, 0, bh, "Add friend", true, Im.Style.PRIMARY, () -> s.addFriend(name, e -> say(e == null ? "Friend request sent" : friendly(e), e == null ? Ui.ACCENT : Ui.RED))) + 4;
            }
            bx += im.button("profile-message", bx, cy, 0, bh, "Message", true, kind.equals("accepted") ? Im.Style.PRIMARY : Im.Style.NORMAL,
                    () -> s.startDm(name, (cid, e) -> { if (e != null) say(e, Ui.RED); else { tab = Tab.CHATS; chat = cid; focus(msg); } })) + 4;
            if (kind.equals("accepted") || kind.equals("outgoing")) {
                boolean armed = name.equals(confirmRemove) && System.currentTimeMillis() < confirmUntil;
                String label = kind.equals("outgoing") ? "Cancel request" : armed ? "Click again to remove" : "Remove friend";
                int need = g.width(label) + 12;
                if (bx + need > x + width) { bx = x; cy += bh + 4; }
                im.button("profile-remove", bx, cy, 0, bh, label, true, Im.Style.DANGER, () -> {
                    if (kind.equals("accepted") && !armed) { confirmRemove = name; confirmUntil = System.currentTimeMillis() + 4000; return; }
                    confirmRemove = null;
                    s.removeFriend(target, e -> say(e == null ? (kind.equals("outgoing") ? "Request cancelled" : "Removed " + name) : e, e == null ? Ui.WEAK : Ui.RED));
                });
            }
            cy += bh + 8;
        } else {
            g.text("This is you.", x, cy + 4, Ui.WEAK, false);
            cy += 18;
        }

        if (p == null || p.size() == 0) return;
        String custom = Ui.clean(Json.str(p, "custom_status"));
        int bottom = y + height;
        if (!custom.isEmpty()) {
            for (String l : Ui.wrap(g, "\u201c" + custom + "\u201d", width)) { if (cy + 9 > bottom) return; g.text(l, x, cy, 0xFFC9D1D9, false); cy += Ui.LINE_H; }
            cy += 4;
        }
        String about = Ui.clean(Json.str(p, "about"));
        if (!about.isEmpty()) {
            if (cy + 9 > bottom) return;
            g.text("ABOUT", x, cy, Ui.FAINT, false); cy += 11;
            for (String l : Ui.wrap(g, about, width)) { if (cy + 9 > bottom) return; g.text(l, x, cy, Ui.TEXT, false); cy += Ui.LINE_H; }
            cy += 4;
        }
        long joined = Time.parse(Json.str(p, "created_at"));
        if (joined > 0 && cy + 9 <= bottom) {
            String d = Json.str(p, "created_at").substring(0, 10);
            g.text(Ui.trunc(g, "Member since " + d, width), x, cy, Ui.FAINT, false);
            cy += 14;
        }
        int creations = Json.arr(p, "creations").size();
        if (creations > 0 && cy + 9 <= bottom) g.text(Ui.trunc(g, creations + (creations == 1 ? " published instance" : " published instances") + " in the Library", width), x, cy, Ui.FAINT, false);
    }

    private static int parseColor(String hex, int def) {
        try { if (hex.startsWith("#") && hex.length() == 7) return 0xFF000000 | Integer.parseInt(hex.substring(1), 16); } catch (NumberFormatException ignored) { }
        return def;
    }

    // ================================================================== settings
    private void settings(Gfx g, Social s, int x, int y, int width, int height) {
        int cw = Math.min(width - 8, 360), cx = x + (width - cw) / 2;
        int content = 330;
        int off = im.offset("settings", content - height);
        im.scrollArea("settings", x, y, x + width, y + height, Math.max(0, content - height));
        im.clip(x, y, x + width, y + height);
        int cy = y + 2 - off;
        Model.Person me = s.me();

        cy = heading(g, "ACCOUNT", cx, cy);
        String who = me == null ? "Loading..." : "Signed in as " + Ui.clean(me.name);
        g.text(Ui.trunc(g, who, cw), cx, cy, Ui.TEXT, false); cy += Ui.LINE_H;
        String how = s.session.source() == Session.Source.LAUNCHER ? "Through the STClient launcher" : "In Minecraft (saved on this computer, no password)";
        g.text(Ui.trunc(g, how, cw), cx, cy, Ui.FAINT, false); cy += 14;
        int bx = cx;
        if (me != null) { final String n = me.name; bx += im.button("my-profile", bx, cy, 0, 16, "My profile", true, Im.Style.NORMAL, () -> openProfile(n)) + 4; }
        bx += im.button("web-chat", bx, cy, 0, 16, "Web chat", true, Im.Style.NORMAL, () -> Ui.platform.openUrl("https://stclient.run.place/chat")) + 4;
        if (s.session.source() == Session.Source.OWN) {
            if (bx + g.width("Sign out") + 12 > cx + cw) { bx = cx; cy += 20; }
            im.button("sign-out", bx, cy, 0, 16, "Sign out", true, Im.Style.DANGER, () -> { s.signOut(); tab = Tab.CHATS; chat = null; person = null; });
        }
        cy += 26;

        cy = heading(g, "NOTIFICATIONS", cx, cy);
        cy += im.toggle("opt-popups", cx, cy, cw, "Pop-ups for messages and friend requests", s.config.notifications, () -> { s.config.notifications = !s.config.notifications; s.config.save(); });
        cy += im.toggle("opt-sound", cx, cy, cw, "Play a sound", s.config.sound, () -> { s.config.sound = !s.config.sound; s.config.save(); });
        cy += im.toggle("opt-badge", cx, cy, cw, "Unread count on the title screen button", s.config.badge, () -> { s.config.badge = !s.config.badge; s.config.save(); });
        cy += im.toggle("opt-ingame", cx, cy, cw, "Show pop-ups while playing", s.config.ingameToasts, () -> { s.config.ingameToasts = !s.config.ingameToasts; s.config.save(); });
        cy += 8;

        cy = heading(g, "PRIVACY", cx, cy);
        JsonObject pv = s.privacy();
        boolean friendsOnly = Json.bool(pv, "friends_only_messages");
        boolean share = !pv.has("share_server") || pv.get("share_server").isJsonNull() || Json.bool(pv, "share_server");
        boolean anyone = !"none".equals(Json.str(pv, "friend_requests"));
        cy += im.toggle("opt-friends-only", cx, cy, cw, "Only friends can message me", friendsOnly, () -> privacy(s, "friends_only_messages", new JsonPrimitive(!friendsOnly)));
        cy += im.toggle("opt-requests", cx, cy, cw, "Anyone can send me friend requests", anyone, () -> privacy(s, "friend_requests", new JsonPrimitive(anyone ? "none" : "anyone")));
        cy += im.toggle("opt-share", cx, cy, cw, "Friends can see which server I'm on", share, () -> privacy(s, "share_server", new JsonPrimitive(!share)));
        cy += 8;

        cy = heading(g, "SOCIAL", cx, cy);
        cy += im.toggle("opt-enabled", cx, cy, cw, "Social features (turn off to go fully offline)", true, () -> s.setEnabled(false));
        cy += 6;
        String live = s.conn() == Social.Conn.LIVE ? "live updates on" : s.liveError().isEmpty() ? "checking every minute" : "live updates unavailable, checking every minute";
        g.text(Ui.trunc(g, "STClient Social " + Social.VERSION + " \u00b7 " + live, cw), cx, cy, Ui.FAINT, false);
        im.unclip();
        im.scrollbar(x + width, y, y + height, off, content);
    }

    private int heading(Gfx g, String t, int x, int y) {
        g.text(t, x, y, Ui.FAINT, false);
        return y + 12;
    }

    private void privacy(Social s, String key, JsonElement v) {
        s.setPrivacy(key, v, e -> say(e == null ? "Saved" : "Not saved: " + e, e == null ? Ui.ACCENT : Ui.RED));
    }

    // ================================================================== input
    public boolean mouseClicked(double x, double y, int button) {
        TextField.focusRequest = null;
        String cid = Overlay.click(x, y);
        if (cid != null) { openChat(cid); return true; }
        boolean hit = im.click(x, y, button);
        focus(TextField.focusRequest);
        return hit;
    }

    public boolean mouseScrolled(double x, double y, double amount) { return im.scroll(x, y, amount); }

    public boolean keyPressed(int key, int mods) {
        for (TextField f : fields) if (f.focused()) {
            if (key == TextField.KEY_TAB && (f == user || f == pass)) { focus(f == user ? pass : user); return true; }
            if (key == 256) return false; // Esc still closes the screen
            if (f.keyPressed(key, mods)) return true;
        }
        if (key == TextField.KEY_TAB && tab == Tab.CHATS && chat != null) { focus(msg); return true; }
        return false;
    }

    public boolean charTyped(char c) {
        for (TextField f : fields) if (f.focused()) return f.charTyped(c);
        return false;
    }

    /** The screen closed: nothing is being read anymore. */
    public void removed() {
        Social s = Social.get();
        if (s != null && openedChat != null) s.open(null);
        openedChat = null;
        pass.set("");
    }
}
