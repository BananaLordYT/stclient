package dev.stclient.social;

import com.google.gson.Gson;
import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonNull;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;

/** Small null-safe helpers over Gson (bundled with every Minecraft version). Uses only old Gson API. */
public final class Json {
    private Json() {}
    public static final Gson GSON = new Gson();

    @SuppressWarnings("deprecation")
    public static JsonElement parse(String s) {
        if (s == null || s.trim().isEmpty()) return JsonNull.INSTANCE;
        return new JsonParser().parse(s);
    }
    public static JsonObject obj(JsonElement e) { return e != null && e.isJsonObject() ? e.getAsJsonObject() : new JsonObject(); }
    public static JsonArray arr(JsonElement e) { return e != null && e.isJsonArray() ? e.getAsJsonArray() : new JsonArray(); }
    public static JsonObject obj(JsonObject o, String k) { return o == null ? new JsonObject() : obj(o.get(k)); }
    public static JsonArray arr(JsonObject o, String k) { return o == null ? new JsonArray() : arr(o.get(k)); }
    public static String str(JsonObject o, String k) {
        if (o == null) return "";
        JsonElement e = o.get(k);
        return e != null && e.isJsonPrimitive() ? e.getAsString() : "";
    }
    public static boolean bool(JsonObject o, String k) {
        JsonElement e = o == null ? null : o.get(k);
        return e != null && e.isJsonPrimitive() && e.getAsJsonPrimitive().isBoolean() && e.getAsBoolean();
    }
    public static long num(JsonObject o, String k) {
        JsonElement e = o == null ? null : o.get(k);
        try { return e != null && e.isJsonPrimitive() ? e.getAsLong() : 0; } catch (NumberFormatException x) { return 0; }
    }
    public static JsonObject of(Object... kv) {
        JsonObject o = new JsonObject();
        for (int i = 0; i + 1 < kv.length; i += 2) {
            Object v = kv[i + 1];
            String k = (String) kv[i];
            if (v == null) o.add(k, JsonNull.INSTANCE);
            else if (v instanceof JsonElement) o.add(k, (JsonElement) v);
            else if (v instanceof Boolean) o.addProperty(k, (Boolean) v);
            else if (v instanceof Number) o.addProperty(k, (Number) v);
            else o.addProperty(k, v.toString());
        }
        return o;
    }
}
