package dev.stclient.social.ui;

import dev.stclient.social.Http;
import dev.stclient.social.Model;
import dev.stclient.social.Social;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.Paths;
import java.util.ArrayList;
import java.util.List;

/**
 * In-game self-test, only when started with -Dstclient.social.selftest=<folder> (never in normal play).
 * Walks through the title screen at every GUI scale and the social screen's views, checks layout,
 * sends and receives messages against the fake backend, saves screenshots and a report, then quits.
 */
public final class SelfTest {
    public interface Hooks {
        void screenshot(Path file);
        void setGuiScale(int scale);
        int maxGuiScale();
        void openTitle();
        void openSocial();
        /** The social screen's UI when it is open, else null. */
        SocialUi socialUi();
        /** Widgets on the title screen: {x, y, w, h, kind} with kind 1 = STClient button, 2 = Realms. */
        List<int[]> titleWidgets();
        int[] screenSize();
        /** True while Minecraft shows its loading screen over everything. */
        boolean loading();
        void quit();
        /** Whether Minecraft lets typed characters through right now (26.x gates them; older versions always do). */
        default boolean textInputOn() { return true; }
        /** Real input through Minecraft's current screen, like a player's. Defaults talk to the UI directly. */
        default void screenType(String text) { SocialUi u = socialUi(); if (u != null) for (char c : text.toCharArray()) u.charTyped(c); }
        /** "enter" or "backspace", with this game version's own key codes. */
        default void screenKey(String key) { SocialUi u = socialUi(); if (u != null) u.keyPressed(key.equals("enter") ? TextField.KEY_ENTER : TextField.KEY_BACKSPACE, 0); }
        default void screenClick(double x, double y) { SocialUi u = socialUi(); if (u != null) u.mouseClicked(x, y, 0); }
        /** True when screenType/screenKey/screenClick go through Minecraft's own input like a player's. */
        default boolean realInput() { return false; }
        /** A singleplayer world (only the versions that support it in the test). */
        default boolean worldSupported() { return false; }
        /** Shows one of Minecraft's own toasts (top right). */
        default void vanillaToast() { }
        /** Creates and joins a fresh world step by step; call every tick until true. */
        default boolean playWorld() { return false; }
        /** Closes any screen, back to playing. */
        default void playOn() { }
        default boolean screenOpen() { return true; }
        default void openPause() { }
        default boolean pauseOpen() { return false; }
        /** Widgets on the pause menu: {x, y, w, h, kind} with kind 1 = STClient button. */
        default List<int[]> pauseWidgets() { return java.util.Collections.emptyList(); }
        /** Clicks the STClient button on the pause menu; false if it is not there. */
        default boolean pressPauseButton() { return false; }
    }

    public static Hooks hooks;
    private static int worldTicks, popupFramesBefore;
    private static final String DIR = System.getProperty("stclient.social.selftest");
    private static final List<String> report = new ArrayList<>();
    private static int failures, step, wait, ticks;
    private static int scale;
    private static List<Integer> scales;
    private static int badgeBefore;
    /** Every-button pass: the views to visit, and the buttons of the current view still to press. */
    private static final String[] VIEWS = {"chats", "chat", "friends", "profile", "settings"};
    private static final String[] SKIP = {"sign-out", "profile-remove", "decline-", "profile-decline", "opt-enabled", "web-chat"};
    private static int view, pressed;
    private static List<String> toPress = new ArrayList<>();
    private static String pressing;
    /** Text recorded on the last social-screen frame (set by the adapter's screen). */
    public static volatile Recorder lastFrame;

    public static boolean active() { return DIR != null && !DIR.isEmpty(); }

    private static void log(String s) { report.add(s); Social.log("selftest: " + s); }
    private static void check(boolean ok, String what) { log((ok ? "PASS " : "FAIL ") + what); if (!ok) failures++; }
    private static void shot(String name) { hooks.screenshot(Paths.get(DIR, name + ".png")); log("screenshot " + name + ".png"); }

