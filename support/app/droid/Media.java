package droid;

import android.media.MediaDataSource;
import android.system.Os;
import java.io.*;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.ByteBuffer;
import java.util.*;

/** Контейнеры: что внутри файла и где лежит каждый кадр. Читаем MP4/M4A (и по кускам), MP3, ADTS и WAV. */
public final class Media implements Closeable {
    // ---- откуда читать ----
    public interface Source extends Closeable { int read(long at, byte[] b, int off, int n) throws IOException; long size() throws IOException; @Override void close(); }
    public static Source file(FileDescriptor fd, long from, long len) throws IOException {
        try {
            FileDescriptor d = Os.dup(fd); long all = Os.fstat(d).st_size - from; long size = len <= 0 || len > all ? all : len;
            return new Source() {
                @Override public int read(long at, byte[] b, int off, int n) throws IOException { if (at >= size) return -1; try { return Os.pread(d, b, off, (int) Math.min(n, size - at), from + at); } catch (android.system.ErrnoException e) { throw new IOException(e); } }
                @Override public long size() { return size; }
                @Override public void close() { try { Os.close(d); } catch (android.system.ErrnoException e) { /* уже закрыт */ } }
            };
        } catch (android.system.ErrnoException e) { throw new IOException(e); }
    }
    public static Source data(MediaDataSource s) { return new Source() { @Override public int read(long at, byte[] b, int off, int n) throws IOException { return s.readAt(at, b, off, n); } @Override public long size() throws IOException { return s.getSize(); } @Override public void close() { try { s.close(); } catch (IOException e) { /* не наше */ } } }; }
    /** Адрес в сети: одно соединение тянем подряд, прыжок — новое с нужного места. Прочитанное держим кусками. */
    public static Source url(String u, Map<String, String> head) {
        return new Source() {
            private static final int PART = 1 << 16; private final LinkedHashMap<Long, byte[]> have = new LinkedHashMap<>(64, .75f, true); private HttpURLConnection c; private InputStream in; private long at = -1, size = -2;
            private void open(long from) throws IOException {
                shut(); c = (HttpURLConnection) new URL(u).openConnection(); c.setConnectTimeout(15000); c.setReadTimeout(20000); if (head != null) for (Map.Entry<String, String> e : head.entrySet()) c.setRequestProperty(e.getKey(), e.getValue()); c.setRequestProperty("Range", "bytes=" + from + "-"); c.setRequestProperty("Accept-Encoding", "identity");
                int r = c.getResponseCode(); if (r == 416) { at = from; in = new ByteArrayInputStream(new byte[0]); return; } if (r != 200 && r != 206) throw new IOException("HTTP " + r);
                if (size < 0) { String t = c.getHeaderField("Content-Range"); long l = c.getContentLengthLong(); size = t != null && t.contains("/") && !t.endsWith("*") ? Long.parseLong(t.substring(t.indexOf('/') + 1).trim()) : l < 0 ? -1 : r == 206 ? from + l : l; }
                in = c.getInputStream(); at = from; if (r == 200) for (long k = from; k > 0; ) { long s = in.skip(k); if (s <= 0) throw new EOFException(); k -= s; }
            }
            private void shut() { if (c != null) c.disconnect(); c = null; in = null; }
            private byte[] part(long i) throws IOException {
                byte[] b = have.get(i); if (b != null) return b; if (size >= 0 && i * PART >= size) return new byte[0];
                for (int go = 0; ; go++) try { if (in == null || at != i * PART) open(i * PART); byte[] v = new byte[PART]; int n = 0, k; while (n < PART && (k = in.read(v, n, PART - n)) > 0) n += k; at += n; if (n < PART) { v = Arrays.copyOf(v, n); if (size < 0) size = i * PART + n; } have.put(i, v); if (have.size() > 128) { Iterator<Long> z = have.keySet().iterator(); z.next(); z.remove(); } return v; } catch (IOException e) { shut(); if (go >= 2) throw e; }
            }
            @Override public synchronized int read(long p, byte[] b, int off, int n) throws IOException { byte[] v = part(p / PART); int s = (int) (p % PART); if (s >= v.length) return -1; int k = Math.min(n, v.length - s); System.arraycopy(v, s, b, off, k); return k; }
            @Override public synchronized long size() throws IOException { if (size == -2) part(0); return size; }
            @Override public synchronized void close() { shut(); have.clear(); }
        };
    }

