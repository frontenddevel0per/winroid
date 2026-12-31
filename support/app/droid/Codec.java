package droid;

import android.media.MediaCodec;
import android.media.MediaCodecInfo;
import android.view.Surface;
import java.lang.reflect.Method;
import java.nio.ByteBuffer;
import java.util.*;

/** Один декодер приложения: ячейки входа и выхода, формат, асинхронный режим. Данные декодирует движок (`src/media`). */
public final class Codec {
    public static native String[] types();
    /** `n`: ширина, высота, частота, каналы, ADTS, поворот. */
    static native long make(String mime, int[] n, byte[] csd, Surface to);
    static native boolean room(long h, long us);
    static native void push(long h, ByteBuffer b, int at, int size, long pts, int flags);
    static native int pull(long h, long[] v, long us);
    static native int[] format(long h);
    static native ByteBuffer view(ByteBuffer b);
    static native void copy(long h, int id, ByteBuffer to);
    static native void give(long h, int id, boolean show, long ns);
    static native void flush(long h);
    static native void surface(long h, Surface to);
    static native void close(long h);

    private static final Map<MediaCodec, Codec> ALL = Collections.synchronizedMap(new WeakHashMap<>());
    public static Codec of(MediaCodec c) { Codec k = ALL.get(c); if (k == null) throw new IllegalStateException("codec is released already"); return k; }
    static final int IN = 6, OUT = 16;
    public final String name, mime;
    private long h;
    private final ByteBuffer[] in = new ByteBuffer[IN], out = new ByteBuffer[OUT];
    private final boolean[] lent = new boolean[IN];
    private final long[][] got = new long[OUT][];
    private Map<String, Object> conf;
    private Map<String, Object> made;
    private boolean started, video, toSurface, async;
    private Pump pump;

    public static void make(MediaCodec c, String n, boolean isType, boolean encoder) throws java.io.IOException {
        String m = null; if (!encoder) for (String t : types()) if (isType ? t.equalsIgnoreCase(n) : name(t).equals(n)) m = t;
        if (m == null) { if (isType) throw new java.io.IOException("Failed to initialize " + n + ", error 0xfffffffe"); throw new IllegalArgumentException("Failed to initialize " + n + ", error 0xfffffffe"); }
        ALL.put(c, new Codec(m));
    }
    private Codec(String m) { mime = m; name = name(m); video = m.startsWith("video/"); }
    public static String name(String mime) { return "c2.droid." + mime.substring(mime.indexOf('/') + 1).replaceAll("^x-vnd\\.on2\\.", "").replace("-", "") + ".decoder"; }
    private int num(String k, int d) { Object v = conf.get(k); return v instanceof Number ? ((Number) v).intValue() : d; }

    public synchronized void configure(String[] keys, Object[] v, Surface s) {
        conf = new HashMap<>(); if (keys != null) for (int i = 0; i < keys.length; i++) conf.put(keys[i], v[i]);
        java.io.ByteArrayOutputStream b = new java.io.ByteArrayOutputStream();
        for (int i = 0; i < 3; i++) { Object x = conf.get("csd-" + i); if (x instanceof ByteBuffer && (video || i == 0)) { ByteBuffer y = ((ByteBuffer) x).duplicate(); y.rewind(); byte[] z = new byte[y.remaining()]; y.get(z); b.write(z, 0, z.length); } }
        toSurface = s != null; close();
        h = make(mime, new int[] {num("width", 0), num("height", 0), num("sample-rate", 44100), num("channel-count", 2), num("is-adts", 0), num("rotation-degrees", 0)}, b.toByteArray(), s);
        if (h == 0) throw new IllegalArgumentException("Failed to configure " + name);
        int size = num("max-input-size", 0); size = Math.max(size, video ? Math.max(1 << 20, num("width", 0) * num("height", 0)) : 1 << 16);
        for (int i = 0; i < IN; i++) in[i] = ByteBuffer.allocateDirect(size);
    }
    private long h() { if (h == 0) throw new IllegalStateException("codec is not configured"); return h; }
    public synchronized void start(MediaCodec c) { h(); started = true; if (async && pump == null) { pump = new Pump(c, this); pump.start(); } }
    private void halt() { Pump p = pump; pump = null; if (p != null) p.off = true; }
    public synchronized void flush() { halt(); flush(h()); Arrays.fill(lent, false); Arrays.fill(got, null); }
    public synchronized void stop() { halt(); started = false; close(); }
    public synchronized void close() { halt(); if (h != 0) { close(h); h = 0; } Arrays.fill(lent, false); Arrays.fill(got, null); made = null; }
    public static void release(MediaCodec c) { Codec k = ALL.remove(c); if (k != null) k.close(); }
    public void callback(boolean on) { async = on; }
    public synchronized void surface(Surface s) { surface(h(), s); }

