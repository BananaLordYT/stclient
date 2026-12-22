package dev.stclient.social;

import java.io.BufferedInputStream;
import java.io.ByteArrayOutputStream;
import java.io.DataInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.InetSocketAddress;
import java.net.Socket;
import java.net.URI;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.security.SecureRandom;
import java.util.Base64;
import javax.net.ssl.SNIHostName;
import javax.net.ssl.SSLParameters;
import javax.net.ssl.SSLSocket;
import javax.net.ssl.SSLSocketFactory;

/**
 * A small RFC 6455 WebSocket client (text frames, ping/pong, close) over a plain or TLS socket.
 * Java 8 has no WebSocket client and Minecraft 1.14-1.16 still run on Java 8, so this keeps one
 * code path for every version. One reader thread per connection; sends are synchronized.
 */
public final class WebSocket implements AutoCloseable {
    public interface Listener {
        void onText(String text);
        void onClosed(String reason);
    }

    private static final int MAX_MESSAGE = 8 * 1024 * 1024;
    private static final SecureRandom RNG = new SecureRandom();
    private final Socket socket;
    private final OutputStream out;
    private final DataInputStream in;
    private volatile boolean closed;

    private WebSocket(Socket socket, OutputStream out, DataInputStream in) { this.socket = socket; this.out = out; this.in = in; }

    public static WebSocket connect(String url, Listener listener) throws IOException {
        URI u = URI.create(url);
        boolean tls = "wss".equalsIgnoreCase(u.getScheme()) || "https".equalsIgnoreCase(u.getScheme());
        int port = u.getPort() > 0 ? u.getPort() : tls ? 443 : 80;
        Socket s;
        if (tls) {
            SSLSocket ss = (SSLSocket) SSLSocketFactory.getDefault().createSocket();
            ss.connect(new InetSocketAddress(u.getHost(), port), 10_000);
            SSLParameters p = ss.getSSLParameters();
            p.setEndpointIdentificationAlgorithm("HTTPS"); // verify the certificate's host name
            p.setServerNames(java.util.Collections.singletonList(new SNIHostName(u.getHost())));
            ss.setSSLParameters(p);
            ss.startHandshake();
            s = ss;
        } else {
            s = new Socket();
            s.connect(new InetSocketAddress(u.getHost(), port), 10_000);
        }
        s.setSoTimeout(0);
        s.setTcpNoDelay(true);
        byte[] nonce = new byte[16];
        RNG.nextBytes(nonce);
        String key = Base64.getEncoder().encodeToString(nonce);
        String path = (u.getRawPath() == null || u.getRawPath().isEmpty() ? "/" : u.getRawPath()) + (u.getRawQuery() != null ? "?" + u.getRawQuery() : "");
        String req = "GET " + path + " HTTP/1.1\r\nHost: " + u.getHost() + (u.getPort() > 0 ? ":" + u.getPort() : "") + "\r\n"
                + "Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: " + key + "\r\nSec-WebSocket-Version: 13\r\n"
                + "User-Agent: STClient-Social-Mod/" + Social.VERSION + "\r\n\r\n";
        OutputStream out = s.getOutputStream();
        out.write(req.getBytes(StandardCharsets.US_ASCII));
        out.flush();
        DataInputStream in = new DataInputStream(new BufferedInputStream(s.getInputStream()));
        String status = readLine(in);
        if (status == null || !status.contains(" 101")) { s.close(); throw new IOException("WebSocket upgrade refused: " + status); }
        String accept = null;
        for (String line; (line = readLine(in)) != null && !line.isEmpty(); ) {
            int i = line.indexOf(':');
            if (i > 0 && line.substring(0, i).trim().equalsIgnoreCase("Sec-WebSocket-Accept")) accept = line.substring(i + 1).trim();
        }
        if (!expectedAccept(key).equals(accept)) { s.close(); throw new IOException("bad WebSocket handshake"); }
        WebSocket ws = new WebSocket(s, out, in);
        Thread t = new Thread(() -> ws.readLoop(listener), "STClient-Social-WS");
        t.setDaemon(true);
        t.start();
        return ws;
    }

    static String expectedAccept(String key) {
        try {
            MessageDigest sha = MessageDigest.getInstance("SHA-1");
            byte[] d = sha.digest((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").getBytes(StandardCharsets.US_ASCII));
            return Base64.getEncoder().encodeToString(d);
        } catch (java.security.NoSuchAlgorithmException e) { throw new IllegalStateException(e); }
    }

    private static String readLine(InputStream in) throws IOException {
        StringBuilder sb = new StringBuilder();
        int c;
        while ((c = in.read()) != -1) {
            if (c == '\n') break;
            if (c != '\r') sb.append((char) c);
            if (sb.length() > 8192) throw new IOException("header line too long");
        }
        return c == -1 && sb.length() == 0 ? null : sb.toString();
    }

    private void readLoop(Listener l) {
        String reason = "closed";
        try {
            ByteArrayOutputStream msg = new ByteArrayOutputStream();
            while (!closed) {
                int b0 = in.readUnsignedByte(), b1 = in.readUnsignedByte();
                boolean fin = (b0 & 0x80) != 0;
                int op = b0 & 0x0F;
                long len = b1 & 0x7F;
                if (len == 126) len = in.readUnsignedShort();
                else if (len == 127) len = in.readLong();
                if ((b1 & 0x80) != 0) throw new IOException("server frames must not be masked");
                if (len < 0 || len > MAX_MESSAGE) throw new IOException("frame too large");
                byte[] data = new byte[(int) len];
                in.readFully(data);
                if (op == 0x8) { reason = "server closed the connection"; break; }
                if (op == 0x9) { send(0xA, data); continue; }  // ping -> pong
                if (op == 0xA) continue;
                if (op == 0x1 || op == 0x0) {
                    msg.write(data);
                    if (msg.size() > MAX_MESSAGE) throw new IOException("message too large");
                    if (fin) { String text = new String(msg.toByteArray(), StandardCharsets.UTF_8); msg.reset(); l.onText(text); }
                }
            }
        } catch (IOException e) {
            if (!closed) reason = e.getMessage() == null ? e.toString() : e.getMessage();
        } catch (RuntimeException e) {
            reason = "listener failed: " + e;
        } finally {
            close();
            l.onClosed(reason);
        }
    }

    public void sendText(String text) throws IOException { send(0x1, text.getBytes(StandardCharsets.UTF_8)); }

    private synchronized void send(int op, byte[] data) throws IOException {
        if (closed) throw new IOException("connection closed");
        ByteArrayOutputStream f = new ByteArrayOutputStream(data.length + 14);
        f.write(0x80 | op);
        if (data.length < 126) f.write(0x80 | data.length);
        else if (data.length < 65536) { f.write(0x80 | 126); f.write(data.length >>> 8); f.write(data.length); }
        else { f.write(0x80 | 127); for (int i = 7; i >= 0; i--) f.write((int) (((long) data.length) >>> (8 * i))); }
        byte[] mask = new byte[4];
        RNG.nextBytes(mask);
        f.write(mask);
        for (int i = 0; i < data.length; i++) f.write(data[i] ^ mask[i & 3]);
        out.write(f.toByteArray());
        out.flush();
    }

    public boolean isOpen() { return !closed; }

    @Override
    public void close() {
        if (closed) return;
        closed = true;
        try { synchronized (this) { out.write(new byte[]{(byte) 0x88, (byte) 0x80, 0, 0, 0, 0}); out.flush(); } } catch (IOException ignored) { }
        try { socket.close(); } catch (IOException ignored) { }
    }
}
