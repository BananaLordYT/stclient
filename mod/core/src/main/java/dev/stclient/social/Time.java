package dev.stclient.social;

import java.util.Calendar;
import java.util.TimeZone;

/** ISO timestamps from Supabase ("2026-12-01T10:00:00.123+00:00") without java.time quirks across versions. */
public final class Time {
    private Time() {}

    /** Unix seconds, or 0 when it cannot be read. */
    public static long parse(String t) {
        if (t == null || t.length() < 19) return 0;
        try {
            int y = Integer.parseInt(t.substring(0, 4)), mo = Integer.parseInt(t.substring(5, 7)), d = Integer.parseInt(t.substring(8, 10));
            int h = Integer.parseInt(t.substring(11, 13)), mi = Integer.parseInt(t.substring(14, 16)), s = Integer.parseInt(t.substring(17, 19));
            Calendar c = Calendar.getInstance(TimeZone.getTimeZone("UTC"));
            c.clear();
            c.set(y, mo - 1, d, h, mi, s);
            long epoch = c.getTimeInMillis() / 1000;
            // offset like +02:00 / -05:30 / Z
            int i = 19;
            while (i < t.length() && (t.charAt(i) == '.' || Character.isDigit(t.charAt(i)))) i++;
            if (i < t.length() && (t.charAt(i) == '+' || t.charAt(i) == '-') && t.length() >= i + 6) {
                int sign = t.charAt(i) == '+' ? 1 : -1;
                int oh = Integer.parseInt(t.substring(i + 1, i + 3)), om = Integer.parseInt(t.substring(i + 4, i + 6));
                epoch -= sign * (oh * 3600L + om * 60L);
            }
            return epoch;
        } catch (RuntimeException e) { return 0; }
    }

    public static String ago(long epoch) {
        long d = Math.max(0, System.currentTimeMillis() / 1000 - epoch);
        if (d < 60) return "just now";
        if (d < 3600) return (d / 60) + " min ago";
        if (d < 86400) return (d / 3600) + " h ago";
        long days = d / 86400;
        return days == 1 ? "yesterday" : days + " days ago";
    }

    /** "14:05" today, "Yesterday 14:05", else "2026-12-01 14:05", in local time. */
    public static String stamp(String iso) {
        long e = parse(iso);
        if (e == 0) return "";
        Calendar c = Calendar.getInstance();
        c.setTimeInMillis(e * 1000);
        Calendar now = Calendar.getInstance();
        String hm = String.format("%02d:%02d", c.get(Calendar.HOUR_OF_DAY), c.get(Calendar.MINUTE));
        if (sameDay(c, now)) return hm;
        now.add(Calendar.DAY_OF_YEAR, -1);
        if (sameDay(c, now)) return "Yesterday " + hm;
        return String.format("%04d-%02d-%02d %s", c.get(Calendar.YEAR), c.get(Calendar.MONTH) + 1, c.get(Calendar.DAY_OF_MONTH), hm);
    }

    private static boolean sameDay(Calendar a, Calendar b) { return a.get(Calendar.YEAR) == b.get(Calendar.YEAR) && a.get(Calendar.DAY_OF_YEAR) == b.get(Calendar.DAY_OF_YEAR); }

    public static String nowIso() {
        Calendar c = Calendar.getInstance(TimeZone.getTimeZone("UTC"));
        return String.format("%04d-%02d-%02dT%02d:%02d:%02d+00:00", c.get(Calendar.YEAR), c.get(Calendar.MONTH) + 1, c.get(Calendar.DAY_OF_MONTH),
                c.get(Calendar.HOUR_OF_DAY), c.get(Calendar.MINUTE), c.get(Calendar.SECOND));
    }
}