    // ---- дорожки ----
    public static final class Track {
        public final Map<String, Object> format = new HashMap<>(); public String mime = ""; public int n; public long[] at = new long[0], pts = new long[0]; public int[] size = new int[0]; public boolean[] key = new boolean[0]; public boolean lengths; public int turn; int scale = 1; long[] def = {0, 0, 0};
        void add(long a, int s, long t, boolean k) throws IOException { if (n >= 4_000_000 || s < 0 || s > 64 << 20 || a < 0) throw new IOException("испорченная таблица кадров"); if (n == at.length) { int m = Math.max(64, n * 2); at = Arrays.copyOf(at, m); pts = Arrays.copyOf(pts, m); size = Arrays.copyOf(size, m); key = Arrays.copyOf(key, m); } at[n] = a; size[n] = s; pts[n] = t; key[n++] = k; }
        public boolean video() { return mime.startsWith("video/"); }
        void put(String k, Object v) { format.put(k, v); }
        void csd(int i, byte[] b) { format.put("csd-" + i, ByteBuffer.wrap(b)); }
        public int num(String k) { Object v = format.get(k); return v instanceof Number ? ((Number) v).intValue() : 0; }
        /** Номер ключевого кадра не позже `us`. */
        public int seek(long us) { int r = 0; for (int i = 0; i < n; i++) { if (pts[i] > us && i > 0 && !video()) break; if (key[i] && pts[i] <= us) r = i; } return r; }
    }
    public final List<Track> tracks = new ArrayList<>();
    public long duration; public String mime = "application/octet-stream";
    private final Source s;
    public Media(Source s) throws IOException {
        this.s = s; byte[] h = new byte[12]; full(0, h, 0, 12, true); String t = str(h, 4, 4);
        if (t.equals("ftyp") || t.equals("moov") || t.equals("free") || t.equals("mdat") || t.equals("wide") || t.equals("skip")) mp4(); else if (str(h, 0, 4).equals("RIFF") && str(h, 8, 4).equals("WAVE")) wav(); else sound(h);
        tracks.removeIf(x -> x.n == 0 || x.mime.isEmpty()); if (tracks.isEmpty()) throw new IOException("формат не распознан");
        for (Track x : tracks) { if (duration > 0) x.format.putIfAbsent("durationUs", duration); int m = 0; for (int i = 0; i < x.n; i++) m = Math.max(m, x.size[i]); if (s.size() > 0) while (x.n > 0 && x.at[x.n - 1] + x.size[x.n - 1] > s.size()) x.n--; x.put("max-input-size", m + 1024); x.put("mime", x.mime); }
    }
    @Override public void close() { s.close(); }
    private void full(long at, byte[] b, int off, int n, boolean soft) throws IOException { int k = 0; while (k < n) { int r = s.read(at + k, b, off + k, n - k); if (r <= 0) { if (soft) return; throw new EOFException(); } k += r; } }
    private byte[] get(long at, int n) throws IOException { if (n < 0 || n > 64 << 20) throw new IOException("слишком большой кусок"); byte[] b = new byte[n]; full(at, b, 0, n, false); return b; }
    /** Кадр целиком; H.264 и HEVC — со стартовыми кодами, как ждут декодеры. */
    public byte[] sample(Track t, int i) throws IOException {
        byte[] b = get(t.at[i], t.size[i]); if (!t.lengths) return b;
        for (int p = 0; p + 4 <= b.length; ) { int l = i32(b, p); b[p] = b[p + 1] = b[p + 2] = 0; b[p + 3] = 1; if (l < 0 || l > b.length - p - 4) break; p += 4 + l; } return b;
    }
    static int i32(byte[] b, int p) { return (b[p] & 255) << 24 | (b[p + 1] & 255) << 16 | (b[p + 2] & 255) << 8 | b[p + 3] & 255; }
    static int i16(byte[] b, int p) { return (b[p] & 255) << 8 | b[p + 1] & 255; }
    static long i64(byte[] b, int p) { return (long) i32(b, p) << 32 | i32(b, p + 4) & 0xffffffffL; }
    static String str(byte[] b, int p, int n) { return new String(b, p, n, java.nio.charset.StandardCharsets.ISO_8859_1); }