    private static void checkTitle() {
        List<int[]> ws = hooks.titleWidgets();
        int[] size = hooks.screenSize();
        int[] ours = null, realms = null;
        for (int[] w : ws) { if (w[4] == 1) ours = w; if (w[4] == 2) realms = w; }
        check(ours != null, "scale " + scale + ": STClient button on the title screen (" + size[0] + "x" + size[1] + ")");
        if (ours == null) return;
        // a square logo button right after vanilla's icon buttons, with that row centered on the screen
        check(ours[2] == ours[3], "scale " + scale + ": square icon button");
        boolean iconRow = false;
        int left = ours[0], right = ours[0] + ours[2], gapL = 99, gapR = 99;
        for (int[] w : ws) {
            if (w == ours || w[1] != ours[1]) continue;
            left = Math.min(left, w[0]); right = Math.max(right, w[0] + w[2]);
            if (w[2] == w[3]) iconRow = true;
            if (w[0] + w[2] <= ours[0]) gapL = Math.min(gapL, ours[0] - (w[0] + w[2]));
            if (w[0] >= ours[0] + ours[2]) gapR = Math.min(gapR, w[0] - (ours[0] + ours[2]));
        }
        check(iconRow, "scale " + scale + ": in the row of small icon buttons");
        check(gapL <= 6, "scale " + scale + ": right next to the button on its left");
        check(Math.abs((left + right) - size[0]) <= 2, "scale " + scale + ": icon row centered (" + left + ".." + right + " of " + size[0] + ")");
        int overlaps = 0;
        for (int i = 0; i < ws.size(); i++) for (int j = i + 1; j < ws.size(); j++) {
            int[] a = ws.get(i), b = ws.get(j);
            if (a[1] >= size[1] - 12 || b[1] >= size[1] - 12) continue; // the copyright line
            if (a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]) { overlaps++; log("  widgets overlap: " + str(a) + " / " + str(b)); }
        }
        check(overlaps == 0, "scale " + scale + ": no buttons overlap");
        StringBuilder all = new StringBuilder();
        for (int[] w : ws) all.append(' ').append(str(w));
        log("  title buttons:" + all);
        int off = 0;
        for (int[] w : ws) if (w[1] < size[1] - 12 && (w[0] < 0 || w[1] < 0 || w[0] + w[2] > size[0] || w[1] + w[3] > size[1] - 10)) { off++; log("  off screen or on the copyright line: " + str(w)); }
        check(off == 0, "scale " + scale + ": every button fits on the screen");
    }
    private static String str(int[] w) { return "[" + w[0] + "," + w[1] + " " + w[2] + "x" + w[3] + " kind " + w[4] + "]"; }
    private static boolean overlaps(int[] a, int[] b) { return a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]; }

    private static void checkText(String what) {
        Recorder r = lastFrame;
        if (r == null) { check(false, what + ": screen drew nothing"); return; }
        int[] size = hooks.screenSize();
        List<String> p = r.problems(size[0], size[1]);
        for (String x : p) log("  " + x);
        check(p.isEmpty(), what + ": no text over other text (" + r.texts.size() + " texts)");
    }

    private static void post(String path, String body) {
        String base = System.getProperty("stclient.social.url");
        if (base == null || !base.startsWith("http://127.0.0.1")) return; // only ever the local fake backend
        new Thread(() -> { try { Http.request("POST", base + path, null, body); } catch (IOException e) { log("fake backend: " + e); } }).start();
    }

    /** Called every client tick. */
    public static void tick() {
        if (!active() || hooks == null) return;
        ticks++;
        if (ticks > 20 * 60 * 12) { check(false, "finished in time (stuck at step " + step + ")"); finish(); return; }
        if (wait > 0) { wait--; return; }
        Social s = Social.get();
        SocialUi ui = hooks.socialUi();
        switch (step) {
            case 0: // wait for the title screen and the social data
                if (hooks.loading() || hooks.titleWidgets().isEmpty() || s == null || !s.loaded()) { if (ticks % 100 == 0) log("waiting... conn=" + (s == null ? "-" : s.conn())); return; }
                check(s.conn() == Social.Conn.LIVE, "signed in from the launcher session and live (" + s.conn() + ")");
                if (System.getProperty("stclient.social.selftest", "").contains("modmenu")) {
                    boolean mm;
                    try { Class.forName("com.terraformersmc.modmenu.ModMenu"); mm = true; } catch (ClassNotFoundException e) { mm = false; }
                    check(mm, "Mod Menu is installed next to STClient Social");
                }
                scales = new ArrayList<>();
                for (int i = 1; i <= hooks.maxGuiScale(); i++) scales.add(i);
                scales.add(0);
                step = 1; break;
            case 1: // title screen at every scale
                if (scales.isEmpty()) { step = 3; break; }
                scale = scales.remove(0);
                hooks.setGuiScale(scale);
                hooks.openTitle(); // a fresh title screen, without its fade-in
                wait = 10; step = 2; break;
            case 2:
                checkTitle();
                shot("title-scale-" + (scale == 0 ? "auto" : scale));
                step = 1; break;
            case 3: // the social screen at each scale and view
                scales = new ArrayList<>();
                for (int i = hooks.maxGuiScale(); i >= 1; i--) scales.add(i);
                step = 4; break;
            case 4:
                if (scales.isEmpty()) { step = 10; break; }
                scale = scales.remove(0);
                hooks.setGuiScale(scale);
                hooks.openSocial();
                wait = 6; step = 5; break;
            case 5:
                if (ui == null) { check(false, "social screen opens"); step = 4; break; }
                ui.tab = SocialUi.Tab.CHATS;
                wait = 3; step = 6; break;
            case 6:
                checkText("scale " + scale + " chats");
                shot("social-scale-" + scale + "-chats");
                check(ui.im.clickId("chat-0"), "scale " + scale + ": a chat can be opened");
                wait = 25; step = 7; break;
            case 7:
                checkText("scale " + scale + " chat view");
                shot("social-scale-" + scale + "-chat");
                ui.tab = SocialUi.Tab.FRIENDS;
                wait = 3; step = 8; break;
            case 8:
                ui.im.clickId("friend-0");
                wait = 25; step = 81; break;
            case 81:
                checkText("scale " + scale + " friends/profile");
                shot("social-scale-" + scale + "-friends");
                ui.tab = SocialUi.Tab.SETTINGS;
                wait = 3; step = 9; break;
            case 9:
                checkText("scale " + scale + " settings");
                shot("social-scale-" + scale + "-settings");
                step = 4; break;
            case 10: // send a message from Minecraft
                hooks.setGuiScale(2);
                hooks.openSocial();
                wait = 6; step = 11; break;
            case 11:
                if (ui == null) { check(false, "social screen opens"); step = 20; break; }
                ui.tab = SocialUi.Tab.CHATS;
                wait = 2; step = 12; break;
            case 12:
                ui.im.clickId("chat-0");
                wait = 20; step = 13; break;
            case 13:
                hooks.screenType("hello from Minecraftx");
                hooks.screenKey("backspace");
                check(ui.msg.text().equals("hello from Minecraft"), "typing and Backspace reach the message box (\"" + ui.msg.text() + "\")");
                hooks.screenKey("enter");
                wait = 40; step = 14; break;
            case 14: {
                boolean found = false;
                for (Model.Conversation c : s.conversations()) for (Model.Message m : s.messages(c.id)) if (m.body.equals("hello from Minecraft") && !m.pending) found = true;
                check(found, "a message typed in Minecraft is sent and confirmed by the server");
                shot("social-sent");
                step = 30; break;
            }
            case 30: // typed characters must reach the screen (26.x only lets them through with text input on)
                hooks.openSocial();
                wait = 6; step = 31; break;
            case 31:
                check(hooks.textInputOn(), "Minecraft lets typed characters through while the social screen is open");
                view = 0; pressed = 0;
                step = 32; break;
            case 32: // open a view fresh, then list its buttons
                if (view >= VIEWS.length) { check(pressed > 20, "pressed every button on every view (" + pressed + ")"); step = 38; break; }
                openView(ui); wait = 25; step = 33; break;
            case 33:
                if (ui == null) { check(false, "social screen opens"); step = 20; break; }
                toPress = new ArrayList<>();
                for (String id : ui.im.drawnIds) if (!toPress.contains(id) && !skipped(id)) toPress.add(id);
                log("view " + VIEWS[view] + ": " + toPress.size() + " buttons " + toPress);
                step = 34; break;
            case 38: // Esc closes the screen too
                hooks.openSocial(); wait = 6; step = 39; break;
            case 39:
                if (hooks.realInput()) { hooks.screenKey("escape"); }
                wait = 6; step = 37; break;
            case 37:
                if (hooks.realInput()) check(hooks.socialUi() == null, "Esc closes the screen");
                step = 40; break;
            case 40: // signed out: the screen sends you to the launcher, and the launcher's session is picked up by itself
                s.signOut();
                hooks.openSocial();
                wait = 30; step = 42; break;
            case 42: {
                check(s.conn() == Social.Conn.SIGNED_OUT, "signed out (" + s.conn() + ")");
                Recorder r = lastFrame;
                boolean says = false;
                if (r != null) for (Recorder.Text t : r.texts) if (t.s.contains("STClient launcher")) says = true;
                check(says, "signed out, the screen says to sign in in the STClient launcher");
                check(ui != null && !ui.im.drawnIds.contains("field-username") && !ui.im.drawnIds.contains("field-password"), "no username or password box in Minecraft");
                shot("signed-out");
                // what the launcher does when you sign in there: write a fresh session into the game folder
                try {
                    java.nio.file.Path f = Paths.get("config", "stclient", "launcher-session.json");
                    Files.setLastModifiedTime(f, java.nio.file.attribute.FileTime.fromMillis(System.currentTimeMillis()));
                } catch (IOException e) { check(false, "launcher session file (" + e + ")"); }
                wait = 160; step = 43; break;
            }
            case 43:
                check(s.conn() == Social.Conn.LIVE, "signing in in the launcher connects the game by itself (" + s.conn() + ")");
                step = 20; break;
            case 34: // press the next button of this view at its place on screen
                if (toPress.isEmpty()) { view++; step = 32; break; }
                pressing = toPress.remove(0);
                openView(ui); wait = 25; step = 35; break;
            case 35: {
                SocialUi u = hooks.socialUi();
                int i = u == null ? -1 : u.im.drawnIds.indexOf(pressing);
                if (i < 0) { log("  " + VIEWS[view] + ": " + pressing + " not drawn after reopening (skipped)"); step = 34; break; }
                int[] r = u.im.drawnRects.get(i);
                try {
                    hooks.screenClick((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0);
                    pressed++;
                } catch (Throwable t) { check(false, VIEWS[view] + ": button " + pressing + " works (" + t + ")"); }
                wait = 8; step = 36; break;
            }
            case 36: // the screen must still draw after the press; the × must close it
                if (pressing.equals("close")) check(hooks.socialUi() == null, VIEWS[view] + ": the × button closes the screen");
                else if (hooks.socialUi() != null && lastFrame == null) check(false, VIEWS[view] + ": screen still draws after " + pressing);
                step = 34; break;
            case 20: // a message arrives while on the title screen: badge + pop-up
                hooks.openTitle();
                badgeBefore = s.badge();
                post("/_test/incoming", "{\"from\":\"Carol\",\"group\":true,\"body\":\"come see the castle!\"}");
                post("/_test/request", "{\"from\":\"Bob\"}");
                wait = 30; step = 21; break;
            case 21:
                check(s.badge() == badgeBefore + 2, "badge counts the new message and the friend request (" + badgeBefore + " -> " + s.badge() + ")");
                shot("title-badge-and-popup");
                step = 22; break;
            case 22: // singleplayer: make a world and play in it
                if (!hooks.worldSupported()) { finish(); break; }
                log("singleplayer world");
                worldTicks = 0; step = 23; break;
            case 23:
                if (hooks.playWorld()) { wait = 100; step = 24; break; }
                if (++worldTicks > 20 * 180) { check(false, "a singleplayer world loads"); finish(); }
                break;
            case 24: // Minecraft's own toast first: the hook must see where it ends
                check(true, "a singleplayer world loads");
                hooks.playOn();
                s.config.enabled = true; s.config.notifications = true; s.config.ingameToasts = true; // the button round toggles these
                hooks.vanillaToast();
                worldTicks = 0; step = 241; break;
            case 241:
                if (Overlay.vanillaToastsBottom() == 0 && ++worldTicks < 20 * 60) { if (worldTicks % 40 == 0) hooks.vanillaToast(); break; }
                check(Overlay.vanillaToastsBottom() > 0, "STClient sees where Minecraft's own toasts end (y " + Overlay.vanillaToastsBottom() + ")");
                post("/_test/incoming", "{\"from\":\"Alex\",\"body\":\"you in a world?\"}");
                worldTicks = 0; popupFramesBefore = Overlay.gameplayPopupFrames; step = 25; break;
            case 25: { // a message while playing: our pop-up, below Minecraft's toast
                boolean shown = Overlay.gameplayPopupFrames > popupFramesBefore + 2;
                if (!shown) {
                    if (worldTicks % 40 == 0) hooks.vanillaToast(); // keep Minecraft's toast up (it lasts 5 s) until ours shows
                    if (++worldTicks < 20 * 60) break; // the message can take a moment while the world settles
                }
                check(!hooks.screenOpen(), "playing, no screen open");
                check(shown, "a message pop-up shows while playing");
                log("  Minecraft's toasts reached y " + Overlay.lastGameplayVanilla + ", the pop-up started at y " + Overlay.lastGameplayY);
                check(!shown || Overlay.lastGameplayVanilla > 0, "Minecraft's own toast was showing next to it");
                check(!shown || Overlay.lastGameplayY >= Overlay.lastGameplayVanilla, "the pop-up stacks below Minecraft's own toasts (y " + Overlay.lastGameplayY + ", toasts to " + Overlay.lastGameplayVanilla + ")");
                shot("world-popup");
                step = 251; break;
            }
            case 251:
                hooks.openPause();
                wait = 20; step = 26; break;
            case 26: { // the pause menu: our button is there and overlaps nothing (Mod Menu adds buttons there too)
                check(hooks.pauseOpen(), "the pause menu opens");
                List<int[]> ws = hooks.pauseWidgets();
                int[] ours = null;
                StringBuilder all = new StringBuilder();
                for (int[] w : ws) { if (w[4] == 1) ours = w; all.append(' ').append(str(w)); }
                log("  pause buttons:" + all);
                check(ours != null, "the STClient button is on the pause menu");
                int hits = 0;
                int[] scr = hooks.screenSize();
                if (ours != null) {
                    for (int[] w : ws) if (w != ours && overlaps(ours, w)) { hits++; log("  overlaps " + str(w)); }
                    check(ours[0] >= 0 && ours[1] >= 0 && ours[0] + ours[2] <= scr[0] && ours[1] + ours[3] <= scr[1], "the pause button is on screen");
                }
                check(hits == 0, "the pause button overlaps nothing");
                shot("world-pause");
                check(hooks.pressPauseButton(), "click the STClient button on the pause menu");
                wait = 10; step = 27; break;
            }
            case 27:
                check(ui != null || hooks.socialUi() != null, "it opens STClient Social in-game");
                shot("world-social");
                if (lastFrame != null && hooks.socialUi() != null) clickDrawn(hooks.socialUi(), "close");
                wait = 10; step = 28; break;
            case 28:
                check(hooks.socialUi() == null && hooks.pauseOpen(), "the \u00d7 goes back to the pause menu");
                hooks.playOn();
                wait = 10; step = 29; break;
            case 29:
                check(!hooks.screenOpen(), "back to playing");
                finish(); break;
            default:
        }
    }

    /** Clicks a drawn region at its place on screen through Minecraft's real screen input. */
    private static boolean clickDrawn(SocialUi u, String id) {
        if (u == null) return false;
        int i = u.im.drawnIds.indexOf(id);
        if (i < 0) return false;
        int[] r = u.im.drawnRects.get(i);
        hooks.screenClick((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0);
        return true;
    }

    private static boolean skipped(String id) { for (String k : SKIP) if (id.startsWith(k)) return true; return false; }

    /** Opens the social screen fresh on the current view of the every-button pass. */
    private static void openView(SocialUi old) {
        hooks.openSocial();
        SocialUi u = hooks.socialUi();
        if (u == null) return;
        switch (VIEWS[view]) {
            case "chats": case "chat": u.tab = SocialUi.Tab.CHATS; break;
            case "friends": case "profile": u.tab = SocialUi.Tab.FRIENDS; break;
            default: u.tab = SocialUi.Tab.SETTINGS;
        }
        pendingOpen = VIEWS[view].equals("chat") ? "chat-0" : VIEWS[view].equals("profile") ? "friend-0" : null;
    }
    /** A row to open once the fresh screen has drawn (its hit regions exist only after a frame). */
    public static String pendingOpen;
    /** Called after each social-screen frame by the adapter screen through lastFrame updates. */
    static void afterFrame(SocialUi u) {
        if (pendingOpen != null && u.im.clickId(pendingOpen)) pendingOpen = null;
    }

    private static void finish() {
        log(failures == 0 ? "ALL PASSED" : failures + " FAILED");
        try { Files.write(Paths.get(DIR, "report.txt"), String.join("\n", report).concat("\n").getBytes(StandardCharsets.UTF_8)); } catch (IOException e) { Social.log("report: " + e); }
        step = 99;
        hooks.quit();
    }
}
