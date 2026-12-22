package dev.stclient.social.ui;

/** Game services each Minecraft version provides. */
public interface Platform {
    String clipboard();
    void setClipboard(String s);
    void openUrl(String url);
    /** "click" for buttons, "notify" for a new message or request. */
    void sound(String kind);
    /** Closes the social screen and returns to the screen it came from. */
    void close();
    /** True while a world or server is being played (for in-game pop-ups). */
    boolean inGame();
}