    // ---- MP4 ----
    private interface Box { void on(String t, int from, int to) throws IOException; }
    private static void boxes(byte[] b, int p, int end, Box f) throws IOException { while (p + 8 <= end) { long n = i32(b, p) & 0xffffffffL; int h = 8; if (n == 1 && p + 16 <= end) { n = i64(b, p + 8); h = 16; } if (n == 0) n = end - p; if (n < h || n > end - p) return; f.on(str(b, p + 4, 4), p + h, (int) (p + n)); p += (int) n; } }
    private final Map<Integer, Track> ids = new HashMap<>();
    private void mp4() throws IOException {
        long p = 0, all = s.size(); mime = "video/mp4"; byte[] h = new byte[16];
        while (all < 0 || p + 8 <= all) {
            Arrays.fill(h, (byte) 0); full(p, h, 0, 16, true); long n = i32(h, 0) & 0xffffffffL; int k = 8; String t = str(h, 4, 4); if (n == 1) { n = i64(h, 8); k = 16; } if (n == 0) n = all < 0 ? 0 : all - p; if (n < k) break;
            if (t.equals("moov")) { byte[] b = get(p + k, (int) (n - k)); boxes(b, 0, b.length, (x, a, z) -> { if (x.equals("trak")) trak(b, a, z); else if (x.equals("mvex")) boxes(b, a, z, (y, c, d) -> { if (y.equals("trex")) { Track q = ids.get(i32(b, c + 4)); if (q != null) q.def = new long[] {i32(b, c + 12), i32(b, c + 16), i32(b, c + 20)}; } }); }); }
            else if (t.equals("moof")) { byte[] b = get(p + k, (int) (n - k)); long base = p; boxes(b, 0, b.length, (x, a, z) -> { if (x.equals("traf")) traf(b, a, z, base); }); }
            p += n;
        }
        for (Track t : tracks) { if (t.n > 0) duration = Math.max(duration, (Long) t.format.getOrDefault("durationUs", 0L)); }
        if (duration == 0) for (Track t : tracks) for (int i = 0; i < t.n; i++) duration = Math.max(duration, t.pts[i]);
        if (!tracks.isEmpty() && tracks.stream().noneMatch(Track::video)) mime = "audio/mp4";
    }
    private void trak(byte[] b, int from, int to) throws IOException {
        Track t = new Track(); tracks.add(t); Map<String, int[]> m = new HashMap<>();
        Box f = new Box() { @Override public void on(String x, int a, int z) throws IOException { m.put(x, new int[] {a, z}); if (x.equals("mdia") || x.equals("minf") || x.equals("stbl") || x.equals("edts")) boxes(b, a, z, this); } }; boxes(b, from, to, f);
        int[] q = m.get("tkhd"); if (q != null) { int v = b[q[0]] == 1 ? 12 : 0; ids.put(i32(b, q[0] + (v > 0 ? 20 : 12)), t); int x = q[0] + 40 + v; int c = i32(b, x), d = i32(b, x + 4); t.turn = c == 0 ? d > 0 ? 90 : 270 : c < 0 ? 180 : 0; }
        q = m.get("mdhd"); if (q == null) return; boolean w = b[q[0]] == 1; t.scale = Math.max(1, i32(b, q[0] + (w ? 20 : 12))); long d = w ? i64(b, q[0] + 24) : i32(b, q[0] + 16) & 0xffffffffL; if (d > 0 && d != 0xffffffffL) t.put("durationUs", d * 1000000 / t.scale);
        q = m.get("stsd"); if (q == null) return; boxes(b, q[0] + 8, q[1], (x, a, z) -> { if (t.mime.isEmpty()) entry(t, b, x, a, z); }); if (t.turn != 0 && t.video()) t.put("rotation-degrees", t.turn);
        // правка начала: сколько пропустить
        long skip = 0; q = m.get("elst"); if (q != null && i32(b, q[0] + 4) > 0) { boolean v = b[q[0]] == 1; long x = v ? i64(b, q[0] + 16) : i32(b, q[0] + 12); if (x > 0) skip = x; }
        int[] sz = m.get("stsz"), tc = m.get("stsc"), co = m.get("stco"), tt = m.get("stts"), ct = m.get("ctts"), ss = m.get("stss"); boolean big = co == null; if (big) co = m.get("co64"); if (sz == null || tc == null || co == null || tt == null) return;
        int n = i32(b, sz[0] + 8), same = i32(b, sz[0] + 4), chunks = i32(b, co[0] + 4), runs = i32(b, tc[0] + 4); Set<Integer> keys = null; if (ss != null) { keys = new HashSet<>(); for (int i = 0; i < i32(b, ss[0] + 4); i++) keys.add(i32(b, ss[0] + 8 + i * 4) - 1); }
        int i = 0, run = 0, tr = 0, tl = i32(b, tt[0] + 4) > 0 ? i32(b, tt[0] + 8) : 0, cr = 0, cl = ct != null && i32(b, ct[0] + 4) > 0 ? i32(b, ct[0] + 8) : 0; long time = 0;
        for (int c = 0; c < chunks && i < n; c++) {
            while (run + 1 < runs && i32(b, tc[0] + 8 + (run + 1) * 12) <= c + 1) run++; int per = i32(b, tc[0] + 8 + run * 12 + 4); long at = big ? i64(b, co[0] + 8 + c * 8) : i32(b, co[0] + 8 + c * 4) & 0xffffffffL;
            for (int j = 0; j < per && i < n; j++, i++) {
                int l = same != 0 ? same : i32(b, sz[0] + 12 + i * 4); while (tl == 0 && tr + 1 < i32(b, tt[0] + 4)) { tr++; tl = i32(b, tt[0] + 8 + tr * 8); } int step = i32(b, tt[0] + 12 + tr * 8); tl--; int off = 0; if (ct != null) { while (cl == 0 && cr + 1 < i32(b, ct[0] + 4)) { cr++; cl = i32(b, ct[0] + 8 + cr * 8); } off = i32(b, ct[0] + 12 + cr * 8); cl--; }
                t.add(at, l, (time + off - skip) * 1000000 / t.scale, keys == null || keys.contains(i)); at += l; time += step;
            }
        }
        if (n > 1 && time > 0 && t.video()) t.put("frame-rate", (int) Math.round((double) n * t.scale / time));
    }
    private static void entry(Track t, byte[] b, String x, int a, int z) throws IOException {
        if (x.equals("avc1") || x.equals("avc3") || x.equals("hvc1") || x.equals("hev1") || x.equals("vp09") || x.equals("av01")) {
            t.mime = x.startsWith("avc") ? "video/avc" : x.equals("vp09") ? "video/x-vnd.on2.vp9" : x.equals("av01") ? "video/av01" : "video/hevc"; t.put("width", i16(b, a + 24)); t.put("height", i16(b, a + 26));
            boxes(b, a + 78, z, (y, p, e) -> {
                if (y.equals("avcC")) { t.lengths = true; ByteArrayOutputStream o = new ByteArrayOutputStream(); int q = p + 6; for (int k = b[p + 5] & 31; k > 0; k--) { int l = i16(b, q); o.write(CODE); o.write(b, q + 2, l); q += 2 + l; } t.csd(0, o.toByteArray()); o.reset(); for (int k = b[q++] & 255; k > 0; k--) { int l = i16(b, q); o.write(CODE); o.write(b, q + 2, l); q += 2 + l; } t.csd(1, o.toByteArray()); }
                else if (y.equals("hvcC")) { t.lengths = true; ByteArrayOutputStream o = new ByteArrayOutputStream(); int q = p + 23; for (int k = b[p + 22] & 255; k > 0; k--) { int m = i16(b, q + 1); q += 3; for (; m > 0; m--) { int l = i16(b, q); o.write(CODE); o.write(b, q + 2, l); q += 2 + l; } } t.csd(0, o.toByteArray()); }
            });
        } else if (x.equals("mp4a")) { int v = i16(b, a + 8); t.put("channel-count", i16(b, a + 16)); t.put("sample-rate", i16(b, a + 24)); boxes(b, a + 28 + (v == 1 ? 16 : v == 2 ? 36 : 0), z, (y, p, e) -> { if (y.equals("esds")) esds(t, b, p + 4, e); }); }
        else if (x.equals("sowt")) { t.mime = "audio/raw"; t.put("channel-count", i16(b, a + 16)); t.put("sample-rate", i16(b, a + 24)); }
    }
    private static final byte[] CODE = {0, 0, 0, 1};
    private static void esds(Track t, byte[] b, int p, int e) {
        while (p + 2 < e) {
            int tag = b[p++] & 255, l = 0, c; do { c = b[p++]; l = l << 7 | c & 127; } while ((c & 128) != 0 && p < e);
            if (tag == 3) { int f = b[p + 2]; p += 3 + ((f & 128) != 0 ? 2 : 0) + ((f & 32) != 0 ? 2 : 0); if ((f & 64) != 0) p += 1 + (b[p] & 255); }
            else if (tag == 4) { int o = b[p] & 255; t.mime = o == 0x6b || o == 0x69 ? "audio/mpeg" : "audio/mp4a-latm"; int r = i32(b, p + 9); if (r > 0) t.put("bitrate", r); p += 13; }
            else if (tag == 5) { byte[] v = Arrays.copyOfRange(b, p, Math.min(e, p + l)); if (t.mime.endsWith("latm")) aac(t, v); return; } else p += l;
        }
    }
    static final int[] RATES = {96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350};
    private static void aac(Track t, byte[] v) { t.csd(0, v); if (v.length < 2) return; int r = (v[0] & 7) << 1 | (v[1] & 128) >> 7, c = (v[1] & 0x78) >> 3; if (r < 13) { t.put("sample-rate", RATES[r]); if (c > 0) t.put("channel-count", c == 7 ? 8 : c); } t.put("aac-profile", (v[0] & 255) >> 3); }
    private void traf(byte[] b, int from, int to, long moof) throws IOException {
        long[] st = {moof, 0, 0, 0, 0}; Track[] t = {null};
        boxes(b, from, to, (x, a, z) -> {
            int f = i32(b, a) & 0xffffff;
            if (x.equals("tfhd")) { t[0] = ids.get(i32(b, a + 4)); if (t[0] == null) return; st[1] = t[0].def[0]; st[2] = t[0].def[1]; st[3] = t[0].def[2]; int p = a + 8; if ((f & 1) != 0) { st[0] = i64(b, p); p += 8; } if ((f & 2) != 0) p += 4; if ((f & 8) != 0) { st[1] = i32(b, p); p += 4; } if ((f & 16) != 0) { st[2] = i32(b, p); p += 4; } if ((f & 32) != 0) st[3] = i32(b, p); }
            else if (x.equals("tfdt")) st[4] = b[a] == 1 ? i64(b, a + 4) : i32(b, a + 4) & 0xffffffffL;
            else if (x.equals("trun") && t[0] != null) { int n = i32(b, a + 4), p = a + 8; long at = st[0]; if ((f & 1) != 0) { at += i32(b, p); p += 4; } int first = -1; if ((f & 4) != 0) { first = i32(b, p); p += 4; }
                for (int i = 0; i < n; i++) { long d = st[1], l = st[2], g = i == 0 && first != -1 ? first : st[3], o = 0; if ((f & 0x100) != 0) { d = i32(b, p); p += 4; } if ((f & 0x200) != 0) { l = i32(b, p); p += 4; } if ((f & 0x400) != 0) { g = i32(b, p); p += 4; } if ((f & 0x800) != 0) { o = i32(b, p); p += 4; } t[0].add(at, (int) l, (st[4] + o) * 1000000 / t[0].scale, (g & 0x10000) == 0); at += l; st[4] += d; } st[0] = at; }
        });
    }

