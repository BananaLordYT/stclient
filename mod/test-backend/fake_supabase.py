#!/usr/bin/env python3
"""A small fake of STClient's Supabase backend for testing the in-game social mod offline.

Speaks the REST calls the mod uses and Supabase Realtime (Phoenix over WebSocket) for messages and
friendships. Test account: username 'tester', password 'test-password-1' (fake, local only).
POST /_test/incoming {"from": "Alex", "body": "..."} makes Alex send a message (pushed live).
POST /_test/request {"from": "Bob"} makes Bob send a friend request.
"""
import base64, datetime, hashlib, json, os, socket, struct, sys, threading, uuid
from http.server import ThreadingHTTPServer, BaseHTTPRequestHandler
from urllib.parse import urlparse, parse_qs

now = lambda m=0: (datetime.datetime.now(datetime.timezone.utc) - datetime.timedelta(minutes=m)).isoformat()
U = {n: {"id": str(uuid.uuid5(uuid.NAMESPACE_DNS, "st-" + n)), "username": n, "avatar_id": None, "status": "online", "last_seen": now(),
         "activity": "", "custom_status": "", "about": "", "created_at": now(60 * 24 * 30)} for n in ["tester", "Alex", "Carol", "Bob", "Dana"]}
U["Alex"].update(status="playing", activity="Create")
U["Carol"].update(avatar_id="a1", custom_status="building a castle")
U["Dana"].update(status="offline", last_seen=now(60 * 26))
ME = U["tester"]
ME.update(friends_only_messages=False, friend_requests="anyone", share_server=True)
friendships = [
    {"requester": ME["id"], "addressee": U["Alex"]["id"], "status": "accepted", "created_at": now(9000)},
    {"requester": U["Carol"]["id"], "addressee": ME["id"], "status": "accepted", "created_at": now(8000)},
    {"requester": ME["id"], "addressee": U["Dana"]["id"], "status": "accepted", "created_at": now(7000)},
]
C_DM, C_G = str(uuid.uuid4()), str(uuid.uuid4())
convs = {C_DM: {"id": C_DM, "is_group": False, "name": None, "created_at": now(600), "created_by": ME["id"], "members": ["tester", "Alex"]},
         C_G: {"id": C_G, "is_group": True, "name": "Builders", "created_at": now(300), "created_by": U["Alex"]["id"], "members": ["tester", "Alex", "Carol"]}}
last_read = {C_DM: now(45), C_G: now(400)}
msgs = []
def mk(cid, who, body, mins):
    m = {"id": str(uuid.uuid4()), "conversation_id": cid, "sender_id": U[who]["id"], "body": body, "created_at": now(mins), "edited_at": None, "file_id": None}
    msgs.append(m); return m
mk(C_DM, "Alex", "hey, you on tonight?", 50); mk(C_DM, "tester", "yes! 8pm", 48); mk(C_DM, "Alex", "got the new modpack working", 40)
mk(C_G, "Alex", "base is done", 20); mk(C_G, "Carol", "nice, screenshot?", 15)
lock = threading.RLock()
sockets = []
TOKEN = "tok-test"
log = []

def by_id(i): return next((v for v in U.values() if v["id"] == i), None)

def push(table, event, record, old=None):
    payload = {"topic": "realtime:stclient-mod", "event": "postgres_changes", "ref": None,
               "payload": {"data": {"table": table, "type": event, "record": record or {}, "old_record": old or {}, "schema": "public"}}}
    for s in list(sockets):
        try: ws_send(s, json.dumps(payload))
        except OSError: sockets.remove(s)

def ws_send(sock, text):
    b = text.encode()
    hdr = bytes([0x81]) + (bytes([len(b)]) if len(b) < 126 else bytes([126]) + struct.pack(">H", len(b)) if len(b) < 65536 else bytes([127]) + struct.pack(">Q", len(b)))
    sock.sendall(hdr + b)

def ws_recv(sock):
    def rd(n):
        d = b""
        while len(d) < n:
            c = sock.recv(n - len(d))
            if not c: raise OSError("closed")
            d += c
        return d
    b0, b1 = rd(2)
    n = b1 & 0x7F
    if n == 126: n = struct.unpack(">H", rd(2))[0]
    elif n == 127: n = struct.unpack(">Q", rd(8))[0]
    mask = rd(4) if b1 & 0x80 else b"\0\0\0\0"
    data = bytes(x ^ mask[i % 4] for i, x in enumerate(rd(n)))
    return b0 & 0x0F, data