    // ---- вход ----
    public int dequeueIn(long us) {
        long k; synchronized (this) { k = h(); if (!started) throw new IllegalStateException("codec is not started"); boolean free = false; for (boolean b : lent) free |= !b; if (!free) return -1; }
        if (!room(k, us)) return -1;
        synchronized (this) { if (h == 0) return -1; for (int i = 0; i < IN; i++) if (!lent[i]) { lent[i] = true; in[i].clear(); return i; } } return -1;
    }
    public synchronized void queue(int i, int at, int size, long pts, int flags) { if (i < 0 || i >= IN || !lent[i]) throw new IllegalStateException("input buffer " + i + " is not owned by client"); if (at < 0 || size < 0 || size > in[i].capacity() - at) throw new IllegalArgumentException("bad range"); push(h(), in[i], at, size, pts, flags); lent[i] = false; }

    // ---- выход ----
    public int dequeueOut(MediaCodec.BufferInfo info, long us) {
        long k; synchronized (this) { k = h(); if (!started) throw new IllegalStateException("codec is not started"); }
        // свободной ячейки нет — кадр подождёт: приложение ещё не вернуло прежние
        synchronized (this) { long end = System.nanoTime() + Math.max(0, us) * 1000; while (h != 0 && full()) { long left = (end - System.nanoTime()) / 1000000; if (us >= 0 && left <= 0) return -1; try { wait(us < 0 ? 100 : left); } catch (InterruptedException e) { Thread.currentThread().interrupt(); return -1; } } }
        long[] v = new long[4]; int r = pull(k, v, us);
        synchronized (this) {
            if (h == 0 || r == 0) return -1;
            if (r < 0) throw new IllegalStateException("codec error");
            if (r == 2) { made = null; return -2; }
            for (int i = 0; i < OUT; i++) if (got[i] == null) { got[i] = v; out[i] = null; info.set(0, (int) v[1], v[2], (int) v[3]); return i; }
            give(h, (int) v[0], false, 0); return -1;
        }
    }
    private boolean full() { for (long[] g : got) if (g == null) return false; return true; }
    public synchronized ByteBuffer buffer(boolean input, int i) {
        if (input) return i < 0 || i >= IN || !lent[i] ? null : view(in[i]);
        if (i < 0 || i >= OUT || got[i] == null) return null;
        if (out[i] == null) { ByteBuffer b = ByteBuffer.allocateDirect(video && toSurface ? 0 : (int) got[i][1]); if (b.capacity() > 0) copy(h(), (int) got[i][0], b); out[i] = b; }
        return view(out[i]);
    }
    /** Кадр выхода картинкой. */
    static native int[] pixels(long h, int id, int turn, int[] size);
    public synchronized android.graphics.Bitmap picture(int i, int turn) { int[] z = new int[2]; int[] p = got[i] == null ? null : pixels(h(), (int) got[i][0], turn, z); return p == null ? null : android.graphics.Bitmap.createBitmap(p, z[0], z[1], android.graphics.Bitmap.Config.ARGB_8888); }
    public ByteBuffer[] buffers(boolean input) { ByteBuffer[] r = new ByteBuffer[input ? IN : OUT]; if (input) for (int i = 0; i < IN; i++) r[i] = view(in[i]); return r; }
    public synchronized void release(int i, boolean show, long ns) { if (i < 0 || i >= OUT || got[i] == null) throw new IllegalStateException("output buffer " + i + " is not owned by client"); if (h != 0) give(h, (int) got[i][0], show && toSurface, ns); got[i] = null; out[i] = null; notifyAll(); }
    public synchronized Map<String, Object> format(boolean input) {
        if (input) { Map<String, Object> m = new HashMap<>(conf); m.put("mime", mime); return m; }
        if (made != null) return made;
        int[] f = format(h()); Map<String, Object> m = new HashMap<>();
        if (video) { boolean e = f[0] == 0; int w = e ? num("width", 0) : f[0], q = e ? num("height", 0) : f[1]; m.put("mime", "video/raw"); m.put("width", w); m.put("height", q); m.put("stride", e ? w : f[2]); m.put("slice-height", e ? q : f[3]); m.put("crop-left", f[4]); m.put("crop-top", f[5]); m.put("crop-right", f[4] + w - 1); m.put("crop-bottom", f[5] + q - 1); m.put("color-format", 21); if (conf.containsKey("rotation-degrees")) m.put("rotation-degrees", conf.get("rotation-degrees")); }
        else { m.put("mime", "audio/raw"); m.put("sample-rate", f[0] == 0 ? num("sample-rate", 44100) : f[0]); m.put("channel-count", f[1] == 0 ? num("channel-count", 2) : f[1]); m.put("pcm-encoding", 2); }
        return made = m;
    }

