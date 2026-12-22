package dev.stclient.social;

import com.google.gson.JsonObject;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;

/** The mod's own settings (config/stclient/social.json). Saved atomically. */
public final class Config {
    public boolean enabled = true;
    public boolean notifications = true;
    public boolean sound = true;
    public boolean badge = true;
    /** In-game pop-ups while playing (the title-screen badge is separate). */
    public boolean ingameToasts = true;

    private transient Path file;

    public static Config load(Path dir) {
        Config c = new Config();
        c.file = dir.resolve("social.json");
        try {
            if (Files.exists(c.file)) {
                JsonObject o = Json.obj(Json.parse(new String(Files.readAllBytes(c.file), StandardCharsets.UTF_8)));
                if (o.has("enabled")) c.enabled = Json.bool(o, "enabled");
                if (o.has("notifications")) c.notifications = Json.bool(o, "notifications");
                if (o.has("sound")) c.sound = Json.bool(o, "sound");
                if (o.has("badge")) c.badge = Json.bool(o, "badge");
                if (o.has("ingameToasts")) c.ingameToasts = Json.bool(o, "ingameToasts");
            }
        } catch (IOException | RuntimeException e) {
            Social.log("could not read " + c.file + ": " + e + " (using defaults)");
        }
        return c;
    }

    public void save() {
        try {
            Files.createDirectories(file.getParent());
            JsonObject o = Json.of("enabled", enabled, "notifications", notifications, "sound", sound, "badge", badge, "ingameToasts", ingameToasts);
            Path tmp = file.resolveSibling(file.getFileName() + ".tmp");
            Files.write(tmp, o.toString().getBytes(StandardCharsets.UTF_8));
            Files.move(tmp, file, StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE);
        } catch (IOException e) {
            Social.log("could not save settings: " + e);
        }
    }
}
