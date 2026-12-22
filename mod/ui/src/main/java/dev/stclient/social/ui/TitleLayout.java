package dev.stclient.social.ui;

/**
 * Where the STClient button goes on the title screen: a small square logo button next to vanilla's
 * icon buttons (Language, Accessibility), with their row re-centered so it stays symmetrical.
 */
public final class TitleLayout {
    private TitleLayout() {}

    public static final int GAP = 4;

    /** True for the square logo button (always, since 1.0.1; kept for the adapters). */
    public static boolean compact(int w, int h) { return w <= h + 2; }
    /** The button's text: none on the square logo button. */
    public static String label(int w, int h) { return compact(w, h) ? "" : "STClient"; }
    /** Where the logo goes: left side of a wide button, centered on the square one. */
    public static int logoX(int x, int w, int h, int size) { return compact(w, h) ? x + (w - size) / 2 : x + 3; }

    /** One widget, as the adapter sees it. */
    public interface W { int x(); int y(); int w(); int h(); void setY(int y); void setX(int x); void setW(int w); }

    private static boolean icon(W o) { return o.w() == o.h() && o.w() <= 24; }

    /**
     * Returns {x, y, w, h} for the new button: a square icon button in the row that holds vanilla's
     * small icon buttons (Language, Accessibility). In a row of only icons (26.x) it goes at the end and
     * the row is re-centered; in the older Language | Options | Quit | Accessibility row it goes in the
     * middle. Falls back to right of Realms when there is no such row.
     */
    public static int[] place(W realms, W widest, java.util.List<W> all, int screenW, boolean avoidRight) {
        int copyright = Integer.MAX_VALUE;
        for (W o : all) if (!icon(o) && o.h() < 12) copyright = Math.min(copyright, o.y());
        W first = null;
        for (W o : all) if (icon(o) && o.y() > realms.y() && o.y() < copyright && (first == null || o.y() < first.y())) first = o;
        if (first == null) {
            int s = realms.h();
            int[] a = {realms.x() + realms.w() + GAP, realms.y(), s, s}, b = {realms.x() - GAP - s, realms.y(), s, s};
            int[] one = avoidRight ? b : a, two = avoidRight ? a : b;
            return free(one, all, screenW) ? one : free(two, all, screenW) ? two : one;
        }
        java.util.List<W> row = new java.util.ArrayList<>();
        for (W o : all) if (o.y() < first.y() + first.h() && first.y() < o.y() + o.h()) row.add(o);
        int left = Integer.MAX_VALUE, right = Integer.MIN_VALUE;
        for (W o : row) { left = Math.min(left, o.x()); right = Math.max(right, o.x() + o.w()); }
        int s = first.w();
        java.util.List<W> wide = new java.util.ArrayList<>();
        for (W o : row) if (!icon(o)) wide.add(o);
        if (wide.size() == 2) {
            // older versions: Language | Options | Quit | Accessibility in one row. The logo goes in the
            // middle, Options and Quit each give up half its width, so the row keeps its size and shape.
            W a = wide.get(0).x() < wide.get(1).x() ? wide.get(0) : wide.get(1), b = a == wide.get(0) ? wide.get(1) : wide.get(0);
            int c = (a.x() + b.x() + b.w()) / 2;
            int x = c - s / 2;
            a.setW(x - GAP - a.x());
            int bRight = b.x() + b.w();
            b.setX(x + s + GAP);
            b.setW(bRight - b.x());
            return new int[]{x, first.y(), s, s};
        }
        int x = right + GAP;
        // center the row with the new button in it (half the added width to the left)
        int shift = (screenW / 2) - (left + x + s) / 2;
        if (left + shift < 0) shift = -left;
        for (W o : row) o.setX(o.x() + shift);
        return new int[]{x + shift, first.y(), s, s};
    }

    private static boolean free(int[] r, java.util.List<W> all, int screenW) {
        if (r[0] < 0 || r[0] + r[2] > screenW) return false;
        for (W o : all)
            if (r[0] < o.x() + o.w() && o.x() < r[0] + r[2] && r[1] < o.y() + o.h() && o.y() < r[1] + r[3]) return false;
        return true;
    }
}
