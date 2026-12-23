package dev.stclient.social.ui;

import dev.stclient.social.Model;
import dev.stclient.social.Social;
import java.util.ArrayList;
import java.util.Iterator;
import java.util.List;

/** Pop-ups for new messages and friend requests (top right), and the title-screen badge. */
public final class Overlay {
    private Overlay() {}

    private static final class Toast { final Model.Notice n; final long born; int x1, y1, x2, y2; Toast(Model.Notice n) { this.n = n; born = System.currentTimeMillis(); } }
    private static final List<Toast> toasts = new ArrayList<>();
    private static final long SHOW = 5000, SLIDE = 220;
    /** When a pop-up was last drawn over gameplay (self-test). */
    public static volatile long lastGameplayPopup;
    /** Where it was drawn (self-test): left edge and screen width. */
    public static volatile int lastGameplayX, lastGameplayW, lastGameplayY;

    /** Pop-ups drawn over gameplay so far, and Minecraft's toast bottom when the last one was drawn (self-test). */
    public static volatile int gameplayPopupFrames, lastGameplayVanilla;

    // counted in frames, not milliseconds, so a slow PC (or a software-rendered test display) behaves the same
    private static volatile long frame, vanillaFrame = -10;
    private static volatile int vanillaBottom;
    /** Called while Minecraft draws each of its toasts, with the slot after it (slots are 32 px). */
    public static void vanillaToast(int slotEnd) {
        int b = slotEnd * 32;
        vanillaBottom = vanillaFrame != frame ? b : Math.max(vanillaBottom, b); // a new frame starts over
        vanillaFrame = frame;
    }
    /** How far down Minecraft's toasts reached in this or the last frame (0 when none show). */
    public static int vanillaToastsBottom() { return frame - vanillaFrame <= 1 ? vanillaBottom : 0; }

    /** Takes new notices from Social (plays the sound once per notice). */
    private static void poll(Social s, boolean showPopups) {
        Model.Notice n;
        while ((n = s.pollNotice()) != null) {
            if (s.config.sound) Ui.platform.sound("notify");
            if (showPopups && s.config.notifications) {
                toasts.add(new Toast(n));
                if (toasts.size() > 3) toasts.remove(0);
            }
        }
    }

    /**
     * Draws the pop-ups. `screen` is true on menus (title, social screen), false over gameplay, where the
     * "Show pop-ups while playing" setting applies.
     */
    public static void render(Gfx g, int w, int h, boolean screen) {
        Social s = Social.get();
        if (s == null || !s.config.enabled) return;
        poll(s, screen || s.config.ingameToasts);
        long now = System.currentTimeMillis();
        // below Minecraft's own toasts (advancements, recipes, tutorial), like they stack below each other
        frame++;
        int vb = vanillaToastsBottom();
        int tw = Math.min(170, w / 2 - 4), y = vb > 0 ? vb + 2 : 4;
        for (Iterator<Toast> it = toasts.iterator(); it.hasNext(); ) {
            Toast t = it.next();
            long age = now - t.born;
            if (age > SHOW + SLIDE) { it.remove(); continue; }
            double k = age < SLIDE ? age / (double) SLIDE : age > SHOW ? 1 - (age - SHOW) / (double) SLIDE : 1;
            k = 1 - Math.pow(1 - Math.max(0, Math.min(1, k)), 3); // ease out
            int th = 32;
            int x = w - 4 - (int) Math.round((tw + 4) * k) + 4;
            g.fill(x, y, x + tw, y + th, 0xF0161B22);
            Ui.border(g, x, y, x + tw, y + th, 0xFF30363D);
            g.fill(x, y + 1, x + 2, y + th - 1, t.n.conversation == null ? Ui.BLUE : Ui.ACCENT);
            Ui.avatar(g, t.n.avatarPersonId + ":" + t.n.avatarId, s.avatar(t.n.avatarPersonId, t.n.avatarId), t.n.title, x + 6, y + 8, 16);
            int textX = x + 27, textW = tw - 31;
            g.text(Ui.trunc(g, Ui.clean(t.n.title), textW), textX, y + 6, Ui.nameColor(t.n.title), true);
            g.text(Ui.trunc(g, Ui.clean(t.n.text).replace('\n', ' '), textW), textX, y + 18, 0xFFC9D1D9, false);
            t.x1 = x; t.y1 = y; t.x2 = x + tw; t.y2 = y + th;
            if (!screen) { lastGameplayPopup = now; lastGameplayX = x; lastGameplayW = w; lastGameplayY = y; lastGameplayVanilla = vb; gameplayPopupFrames++; }
            y += th + 4;
        }
    }

    /** A click on a message pop-up opens that chat: returns its conversation id. */
    public static String click(double x, double y) {
        for (Toast t : toasts) if (t.n.conversation != null && x >= t.x1 && x < t.x2 && y >= t.y1 && y < t.y2) { toasts.remove(t); return t.n.conversation; }
        return null;
    }

    // ------------------------------------------------------------------ badge
    private static int lastCount;
    private static long bumpAt;

    /** The unread badge on the STClient button's top-right corner. Hidden at 0. */
    public static void badge(Gfx g, int bx, int by, int bw) {
        Social s = Social.get();
        int n = s == null || !s.config.enabled || !s.config.badge ? 0 : s.badge();
        long now = System.currentTimeMillis();
        if (n > lastCount) bumpAt = now;
        lastCount = n;
        if (n <= 0) return;
        String label = n > 99 ? "99+" : String.valueOf(n);
        int pw = Math.max(11, g.width(label) + 6), ph = 11;
        int right = bx + bw + 3, top = by - 4;
        long age = now - bumpAt;
        if (age < 700) {
            // a soft ring that grows and fades when the count goes up
            int grow = (int) (age / 140) + 1;
            int a = (int) (0x90 * (1 - age / 700.0));
            Ui.border(g, right - pw - grow, top - grow, right + grow, top + ph + grow, (a << 24) | 0xE5484D);
        }
        Ui.round(g, right - pw, top, right, top + ph, 0xFFE5484D);
        Ui.round(g, right - pw + 1, top + 1, right - 1, top + ph - 1, 0xFFE5484D);
        g.fill(right - pw + 2, top + 1, right - 2, top + 2, 0x40FFFFFF);
        g.text(label, right - pw + (pw - g.width(label)) / 2 + 1, top + 2, 0xFFFFFFFF, false);
    }

    /** Text shown when hovering the title-screen button. */
    public static String tooltip() {
        Social s = Social.get();
        if (s == null) return "STClient Social";
        if (!s.config.enabled) return "STClient Social (off)";
        if (s.conn() == Social.Conn.SIGNED_OUT) return "STClient Social: sign in to chat with friends";
        int m = s.unreadMessages(), r = s.pendingRequests();
        if (m == 0 && r == 0) return "STClient Social: no new messages";
        StringBuilder b = new StringBuilder("STClient Social: ");
        if (m > 0) b.append(m).append(m == 1 ? " unread message" : " unread messages");
        if (m > 0 && r > 0) b.append(", ");
        if (r > 0) b.append(r).append(r == 1 ? " friend request" : " friend requests");
        return b.toString();
    }
}
