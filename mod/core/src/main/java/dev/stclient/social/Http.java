package dev.stclient.social;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.util.Map;

/** Minimal HTTPS client on HttpURLConnection, so it runs on Java 8 (Minecraft 1.14-1.16) and newer. */
public final class Http {
    private Http() {}

    public static final class Response {
        public final int code;
        public final byte[] body;
        public final String contentRange;
        Response(int code, byte[] body, String contentRange) { this.code = code; this.body = body; this.contentRange = contentRange; }
        public String text() { return new String(body, StandardCharsets.UTF_8); }
        public boolean ok() { return code >= 200 && code < 300; }
    }

    public static final int MAX_BODY = 16 * 1024 * 1024;

    public static Response request(String method, String url, Map<String, String> headers, String body) throws IOException {
        HttpURLConnection c = (HttpURLConnection) new URL(url).openConnection();
        c.setConnectTimeout(10_000);
        c.setReadTimeout(20_000);
        c.setInstanceFollowRedirects(true);
        c.setUseCaches(false);
        if ("PATCH".equals(method)) setPatch(c); else c.setRequestMethod(method);
        c.setRequestProperty("User-Agent", "STClient-Social-Mod/" + Social.VERSION);
        if (headers != null) for (Map.Entry<String, String> h : headers.entrySet()) c.setRequestProperty(h.getKey(), h.getValue());
        if (body != null) {
            byte[] b = body.getBytes(StandardCharsets.UTF_8);
            c.setDoOutput(true);
            c.setRequestProperty("Content-Type", "application/json");
            c.setFixedLengthStreamingMode(b.length);
            try (OutputStream o = c.getOutputStream()) { o.write(b); }
        }
        int code = c.getResponseCode();
        InputStream in = code >= 400 ? c.getErrorStream() : c.getInputStream();
        byte[] data = in == null ? new byte[0] : readAll(in);
        String range = c.getHeaderField("Content-Range");
        c.disconnect();
        return new Response(code, data, range);
    }

    /** Java 8 only (Minecraft 1.14-1.16): HttpURLConnection refuses PATCH, so set its method field. */
    private static void setPatch(HttpURLConnection c) throws IOException {
        try {
            c.setRequestMethod("POST");
            java.lang.reflect.Field f = HttpURLConnection.class.getDeclaredField("method");
            f.setAccessible(true);
            f.set(c, "PATCH");
            // the HTTPS wrapper keeps its own delegate connection
            try {
                java.lang.reflect.Field d = c.getClass().getDeclaredField("delegate");
                d.setAccessible(true);
                Object inner = d.get(c);
                if (inner instanceof HttpURLConnection) f.set(inner, "PATCH");
            } catch (NoSuchFieldException ignored) { }
        } catch (ReflectiveOperationException | RuntimeException e) {
            throw new IOException("this Java cannot send PATCH requests: " + e, e);
        }
    }

    /** PATCH through java.net.http when it exists (Java 11+), else the reflective HttpURLConnection way. */
    public static Response patch(String url, Map<String, String> headers, String body) throws IOException {
        try {
            Class<?> hc = Class.forName("java.net.http.HttpClient");
            Object client = hc.getMethod("newHttpClient").invoke(null);
            Class<?> rb = Class.forName("java.net.http.HttpRequest$Builder");
            Class<?> bp = Class.forName("java.net.http.HttpRequest$BodyPublishers");
            Object pub = bp.getMethod("ofString", String.class).invoke(null, body == null ? "" : body);
            Object b = Class.forName("java.net.http.HttpRequest").getMethod("newBuilder", java.net.URI.class).invoke(null, java.net.URI.create(url));
            b = rb.getMethod("method", String.class, Class.forName("java.net.http.HttpRequest$BodyPublisher")).invoke(b, "PATCH", pub);
            b = rb.getMethod("header", String.class, String.class).invoke(b, "Content-Type", "application/json");
            b = rb.getMethod("header", String.class, String.class).invoke(b, "User-Agent", "STClient-Social-Mod/" + Social.VERSION);
            if (headers != null) for (Map.Entry<String, String> h : headers.entrySet()) b = rb.getMethod("header", String.class, String.class).invoke(b, h.getKey(), h.getValue());
            b = rb.getMethod("timeout", java.time.Duration.class).invoke(b, java.time.Duration.ofSeconds(20));
            Object req = rb.getMethod("build").invoke(b);
            Object handler = Class.forName("java.net.http.HttpResponse$BodyHandlers").getMethod("ofByteArray").invoke(null);
            Object resp = hc.getMethod("send", Class.forName("java.net.http.HttpRequest"), Class.forName("java.net.http.HttpResponse$BodyHandler")).invoke(client, req, handler);
            Class<?> hr = Class.forName("java.net.http.HttpResponse");
            int code = (Integer) hr.getMethod("statusCode").invoke(resp);
            byte[] data = (byte[]) hr.getMethod("body").invoke(resp);
            return new Response(code, data == null ? new byte[0] : data, null);
        } catch (ClassNotFoundException e) {
            return request("PATCH", url, headers, body);
        } catch (java.lang.reflect.InvocationTargetException e) {
            Throwable t = e.getCause();
            if (t instanceof IOException) throw (IOException) t;
            throw new IOException(String.valueOf(t), t);
        } catch (ReflectiveOperationException e) {
            return request("PATCH", url, headers, body);
        }
    }

    public static byte[] readAll(InputStream in) throws IOException {
        try (InputStream i = in) {
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            byte[] buf = new byte[16384];
            int n;
            while ((n = i.read(buf)) > 0) {
                out.write(buf, 0, n);
                if (out.size() > MAX_BODY) throw new IOException("response too large");
            }
            return out.toByteArray();
        }
    }

    public static String enc(String s) {
        try { return java.net.URLEncoder.encode(s, "UTF-8").replace("+", "%20"); }
        catch (java.io.UnsupportedEncodingException e) { throw new IllegalStateException(e); }
    }
}