class H(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def log_message(self, fmt, *a): sys.stderr.write("%s %s\n" % (self.command if hasattr(self, "command") else "-", fmt % a)); sys.stderr.flush()
    def send_json(self, v, code=200, extra=None):
        if code == 204:  # like the real server: no body at all
            self.send_response(204); self.end_headers(); return
        b = json.dumps(v).encode()
        self.send_response(code); self.send_header("Content-Type", "application/json"); self.send_header("Content-Length", str(len(b)))
        for k, x in (extra or {}).items(): self.send_header(k, x)
        self.end_headers(); self.wfile.write(b)
    def body(self):
        n = int(self.headers.get("Content-Length") or 0)
        return json.loads(self.rfile.read(n) or b"null") if n else None
    def authed(self): return self.headers.get("Authorization") == "Bearer " + TOKEN

    def handle_ws(self):
        key = self.headers.get("Sec-WebSocket-Key", "")
        acc = base64.b64encode(hashlib.sha1((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest()).decode()
        self.send_response(101); self.send_header("Upgrade", "websocket"); self.send_header("Connection", "Upgrade"); self.send_header("Sec-WebSocket-Accept", acc); self.end_headers()
        self.wfile.flush()
        s = self.connection
        try:
            while True:
                op, data = ws_recv(s)
                if op == 8: break
                if op == 9: continue
                m = json.loads(data)
                log.append(("ws", m.get("event")))
                if m.get("event") == "phx_join":
                    ok = m["payload"].get("access_token") == TOKEN
                    ws_send(s, json.dumps({"topic": m["topic"], "event": "phx_reply", "ref": m["ref"], "payload": {"status": "ok" if ok else "error", "response": {} if ok else {"reason": "bad token"}}}))
                    if ok:
                        with lock: sockets.append(s)
                elif m.get("event") == "heartbeat":
                    ws_send(s, json.dumps({"topic": "phoenix", "event": "phx_reply", "ref": m["ref"], "payload": {"status": "ok", "response": {}}}))
        except OSError: pass
        finally:
            with lock:
                if s in sockets: sockets.remove(s)
        self.close_connection = True

    def route(self, method):
        u = urlparse(self.path); p = u.path; qs = {k: v[0] for k, v in parse_qs(u.query).items()}
        log.append((method, p))
        if p == "/realtime/v1/websocket": return self.handle_ws()
        if p.startswith("/_test/"):
            b = self.body() or {}
            with lock:
                if p == "/_test/incoming":
                    cid = C_G if b.get("group") else C_DM
                    m = mk(cid, b["from"], b["body"], 0); push("messages", "INSERT", m)
                    return self.send_json(m)
                if p == "/_test/request":
                    f = {"requester": U[b["from"]]["id"], "addressee": ME["id"], "status": "pending", "created_at": now()}
                    friendships.append(f); push("friendships", "INSERT", f); return self.send_json(f)
                if p == "/_test/log": return self.send_json(log[-200:])
        if p.startswith("/auth/v1/token"):
            b = self.body() or {}
            if (qs.get("grant_type") == "password" and b.get("email") == "tester@users.stclient.invalid" and b.get("password") == "test-password-1") or \
               (qs.get("grant_type") == "refresh_token" and b.get("refresh_token") == "ref-test"):
                return self.send_json({"access_token": TOKEN, "refresh_token": "ref-test", "expires_in": 3600, "user": {"id": ME["id"]}})
            return self.send_json({"error_description": "Invalid login credentials"}, 400)
        if p == "/auth/v1/logout": self.body(); return self.send_json({})  # read the body, or it stays on the kept-alive connection
        if not self.authed(): return self.send_json({"message": "JWT expired"}, 401)
        with lock:
            if p == "/functions/v1/device-check": b = self.body(); return self.send_json({"banned": False})
            if p == "/functions/v1/file-url": self.body(); return self.send_json({"url": "http://127.0.0.1:%d/_avatar.png" % PORT})
            if p == "/rest/v1/profiles" and method == "GET":
                if "id" in qs: return self.send_json([v for v in U.values() if "eq." + v["id"] == qs["id"]])
                name = qs.get("username", "")[6:].lower()
                return self.send_json([{"id": v["id"]} for v in U.values() if v["username"].lower() == name])
            if p == "/rest/v1/profiles" and method == "PATCH": ME.update(self.body()); return self.send_json(None, 204)
            if p == "/rest/v1/friendships" and method == "GET":
                return self.send_json([dict(f, req=by_id(f["requester"]), addr=by_id(f["addressee"])) for f in friendships if ME["id"] in (f["requester"], f["addressee"])])
            if p == "/rest/v1/friendships" and method == "PATCH":
                b = self.body(); r = qs["requester"][3:]
                for f in friendships:
                    if f["requester"] == r and f["addressee"] == ME["id"]: f.update(b); push("friendships", "UPDATE", f)
                return self.send_json(None, 204)
            if p == "/rest/v1/friendships" and method == "POST":
                b = self.body(); f = dict(b, status="pending", created_at=now()); friendships.append(f); push("friendships", "INSERT", f); return self.send_json(None, 201)
            if p == "/rest/v1/friendships" and method == "DELETE":
                before = len(friendships)
                friendships[:] = [f for f in friendships if not (ME["id"] in (f["requester"], f["addressee"]) and qs["or"].count(f["requester"]) and qs["or"].count(f["addressee"]))]
                push("friendships", "DELETE", None, {}); return self.send_json(None, 204)
            if p == "/rest/v1/conversation_members" and method == "GET":
                return self.send_json([{"last_read_at": last_read[c["id"]], "conversation": dict(c, members=[{"user": U[m]} for m in c["members"]])} for c in convs.values() if "tester" in c["members"]])
            if p == "/rest/v1/messages" and method == "GET":
                cid = qs["conversation_id"][3:]
                rows = [m for m in msgs if m["conversation_id"] == cid]
                if "created_at" in qs:  # unread count
                    since = qs["created_at"][3:]; sender_not = qs.get("sender_id", "")[4:]
                    n = len([m for m in rows if m["created_at"] > since and m["sender_id"] != sender_not])
                    return self.send_json([], 206 if n else 200, {"Content-Range": "0-0/%d" % n if n else "*/0"})
                rows = [dict(m, sender={"id": m["sender_id"], "username": by_id(m["sender_id"])["username"], "avatar_id": by_id(m["sender_id"])["avatar_id"]}) for m in rows]
                return self.send_json(list(reversed(rows))[: int(qs.get("limit", 100))])
            if p == "/rest/v1/messages" and method == "POST":
                b = self.body(); assert b["sender_id"] == ME["id"]
                m = mk(b["conversation_id"], "tester", b["body"], 0); push("messages", "INSERT", m); return self.send_json(None, 201)
            if p.startswith("/rest/v1/rpc/"):
                name = p.rsplit("/", 1)[1]; b = self.body() or {}
                if name == "social_counts":
                    unread = sum(1 for m in msgs if m["sender_id"] != ME["id"] and m["created_at"] > last_read.get(m["conversation_id"], now()))
                    reqs = sum(1 for f in friendships if f["addressee"] == ME["id"] and f["status"] == "pending")
                    return self.send_json({"unread_messages": unread, "pending_requests": reqs, "unread_notifications": unread + reqs, "banned": False, "kicked_at": None})
                if name == "mark_conversation_read": last_read[b["cid"]] = now(); return self.send_json(None)
                if name == "public_profile":
                    v = next((x for x in U.values() if x["username"].lower() == b["uname"].lower()), None)
                    return self.send_json(v and dict(v, about=v["about"] or "Plays on weekends", role=None, creations=[]))
                if name == "start_dm":
                    other = by_id(b["other"])["username"]
                    for c in convs.values():
                        if not c["is_group"] and set(c["members"]) == {"tester", other}: return self.send_json(c["id"])
                    cid = str(uuid.uuid4()); convs[cid] = {"id": cid, "is_group": False, "name": None, "created_at": now(), "created_by": ME["id"], "members": ["tester", other]}
                    last_read[cid] = now(); return self.send_json(cid)
        return self.send_json({"message": "fake backend: no route " + method + " " + p}, 404)

    def do_GET(self):
        if self.path == "/_avatar.png":
            png = open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "avatar.png"), "rb").read()
            self.send_response(200); self.send_header("Content-Type", "image/png"); self.send_header("Content-Length", str(len(png))); self.end_headers(); self.wfile.write(png); return
        self.route("GET")
    def do_POST(self): self.route("POST")
    def do_PATCH(self): self.route("PATCH")
    def do_DELETE(self): self.route("DELETE")

PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 8791
ThreadingHTTPServer(("127.0.0.1", PORT), H).serve_forever()