    /** Асинхронный режим: сами спрашиваем и рассылаем. */
    private static final class Pump extends Thread {
        volatile boolean off; final java.lang.ref.WeakReference<MediaCodec> to; final Codec c;
        Pump(MediaCodec m, Codec k) { super("codec-pump"); to = new java.lang.ref.WeakReference<>(m); c = k; }
        private static Method post; static { try { post = MediaCodec.class.getDeclaredMethod("postEventFromNative", int.class, int.class, int.class, Object.class); post.setAccessible(true); } catch (ReflectiveOperationException e) { throw new RuntimeException(e); } }
        private boolean say(int what, int i, Object o) { MediaCodec m = to.get(); if (m == null) return false; try { post.invoke(m, 1, what, i, o); } catch (ReflectiveOperationException e) { throw new RuntimeException(e); } return true; }
        @Override public void run() {
            try {
                while (!off) {
                    int i = c.dequeueIn(0); if (off) return; if (i >= 0 && !say(1, i, null)) return;
                    MediaCodec.BufferInfo b = new MediaCodec.BufferInfo(); int o = c.dequeueOut(b, i >= 0 ? 0 : 5000); if (off) return;
                    if (o >= 0) { if (!say(2, o, b)) return; } else if (o == -2) { if (!say(4, 0, c.format(false))) return; }
                }
            } catch (IllegalStateException e) { if (!off) android.util.Log.w("droid", "кодек остановлен: " + e.getMessage()); }
        }
    }

    // ---- список ----
    public static MediaCodecInfo.CodecCapabilities caps(String m) {
        Map<String, Object> d = new HashMap<>(), i = new HashMap<>(); d.put("mime", m); List<int[]> p = new ArrayList<>(); int[] colors = {};
        if (m.startsWith("video/")) {
            colors = new int[] {0x7f000789, 0x7f420888, 21}; i.put("size-range", "2x2-4096x4096"); i.put("alignment", "2x2"); i.put("block-size", "16x16"); i.put("block-count-range", "1-65536"); i.put("blocks-per-second-range", "1-8000000"); i.put("frame-rate-range", "1-240"); i.put("bitrate-range", "1-240000000"); i.put("feature-adaptive-playback", 0);
            if (m.endsWith("avc")) for (int x : new int[] {1, 2, 8, 0x10000, 0x80000}) p.add(new int[] {x, MediaCodecInfo.CodecProfileLevel.AVCLevel52}); else if (m.endsWith("hevc")) { p.add(new int[] {1, MediaCodecInfo.CodecProfileLevel.HEVCMainTierLevel52}); p.add(new int[] {2, MediaCodecInfo.CodecProfileLevel.HEVCMainTierLevel52}); } else if (m.endsWith("vp9")) p.add(new int[] {1, MediaCodecInfo.CodecProfileLevel.VP9Level52}); else if (m.endsWith("av01")) p.add(new int[] {1, MediaCodecInfo.CodecProfileLevel.AV1Level52});
        } else { i.put("sample-rate-ranges", "8000-192000"); i.put("max-channel-count", "8"); i.put("bitrate-range", "1-10000000"); if (m.endsWith("latm")) for (int x : new int[] {2, 5, 29}) p.add(new int[] {x, 0}); }
        MediaCodecInfo.CodecProfileLevel[] l = new MediaCodecInfo.CodecProfileLevel[p.size()]; for (int k = 0; k < l.length; k++) { l[k] = new MediaCodecInfo.CodecProfileLevel(); l[k].profile = p.get(k)[0]; l[k].level = p.get(k)[1]; }
        try { java.lang.reflect.Constructor<MediaCodecInfo.CodecCapabilities> c = MediaCodecInfo.CodecCapabilities.class.getDeclaredConstructor(l.getClass(), int[].class, boolean.class, Map.class, Map.class); c.setAccessible(true); return c.newInstance(l, colors, false, d, i); } catch (ReflectiveOperationException e) { throw new RuntimeException(e); }
    }
}
