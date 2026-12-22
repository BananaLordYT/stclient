package dev.stclient.social.ui;

/** What each Minecraft version provides for drawing. Coordinates are GUI-scaled pixels; colors are ARGB. */
public interface Gfx {
    void fill(int x1, int y1, int x2, int y2, int argb);
    /** Draws one line of text; returns the x after it. */
    int text(String s, int x, int y, int argb, boolean shadow);
    int width(String s);
    /** Limits drawing to a rectangle until pop(); nested calls intersect. */
    void clip(int x1, int y1, int x2, int y2);
    void unclip();
    /** The STClient logo, size x size. */
    void logo(int x, int y, int size);
    /** An image from PNG bytes, cached under `key`; false when it cannot be shown. */
    boolean image(String key, byte[] png, int x, int y, int w, int h);
}
