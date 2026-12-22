package dev.stclient.social;

import com.google.gson.JsonObject;
import java.util.Collections;
import java.util.List;

/** Immutable data the screens read. Built on the background thread, swapped in whole. */
public final class Model {
    private Model() {}

    public static final class Person {
        public final String id, name, status, activity, lastSeen, customStatus, about, avatarId, createdAt;
        public Person(JsonObject o) {
            id = Json.str(o, "id"); name = Json.str(o, "username"); status = Json.str(o, "status"); activity = Json.str(o, "activity");
            lastSeen = Json.str(o, "last_seen"); customStatus = Json.str(o, "custom_status"); about = Json.str(o, "about");
            avatarId = Json.str(o, "avatar_id"); createdAt = Json.str(o, "created_at");
        }
        /** Online only with a recent heartbeat, like the launcher. */
        public boolean online() {
            long t = Time.parse(lastSeen);
            return !"offline".equals(status) && !status.isEmpty() && t > 0 && System.currentTimeMillis() / 1000 - t < 360;
        }
        public boolean playing() { return online() && "playing".equals(status); }
        /** "Online", "Playing Create", "Last seen 5 min ago", ... */
        public String presence() {
            if (playing()) return activity.isEmpty() ? "Playing" : "Playing " + activity;
            if (online()) return "away".equals(status) ? "Away" : "Online";
            long t = Time.parse(lastSeen);
            return t > 0 ? "Last seen " + Time.ago(t) : "Offline";
        }
    }

    /** A friendship from this user's point of view. */
    public static final class Friend {
        public final Person person;
        /** "accepted", "incoming" (they asked) or "outgoing" (you asked). */
        public final String kind;
        public Friend(Person p, String kind) { this.person = p; this.kind = kind; }
    }

    public static final class Message {
        public final String id, conversation, senderId, senderName, senderAvatar, body, createdAt, editedAt, fileName, fileKind;
        public final boolean hasFile;
        public final boolean pending; // sent from here, not confirmed yet
        public Message(JsonObject o, boolean pending) {
            id = Json.str(o, "id"); conversation = Json.str(o, "conversation_id");
            JsonObject s = Json.obj(o, "sender");
            senderId = Json.str(o, "sender_id").isEmpty() ? Json.str(s, "id") : Json.str(o, "sender_id");
            senderName = Json.str(s, "username"); senderAvatar = Json.str(s, "avatar_id");
            body = Json.str(o, "body"); createdAt = Json.str(o, "created_at"); editedAt = Json.str(o, "edited_at");
            hasFile = !Json.str(o, "file_id").isEmpty(); fileName = Json.str(o, "file_name"); fileKind = Json.str(o, "file_kind");
            this.pending = pending;
        }
        Message(Message m, String senderName, String senderAvatar) {
            id = m.id; conversation = m.conversation; senderId = m.senderId; this.senderName = senderName; this.senderAvatar = senderAvatar;
            body = m.body; createdAt = m.createdAt; editedAt = m.editedAt; hasFile = m.hasFile; fileName = m.fileName; fileKind = m.fileKind; pending = m.pending;
        }
    }

    public static final class Conversation {
        public final String id, name, createdBy;
        public final boolean group;
        public final List<Person> members;
        public final int unread;
        public final String lastActivity;
        public Conversation(String id, String name, String createdBy, boolean group, List<Person> members, int unread, String lastActivity) {
            this.id = id; this.name = name; this.createdBy = createdBy; this.group = group;
            this.members = Collections.unmodifiableList(members); this.unread = unread; this.lastActivity = lastActivity;
        }
        Conversation withUnread(int n, String last) { return new Conversation(id, name, createdBy, group, members, n, last == null ? lastActivity : last); }
        /** The other person in a direct chat. */
        public Person other(String meId) { for (Person p : members) if (!p.id.equals(meId)) return p; return members.isEmpty() ? null : members.get(0); }
        public String title(String meId) { if (group) return name.isEmpty() ? "Group" : name; Person o = other(meId); return o == null ? "Chat" : o.name; }
    }

    /** Something worth a pop-up: a message or a friend request. */
    public static final class Notice {
        public final String key, title, text, conversation, avatarPersonId, avatarId;
        public Notice(String key, String title, String text, String conversation, String avatarPersonId, String avatarId) {
            this.key = key; this.title = title; this.text = text; this.conversation = conversation; this.avatarPersonId = avatarPersonId; this.avatarId = avatarId;
        }
    }
}
