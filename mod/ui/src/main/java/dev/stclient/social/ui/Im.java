package dev.stclient.social.ui;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

/**
 * Immediate-mode helpers: each frame the screen draws everything and registers what can be clicked or
 * scrolled; input is matched against the regions from the frame the player saw.
 */
public final class Im {
    public interface Click { void run(int button); }
    private static final class Hit { final int x1, y1, x2, y2; final Click c; final String id; Hit(int a, int b, int cc, int d, Click e, String id) { x1 = a; y1 = b; x2 = cc; y2 = d; c = e; this.id = id; } }
    private static final class Scroll { final int x1, y1, x2, y2; final String id; final int max; Scroll(int a, int b, int c, int d, String id, int max) { x1 = a; y1 = b; x2 = c; y2 = d; this.id = id; this.max = max; } }

    public Gfx g;
    public int mx = -1, my = -1;
    private List<Hit> hits = new ArrayList<>(), nextHits = new ArrayList<>();
    private List<Scroll> scrolls = new ArrayList<>(), nextScrolls = new ArrayList<>();
    private final Map<String, Integer> offsets = new HashMap<>();
    /** Clip rectangle in force while registering (so hidden rows cannot be clicked). */
    private int cx1 = Integer.MIN_VALUE, cy1 = Integer.MIN_VALUE, cx2 = Integer.MAX_VALUE, cy2 = Integer.MAX_VALUE;
    /** For tests: the id of every clickable region drawn this frame, with its rectangle. */
    public final List<String> drawnIds = new ArrayList<>();
    public final List<int[]> drawnRects = new ArrayList<>();

    public void begin(Gfx g, int mx, int my) {
        this.g = g; this.mx = mx; this.my = my;
        nextHits = new ArrayList<>(); nextScrolls = new ArrayList<>();
        drawnIds.clear(); drawnRects.clear();
        cx1 = cy1 = Integer.MIN_VALUE; cx2 = cy2 = Integer.MAX_VALUE;
    }
    public void end() { hits = nextHits; scrolls = nextScrolls; }

    public void clip(int x1, int y1, int x2, int y2) { g.clip(x1, y1, x2, y2); cx1 = x1; cy1 = y1; cx2 = x2; cy2 = y2; }
    public void unclip() { g.unclip(); cx1 = cy1 = Integer.MIN_VALUE; cx2 = cy2 = Integer.MAX_VALUE; }

    public boolean hover(int x1, int y1, int x2, int y2) {
        return mx >= x1 && mx < x2 && my >= y1 && my < y2 && mx >= cx1 && mx < cx2 && my >= cy1 && my < cy2;
    }

    /** Makes a rectangle clickable (later registrations win where they overlap). */
    public void region(String id, int x1, int y1, int x2, int y2, Click c) {
        int a = Math.max(x1, cx1), b = Math.max(y1, cy1), cc = Math.min(x2, cx2), d = Math.min(y2, cy2);
        if (a >= cc || b >= d) return;
        nextHits.add(new Hit(a, b, cc, d, c, id));
        drawnIds.add(id);
        drawnRects.add(new int[]{a, b, cc, d});
    }

    public boolean click(double x, double y, int button) {
        for (int i = hits.size() - 1; i >= 0; i--) {
            Hit h = hits.get(i);
            if (x >= h.x1 && x < h.x2 && y >= h.y1 && y < h.y2) { h.c.run(button); return true; }
        }
        return false;
    }

    /** Clicks a region by id (self-test). */
    public boolean clickId(String id) {
        for (int i = hits.size() - 1; i >= 0; i--) if (hits.get(i).id.equals(id)) { hits.get(i).c.run(0); return true; }
        return false;
    }

