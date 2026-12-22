package dev.stclient.social.ui;

/** A one-line text box: cursor, selection, clipboard, password masking. Keys are GLFW codes. */
public final class TextField {
    public static final int KEY_ENTER = 257, KEY_KP_ENTER = 335, KEY_TAB = 258, KEY_BACKSPACE = 259, KEY_DELETE = 261,
            KEY_RIGHT = 262, KEY_LEFT = 263, KEY_HOME = 268, KEY_END = 269, KEY_A = 65, KEY_C = 67, KEY_V = 86, KEY_X = 88;
    public static final int MOD_SHIFT = 1, MOD_CTRL = 2, MOD_SUPER = 8;

    public final String id;
    public String hint = "";
    public boolean password;
    public int maxLength = 256;
    public Runnable onEnter;
    private String text = "";
    private int cursor, anchor, scroll;
    private boolean focused;
    private long blinkStart = System.currentTimeMillis();

    public TextField(String id) { this.id = id; }

    public String text() { return text; }
    public void set(String s) { text = s == null ? "" : s; cursor = anchor = text.length(); scroll = 0; }
    public boolean focused() { return focused; }
    public void focus(boolean f) { focused = f; blinkStart = System.currentTimeMillis(); if (!f) anchor = cursor; }

    private String shown() { if (!password) return text; StringBuilder b = new StringBuilder(); for (int i = 0; i < text.length(); i++) b.append('*'); return b.toString(); }

    public void draw(Im im, int x, int y, int w, int h) {
        Gfx g = im.g;
        boolean hov = im.hover(x, y, x + w, y + h);
        g.fill(x, y, x + w, y + h, 0xFF0D1117);
        Ui.border(g, x, y, x + w, y + h, focused ? Ui.ACCENT : hov ? 0x80FFFFFF : 0x40FFFFFF);
        int tx = x + 4, ty = y + (h - 8) / 2, inner = w - 8;
        String s = shown();
        // keep the cursor visible
        if (cursor < scroll) scroll = cursor;
        while (scroll < cursor && g.width(s.substring(scroll, cursor)) > inner) scroll++;
        int end = scroll;
        while (end < s.length() && g.width(s.substring(scroll, end + 1)) <= inner) end++;
        String vis = s.substring(scroll, end);
        g.clip(x + 1, y + 1, x + w - 1, y + h - 1);
        if (text.isEmpty() && !focused) g.text(Ui.trunc(g, hint, inner), tx, ty, Ui.FAINT, false);
        else if (text.isEmpty()) g.text(Ui.trunc(g, hint, inner), tx, ty, 0xFF484F58, false);
        if (focused && anchor != cursor) {
            int a = Math.max(scroll, Math.min(anchor, cursor)), b = Math.min(end, Math.max(anchor, cursor));
            if (a < b) g.fill(tx + g.width(s.substring(scroll, a)), ty - 1, tx + g.width(s.substring(scroll, b)), ty + 9, 0xFF1F6FEB);
        }
        g.text(vis, tx, ty, Ui.TEXT, false);
        if (focused && ((System.currentTimeMillis() - blinkStart) / 500) % 2 == 0) {
            int cx = tx + g.width(s.substring(scroll, Math.min(cursor, end)));
            g.fill(cx, ty - 1, cx + 1, ty + 9, 0xFFE6EDF3);
        }
        g.unclip();
        im.region("field-" + id, x, y, x + w, y + h, btn -> {
            if (btn == 1) { set(""); }
            focusRequest = this;
            // place the cursor where clicked
            int px = im.mx - tx, i = scroll;
            while (i < s.length() && g.width(s.substring(scroll, i + 1)) <= px) i++;
            cursor = anchor = Math.min(i, text.length());
        });
    }

    /** Set when a field is clicked; the screen moves focus to it. */
    public static TextField focusRequest;

    private void insert(String s) {
        StringBuilder clean = new StringBuilder();
        for (int i = 0; i < s.length(); i++) { char c = s.charAt(i); if (c >= ' ' && c != '\u007f' && c != '\u00a7') clean.append(c); else if (c == '\n' || c == '\t') clean.append(' '); }
        int a = Math.min(anchor, cursor), b = Math.max(anchor, cursor);
        String add = clean.toString();
        int room = maxLength - (text.length() - (b - a));
        if (room <= 0) return;
        if (add.length() > room) add = add.substring(0, room);
        text = text.substring(0, a) + add + text.substring(b);
        cursor = anchor = a + add.length();
        blinkStart = System.currentTimeMillis();
    }

    public boolean charTyped(char c) {
        if (!focused || c < ' ' || c == '\u00a7' || c == '\u007f') return false;
        insert(String.valueOf(c));
        return true;
    }

    private static int wordLeft(String s, int i) { while (i > 0 && s.charAt(i - 1) == ' ') i--; while (i > 0 && s.charAt(i - 1) != ' ') i--; return i; }
    private static int wordRight(String s, int i) { while (i < s.length() && s.charAt(i) == ' ') i++; while (i < s.length() && s.charAt(i) != ' ') i++; return i; }

    public boolean keyPressed(int key, int mods) {
        if (!focused) return false;
        boolean shift = (mods & MOD_SHIFT) != 0, ctrl = (mods & (MOD_CTRL | MOD_SUPER)) != 0;
        blinkStart = System.currentTimeMillis();
        int a = Math.min(anchor, cursor), b = Math.max(anchor, cursor);
        switch (key) {
            case KEY_ENTER: case KEY_KP_ENTER: if (onEnter != null) onEnter.run(); return true;
            case KEY_BACKSPACE:
                if (a != b) insert("");
                else if (cursor > 0) { int from = ctrl ? wordLeft(text, cursor) : cursor - 1; text = text.substring(0, from) + text.substring(cursor); cursor = anchor = from; }
                return true;
            case KEY_DELETE:
                if (a != b) insert("");
                else if (cursor < text.length()) { int to = ctrl ? wordRight(text, cursor) : cursor + 1; text = text.substring(0, cursor) + text.substring(to); }
                return true;
            case KEY_LEFT: cursor = shift || a == b ? Math.max(0, ctrl ? wordLeft(text, cursor) : cursor - 1) : a; if (!shift) anchor = cursor; return true;
            case KEY_RIGHT: cursor = shift || a == b ? Math.min(text.length(), ctrl ? wordRight(text, cursor) : cursor + 1) : b; if (!shift) anchor = cursor; return true;
            case KEY_HOME: cursor = 0; if (!shift) anchor = cursor; return true;
            case KEY_END: cursor = text.length(); if (!shift) anchor = cursor; return true;
            default:
        }
        if (ctrl) {
            if (key == KEY_A) { anchor = 0; cursor = text.length(); return true; }
            if (key == KEY_C && !password && a != b) { Ui.platform.setClipboard(text.substring(a, b)); return true; }
            if (key == KEY_X && !password && a != b) { Ui.platform.setClipboard(text.substring(a, b)); insert(""); return true; }
            if (key == KEY_V) { String c = Ui.platform.clipboard(); if (c != null) insert(c); return true; }
        }
        // swallow plain letters (they come as charTyped) so game key bindings don't fire while typing
        return key >= 32 && key <= 162;
    }
}