    // ---- WAV, MP3, ADTS ----
    private void wav() throws IOException {
        mime = "audio/x-wav"; Track t = new Track(); long p = 12, all = s.size(); byte[] h = new byte[8]; int block = 0, rate = 1;
        while (all < 0 || p + 8 <= all) {
            Arrays.fill(h, (byte) 0); full(p, h, 0, 8, true); String x = str(h, 0, 4); long n = Integer.reverseBytes(i32(h, 4)) & 0xffffffffL;
            if (x.equals("fmt ")) { byte[] b = get(p + 8, 16); ByteBuffer v = ByteBuffer.wrap(b).order(java.nio.ByteOrder.LITTLE_ENDIAN); int f = v.getShort(0), bits = v.getShort(14); if (f != 1 && f != 3 && f != -2 || bits != 16 && bits != 8 && bits != 32) throw new IOException("WAV: формат " + f); rate = v.getInt(4); block = v.getShort(12); if (rate < 1000 || rate > 768000 || block <= 0 || block > 256) throw new IOException("WAV: испорченный заголовок"); t.mime = "audio/raw"; t.put("channel-count", (int) v.getShort(2)); t.put("sample-rate", rate); t.put("pcm-encoding", bits == 8 ? 3 : bits == 32 ? 4 : 2); }
            else if (x.equals("data") && block > 0) { if (all >= 0) n = Math.min(n, all - p - 8); int step = rate / 20 * block; for (long k = 0; k < n; k += step) t.add(p + 8 + k, (int) Math.min(step, n - k), k / block * 1000000 / rate, true); duration = n / block * 1000000 / rate; break; } else if (n == 0 && x.charAt(0) == 0) break; p += 8 + n + (n & 1);
        }
        tracks.add(t);
    }
    private static final int[][] MP3 = {{32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320}, {8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160}};
    private void sound(byte[] h) throws IOException {
        long p = 0, all = s.size(); if (str(h, 0, 3).equals("ID3")) p = 10 + ((h[6] & 127) << 21 | (h[7] & 127) << 14 | (h[8] & 127) << 7 | h[9] & 127); Track t = new Track(); long samples = 0; int rate = 44100, miss = 0; byte[] b = new byte[1 << 16]; long from = p; int have = 0;
        for (;;) {
            int o = (int) (p - from); if (o < 0 || o + 8 > have) { from = p; have = 0; int r; while (have < b.length && (r = s.read(from + have, b, have, b.length - have)) > 0) have += r; o = 0; if (have < 8) break; }
            int len = 0, per = 0, r = 0, c = 0; boolean adts = false;
            if ((b[o] & 255) == 255 && (b[o + 1] & 0xe0) == 0xe0) {
                int v = b[o + 1] >> 3 & 3, l = b[o + 1] >> 1 & 3;
                if (l == 0 && (b[o + 1] & 0xf0) == 0xf0) { adts = true; int q = b[o + 2] >> 2 & 15; if (q < 13) { r = RATES[q]; c = (b[o + 2] & 1) << 2 | (b[o + 3] & 255) >> 6; len = (b[o + 3] & 3) << 11 | (b[o + 4] & 255) << 3 | (b[o + 5] & 255) >> 5; per = 1024; if (t.n == 0) aac(t, new byte[] {(byte) (((b[o + 2] & 255) >> 6) + 1 << 3 | q >> 1), (byte) (q << 7 | c << 3)}); } }
                else if (l == 1 && v != 1) { int k = (b[o + 2] & 255) >> 4, q = b[o + 2] >> 2 & 3; if (k > 0 && k < 15 && q < 3) { r = new int[] {44100, 48000, 32000}[q] >> (v == 3 ? 0 : v == 2 ? 1 : 2); c = (b[o + 3] & 255) >> 6 == 3 ? 1 : 2; len = (v == 3 ? 144000 : 72000) * MP3[v == 3 ? 0 : 1][k - 1] / r + (b[o + 2] >> 1 & 1); per = v == 3 ? 1152 : 576; } }
            }
            if (len < 8 || t.n > 0 && adts != t.mime.endsWith("latm")) { p++; if (++miss > 65536) break; continue; }
            if (t.n == 0) { t.mime = adts ? "audio/mp4a-latm" : "audio/mpeg"; mime = adts ? "audio/aac-adts" : "audio/mpeg"; rate = r; t.put("sample-rate", r); t.put("channel-count", c); if (adts) t.put("is-adts", 1); }
            if (all >= 0 && p + len > all) break; miss = 0; t.add(p, len, samples * 1000000 / rate, true); samples += per; p += len;
        }
        if (t.n < 2) return; duration = samples * 1000000 / rate; tracks.add(t);
    }
}
