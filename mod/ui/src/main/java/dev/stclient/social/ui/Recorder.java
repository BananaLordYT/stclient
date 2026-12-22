package dev.stclient.social.ui;

import java.util.ArrayList;
import java.util.List;

/** Wraps a Gfx and records where text lands (self-test: finds text drawn over other text). */
public final class Recorder implements Gfx {
    public static final class Text { public final String s; public final int x1, y1, x2, y2; Text(String s, int a, int b, int c, int d) { this.s = s; x1 = a; y1 = b; x2 = c; y2 = d; } }
    private final Gfx g;
    public final List<Text> texts = new ArrayList<>();
    private final List<int[]> clips = new ArrayList<>();

    public Recorder(Gfx g) { this.g = g; }

    @Override public void fill(int x1, int y1, int x2, int y2, int argb) { g.fill(x1, y1, x2, y2, argb); }
    @Override public int width(String s) { return g.width(s); }
    @Override public void logo(int x, int y, int size) { g.logo(x, y, size); }
    @Override public boolean image(String key, byte[] png, int x, int y, int w, int h) { return g.image(key, png, x, y, w, h); }
    @Override public void clip(int x1, int y1, int x2, int y2) {
        if (!clips.isEmpty()) { int[] c = clips.get(clips.size() - 1); x1 = Math.max(x1, c[0]); y1 = Math.max(y1, c[1]); x2 = Math.min(x2, c[2]); y2 = Math.min(y2, c[3]); }
        clips.add(new int[]{x1, y1, x2, y2});
        g.clip(x1, y1, x2, y2);
    }
    @Override public void unclip() { if (!clips.isEmpty()) clips.remove(clips.size() - 1); g.unclip(); }
    @Override public int text(String s, int x, int y, int argb, boolean shadow) {
        int end = g.text(s, x, y, argb, shadow);
        if ((argb >>> 24) == 0 || s.trim().isEmpty()) return end;
        int x1 = x, y1 = y, x2 = x + g.width(s), y2 = y + 8;
        if (!clips.isEmpty()) { int[] c = clips.get(clips.size() - 1); x1 = Math.max(x1, c[0]); y1 = Math.max(y1, c[1]); x2 = Math.min(x2, c[2]); y2 = Math.min(y2, c[3]); }
        if (x1 < x2 && y1 < y2) texts.add(new Text(s, x1, y1, x2, y2));
        return end;
    }

    /** Pairs of text drawn over each other (more than 15% of the smaller one), and text off the screen. */
    public List<String> problems(int w, int h) {
        List<String> out = new ArrayList<>();
        for (int i = 0; i < texts.size(); i++) {
            Text a = texts.get(i);
            if (a.x1 < 0 || a.y1 < 0 || a.x2 > w || a.y2 > h) out.add("off screen: '" + a.s + "' at " + a.x1 + "," + a.y1);
            for (int j = i + 1; j < texts.size(); j++) {
                Text b = texts.get(j);
                int ix = Math.min(a.x2, b.x2) - Math.max(a.x1, b.x1), iy = Math.min(a.y2, b.y2) - Math.max(a.y1, b.y1);
                if (ix <= 0 || iy <= 0) continue;
                int small = Math.min((a.x2 - a.x1) * (a.y2 - a.y1), (b.x2 - b.x1) * (b.y2 - b.y1));
                if (ix * iy * 100 > small * 15) out.add("overlap: '" + a.s + "' and '" + b.s + "' at " + Math.max(a.x1, b.x1) + "," + Math.max(a.y1, b.y1));
            }
        }
        return out;
    }
}
