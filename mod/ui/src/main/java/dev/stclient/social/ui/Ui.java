package dev.stclient.social.ui;

import java.util.ArrayList;
import java.util.List;

/** Colors and text helpers shared by every screen. */
public final class Ui {
    private Ui() {}

    public static Platform platform;

    private static byte[] logo;
    /** The STClient logo PNG (64x64) from the mod jar. Mods without Fabric API can't use resource packs, so screens draw it from these bytes. */
    public static synchronized byte[] logoPng() {
        if (logo == null) {
            try (java.io.InputStream in = Ui.class.getResourceAsStream("/assets/stclient_social/textures/gui/logo64.png")) {
                java.io.ByteArrayOutputStream b = new java.io.ByteArrayOutputStream();
                byte[] buf = new byte[8192];
                int n;
                while (in != null && (n = in.read(buf)) > 0) b.write(buf, 0, n);
                logo = b.toByteArray();
            } catch (java.io.IOException e) { logo = new byte[0]; }
        }
        return logo;
    }

    // STClient's dark theme, the same as the launcher
    public static final int BG = 0xF00D1117, PANEL = 0xF5161B22, SIDE = 0xF5111720, LINE = 0xFF30363D, ROW_HOVER = 0x30FFFFFF, ROW_SEL = 0x503FB950;
    public static final int TEXT = 0xFFE6EDF3, WEAK = 0xFF8B949E, FAINT = 0xFF6E7681;
    public static final int ACCENT = 0xFF3FB950, ACCENT_DARK = 0xFF238636, RED = 0xFFE5484D, YELLOW = 0xFFD29922, BLUE = 0xFF58A6FF;
    public static final int LINE_H = 10;

    /** A steady color per name (like the launcher's chat names). */
    public static int nameColor(String name) {
        int[] c = {0xFF58A6FF, 0xFF3FB950, 0xFFD29922, 0xFFDB61A2, 0xFFA371F7, 0xFF39C5CF, 0xFFF0883E, 0xFF7EE787};
        int h = 0;
        for (int i = 0; i < name.length(); i++) h = h * 31 + Character.toLowerCase(name.charAt(i));
        return c[Math.floorMod(h, c.length)];
    }

    /** Cuts text to fit, ending with "..." when cut. */
    public static String trunc(Gfx g, String s, int maxW) {
        if (s == null) return "";
        if (g.width(s) <= maxW) return s;
        String dots = "...";
        int dw = g.width(dots);
        int lo = 0, hi = s.length();
        while (lo < hi) { int mid = (lo + hi + 1) / 2; if (g.width(s.substring(0, mid)) + dw <= maxW) lo = mid; else hi = mid - 1; }
        return lo == 0 ? (dw <= maxW ? dots : "") : s.substring(0, lo).trim() + dots;
    }

    /** Word-wraps text into lines no wider than maxW (long words are broken). */
    public static List<String> wrap(Gfx g, String s, int maxW) {
        List<String> out = new ArrayList<>();
        if (maxW < 8) { out.add(s); return out; }
        for (String para : s.replace("\r", "").split("\n", -1)) {
            StringBuilder line = new StringBuilder();
            for (String word : para.split(" ", -1)) {
                String tryLine = line.length() == 0 ? word : line + " " + word;
                if (g.width(tryLine) <= maxW) { line.setLength(0); line.append(tryLine); continue; }
                if (line.length() > 0) { out.add(line.toString()); line.setLength(0); }
                // a word wider than the line: break it
                String w = word;
                while (g.width(w) > maxW) {
                    int n = 1;
                    while (n < w.length() && g.width(w.substring(0, n + 1)) <= maxW) n++;
                    out.add(w.substring(0, n));
                    w = w.substring(n);
                }
                line.append(w);
            }
            out.add(line.toString());
        }
        return out;
    }

    /** Removes Minecraft formatting codes and control characters from text other people wrote. */
    public static String clean(String s) {
        if (s == null) return "";
        StringBuilder b = new StringBuilder(s.length());
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            if (c == '\u00a7') { i++; continue; }
            if (c == '\n' || c == '\t') { b.append(c == '\t' ? ' ' : c); continue; }
            if (Character.isISOControl(c) || (c >= '\u202a' && c <= '\u202e') || (c >= '\u2066' && c <= '\u2069')) continue;
            b.append(c);
        }
        return b.toString();
    }

    public static void border(Gfx g, int x1, int y1, int x2, int y2, int c) {
        g.fill(x1, y1, x2, y1 + 1, c);
        g.fill(x1, y2 - 1, x2, y2, c);
        g.fill(x1, y1 + 1, x1 + 1, y2 - 1, c);
        g.fill(x2 - 1, y1 + 1, x2, y2 - 1, c);
    }

    /** A rectangle with its corners cut by one pixel (looks rounded at Minecraft scale). */
    public static void round(Gfx g, int x1, int y1, int x2, int y2, int c) {
        g.fill(x1 + 1, y1, x2 - 1, y2, c);
        g.fill(x1, y1 + 1, x1 + 1, y2 - 1, c);
        g.fill(x2 - 1, y1 + 1, x2, y2 - 1, c);
    }

    /** A count pill ("3", "99+"); returns its width. Draws nothing for 0. */
    public static int pill(Gfx g, int right, int y, int count, int color) {
        if (count <= 0) return 0;
        String s = count > 99 ? "99+" : String.valueOf(count);
        int w = Math.max(10, g.width(s) + 5);
        round(g, right - w, y, right, y + 10, color);
        g.text(s, right - w + (w - g.width(s)) / 2 + 0, y + 1, 0xFFFFFFFF, false);
        return w;
    }

    /** Someone's picture, or their initial on a colored square while it loads. */
    public static void avatar(Gfx g, String key, byte[] png, String name, int x, int y, int size) {
        if (png != null && g.image(key, png, x, y, size, size)) return;
        int c = nameColor(name == null ? "?" : name);
        round(g, x, y, x + size, y + size, (c & 0x00FFFFFF) | 0xC0000000);
        String i = name == null || name.isEmpty() ? "?" : name.substring(0, 1).toUpperCase();
        g.text(i, x + (size - g.width(i)) / 2 + 1, y + (size - 8) / 2 + 1, 0xFFFFFFFF, true);
    }

    public static void dot(Gfx g, int x, int y, int c) {
        g.fill(x + 1, y, x + 4, y + 5, c);
        g.fill(x, y + 1, x + 5, y + 4, c);
    }
}