    // ------------------------------------------------------------------ scrolling
    /** The scroll offset of an area, clamped to 0..max. */
    public int offset(String id, int max) {
        int o = offsets.containsKey(id) ? offsets.get(id) : 0;
        o = Math.max(0, Math.min(o, Math.max(0, max)));
        offsets.put(id, o);
        return o;
    }
    public void setOffset(String id, int v) { offsets.put(id, v); }
    public void scrollArea(String id, int x1, int y1, int x2, int y2, int max) { nextScrolls.add(new Scroll(x1, y1, x2, y2, id, max)); }
    public boolean scroll(double x, double y, double amount) {
        for (int i = scrolls.size() - 1; i >= 0; i--) {
            Scroll s = scrolls.get(i);
            if (x >= s.x1 && x < s.x2 && y >= s.y1 && y < s.y2) {
                int o = offsets.containsKey(s.id) ? offsets.get(s.id) : 0;
                offsets.put(s.id, Math.max(0, Math.min(s.max, o - (int) Math.round(amount * 20))));
                return true;
            }
        }
        return false;
    }

    /** A thin scrollbar on the right of an area (content taller than the view). */
    public void scrollbar(int x2, int y1, int y2, int offset, int content) {
        int view = y2 - y1;
        if (content <= view) return;
        int th = Math.max(12, view * view / content);
        int ty = y1 + (int) ((long) (view - th) * offset / Math.max(1, content - view));
        g.fill(x2 - 3, y1, x2 - 1, y2, 0x20FFFFFF);
        g.fill(x2 - 3, ty, x2 - 1, ty + th, 0x90FFFFFF);
    }

    // ------------------------------------------------------------------ widgets
    public enum Style { NORMAL, PRIMARY, DANGER, QUIET }

    /** A button sized to fit its label (minimum `w`); returns its width. */
    public int button(String id, int x, int y, int w, int h, String label, boolean enabled, Style st, Runnable onClick) {
        int bw = Math.max(w, g.width(label) + 12);
        boolean hov = enabled && hover(x, y, x + bw, y + h);
        int bg;
        switch (st) {
            case PRIMARY: bg = enabled ? (hov ? 0xFF2EA043 : Ui.ACCENT_DARK) : 0xFF1F3A27; break;
            case DANGER: bg = enabled ? (hov ? 0xFFDA3633 : 0xFF8E1F1F) : 0xFF3A1F1F; break;
            case QUIET: bg = hov ? 0x30FFFFFF : 0x00000000; break;
            default: bg = enabled ? (hov ? 0xFF3A424C : 0xFF262C34) : 0xFF1C2128;
        }
        Ui.round(g, x, y, x + bw, y + h, bg);
        if (st != Style.QUIET) Ui.border(g, x, y, x + bw, y + h, hov ? 0x60FFFFFF : 0x30FFFFFF);
        String t = Ui.trunc(g, label, bw - 6);
        g.text(t, x + (bw - g.width(t)) / 2, y + (h - 8) / 2, enabled ? Ui.TEXT : Ui.FAINT, st != Style.QUIET);
        if (enabled) region(id, x, y, x + bw, y + h, b -> { if (b == 0) { Ui.platform.sound("click"); onClick.run(); } });
        return bw;
    }

    /** A checkbox row: box + label; returns the height used. */
    public int toggle(String id, int x, int y, int w, String label, boolean on, Runnable onClick) {
        boolean hov = hover(x, y, x + w, y + 12);
        if (hov) g.fill(x - 2, y - 1, x + w, y + 12, 0x18FFFFFF);
        Ui.round(g, x, y + 1, x + 10, y + 11, on ? Ui.ACCENT_DARK : 0xFF262C34);
        Ui.border(g, x, y + 1, x + 10, y + 11, on ? Ui.ACCENT : 0x60FFFFFF);
        if (on) { g.fill(x + 2, y + 5, x + 4, y + 8, 0xFFFFFFFF); g.fill(x + 4, y + 7, x + 5, y + 9, 0xFFFFFFFF); g.fill(x + 5, y + 6, x + 6, y + 8, 0xFFFFFFFF); g.fill(x + 6, y + 4, x + 7, y + 7, 0xFFFFFFFF); g.fill(x + 7, y + 3, x + 8, y + 5, 0xFFFFFFFF); }
        g.text(Ui.trunc(g, label, w - 16), x + 15, y + 2, Ui.TEXT, false);
        region(id, x - 2, y - 1, x + w, y + 12, b -> { if (b == 0) { Ui.platform.sound("click"); onClick.run(); } });
        return 14;
    }
}
