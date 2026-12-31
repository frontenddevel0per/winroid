package droid;

import android.media.*;
import android.os.SystemClock;
import android.util.Log;
import android.view.Surface;
import java.io.IOException;
import java.lang.ref.WeakReference;
import java.lang.reflect.Method;
import java.nio.ByteBuffer;
import java.util.*;

/** Проигрыватель за {@link MediaPlayer}: дорожки из {@link Media}, декодеры — {@link MediaCodec}, часы — звук, а без него системные. */
public final class Player {
    private static final Map<MediaPlayer, Player> ALL = Collections.synchronizedMap(new WeakHashMap<>());
    private static Method post;
    public static Player of(MediaPlayer p) { Player x = ALL.get(p); if (x == null) throw new IllegalStateException(); return x; }
    public static void make(MediaPlayer p, Object ref) { ALL.put(p, new Player(ref)); mark(p, 1); }
    /** Без этого `MediaPlayer` считает себя закрытым и молча выбрасывает события. */
    private static void mark(MediaPlayer p, long v) { try { java.lang.reflect.Field f = MediaPlayer.class.getDeclaredField("mNativeContext"); f.setAccessible(true); f.setLong(p, v); } catch (ReflectiveOperationException e) { throw new RuntimeException(e); } }
    public static void release(MediaPlayer p) { Player x = ALL.remove(p); if (x != null) { mark(p, 0); x.reset(); } }

    public interface Open { Media.Source open() throws IOException; }
    private final Object ref;
    private Open from; private Media m; private Surface to; private Work audio, video;
    private volatile boolean playing, ready, done; public volatile boolean loop; private volatile float left = 1, right = 1, speed = 1; private int stream = 3; public int session;
    private volatile int turn; // номер перемотки: потоки сбрасываются, увидев новый
    private long base, since; private int width, height;
    private Player(Object r) { ref = r; }
    private void say(int what, int a, int b) {
        try { if (post == null) { Method x = MediaPlayer.class.getDeclaredMethod("postEventFromNative", Object.class, int.class, int.class, int.class, Object.class); x.setAccessible(true); post = x; } post.invoke(null, ref, what, a, b, null); } catch (ReflectiveOperationException e) { throw new RuntimeException(e); }
    }
    public synchronized void source(Open o) { if (from != null) throw new IllegalStateException(); from = o; }
    public void prepare() throws IOException {
        Open o; synchronized (this) { if (from == null || ready) throw new IllegalStateException(); o = from; } Media x = new Media(o.open());
        synchronized (this) { if (from != o) { x.close(); throw new IllegalStateException(); } m = x; ready = true; for (Media.Track t : m.tracks) if (t.video() && width == 0) { boolean r = t.turn % 180 != 0; width = t.num(r ? "height" : "width"); height = t.num(r ? "width" : "height"); } }
        if (width > 0) say(5, width, height); say(1, 0, 0);
    }
    public void prepareAsync() { if (from == null || ready) throw new IllegalStateException(); new Thread(() -> { try { prepare(); } catch (IOException | RuntimeException e) { Log.w("droid", "проигрыватель: " + e); if (from != null) say(100, 1, -1004); } }, "player-prepare").start(); }
    private void need() { if (!ready) throw new IllegalStateException(); }
    public synchronized void start() {
        need(); if (playing) return; if (done) { done = false; seek(0, false); } playing = true; since = SystemClock.elapsedRealtimeNanos();
        if (audio == null) for (Media.Track t : m.tracks) if (!t.video()) { audio = new Work(t); audio.start(); break; }
        if (video == null) for (Media.Track t : m.tracks) if (t.video()) { video = new Work(t); video.start(); break; }
        if (audio != null) audio.wake(); notifyAll(); say(6, 0, 0);
    }
    public synchronized void pause() { need(); if (!playing) return; base = now(); playing = false; if (audio != null) audio.hush(); notifyAll(); say(7, 0, 0); }
    public synchronized void stop() { need(); playing = false; ready = false; quit(); base = 0; }
    private void quit() { if (audio != null) audio.quit = true; if (video != null) video.quit = true; audio = video = null; turn++; notifyAll(); }
    public synchronized void reset() { playing = false; ready = false; done = false; quit(); if (m != null) { Media x = m; new Thread(x::close).start(); } m = null; from = null; base = 0; width = height = 0; to = null; }
    public void seek(long ms, boolean tell) { synchronized (this) { need(); base = Math.max(0, Math.min(ms * 1000, m.duration)); since = SystemClock.elapsedRealtimeNanos(); done = false; turn++; if (audio != null) audio.hush(); notifyAll(); } if (tell) say(4, 0, 0); }
    /** Где мы сейчас, мкс. */
    private synchronized long now() { if (!playing) return base; Work a = audio; if (a != null) { long t = a.clock(); if (t >= 0) return t; if (!a.over) return base; } return base + (long) ((SystemClock.elapsedRealtimeNanos() - since) / 1000 * speed); }
    public int position() { return (int) (Math.min(now(), m == null ? 0 : m.duration) / 1000); }
    public int duration() { return m == null ? -1 : (int) (m.duration / 1000); }
    public boolean playing() { return playing; }
    public int width() { return width; } public int height() { return height; }
    public void volume(float l, float r) { left = l; right = r; Work a = audio; if (a != null && a.out != null) a.out.setStereoVolume(l, r); }
    public void speed(float s) { synchronized (this) { base = now(); since = SystemClock.elapsedRealtimeNanos(); speed = s; } Work a = audio; if (a != null && a.out != null) a.out.setPlaybackRate((int) (a.rate * s)); }
    public float speed() { return speed; }
    public synchronized void surface(Surface s) { to = s; if (video != null) { Work v = video; video.quit = true; video = null; notifyAll(); if (playing) { base = now(); since = SystemClock.elapsedRealtimeNanos(); for (Media.Track t : m.tracks) if (t == v.t) { video = new Work(t); video.start(); } } } }
    private void finished(Work w) {
        synchronized (this) { if (w.quit) return; w.over = true; if (audio != null && !audio.over || video != null && !video.over) return; if (loop) { base = 0; since = SystemClock.elapsedRealtimeNanos(); turn++; notifyAll(); return; } base = m.duration; playing = false; done = true; } say(2, 0, 0);
    }

    private final class Work extends Thread {
        final Media.Track t; volatile boolean quit, over; AudioTrack out; int rate; private long first = -1; private int seen = -1; private Media at = m;
        Work(Media.Track x) { super("player-" + x.mime); t = x; }
        long clock() { AudioTrack o = out; long f = first; return o == null || f < 0 || seen != turn ? -1 : f + (o.getPlaybackHeadPosition() & 0xffffffffL) * 1000000 / rate; }
        void hush() { AudioTrack o = out; if (o != null) o.pause(); }
        void wake() { AudioTrack o = out; if (o != null) o.play(); }
        @Override public void run() {
            MediaCodec c = null;
            try {
                Surface s = to; if (t.video() && s == null) { synchronized (Player.this) { while (!quit && to == null) { if (audio == null || audio.over) { finishedLater(); return; } Player.this.wait(200); } s = to; } if (quit) return; }
                c = MediaCodec.createDecoderByType(t.mime); c.configure(MediaFormat(), t.video() ? s : null, null, 0); c.start(); MediaCodec.BufferInfo b = new MediaCodec.BufferInfo(); int i = 0; long want = 0; boolean fed = false, shown = false;
                while (!quit) {
                    if (seen != turn) { if (seen >= 0) c.flush(); synchronized (Player.this) { seen = turn; want = base; over = false; } first = -1; if (out != null) { out.pause(); out.flush(); } i = t.seek(want); fed = false; }
                    if (over) { synchronized (Player.this) { while (!quit && seen == turn) Player.this.wait(500); } continue; }
                    if (!playing && (shown || !t.video())) { synchronized (Player.this) { while (!quit && !playing && seen == turn) Player.this.wait(500); } if (seen != turn) shown = false; continue; }
                    for (int k; !fed && (k = c.dequeueInputBuffer(0)) >= 0; ) { if (i >= t.n) { c.queueInputBuffer(k, 0, 0, 0, MediaCodec.BUFFER_FLAG_END_OF_STREAM); fed = true; } else { byte[] d = at.sample(t, i); c.getInputBuffer(k).put(d); c.queueInputBuffer(k, 0, d.length, t.pts[i], 0); i++; } }
                    int k = c.dequeueOutputBuffer(b, 5000); if (k < 0) continue; boolean end = (b.flags & MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0;
                    if (b.size > 0 && b.presentationTimeUs + (t.video() ? 0 : 20000) >= want) { if (t.video()) { shown = true; show(c, k, b.presentationTimeUs); if (first < 0) { first = 0; say(200, 3, 0); } } else { play(c.getOutputBuffer(k), b, c); c.releaseOutputBuffer(k, false); } } else c.releaseOutputBuffer(k, false);
                    if (end && seen == turn) { if (out != null) { long n = out.getPlaybackHeadPosition(); out.stop(); for (int z = 0; z < 40 && !quit && seen == turn && playing; z++) { Thread.sleep(25); long y = out.getPlaybackHeadPosition(); if (y == n && z > 2) break; n = y; } } if (seen == turn) finished(this); }
                }
            } catch (InterruptedException e) { /* закрывают */ } catch (IOException | RuntimeException e) { if (!quit) { Log.w("droid", "проигрыватель, " + t.mime, e); over = true; if (audio == null || audio == this || audio.over) say(100, 1, -1010); } } finally { if (c != null) try { c.release(); } catch (RuntimeException e) { /* уже */ } AudioTrack o = out; out = null; if (o != null) o.release(); }
        }
        private void finishedLater() { finished(this); }
        private MediaFormat MediaFormat() { return Player.format(t); }
        private void show(MediaCodec c, int k, long pts) throws InterruptedException {
            for (;;) { if (quit || seen != turn) { c.releaseOutputBuffer(k, false); return; } long d = pts - now(); if (!playing || d <= 5000) { c.releaseOutputBuffer(k, d > -100000 || !playing); return; } Thread.sleep(Math.min(20, d / 1000)); }
        }
        private void play(ByteBuffer d, MediaCodec.BufferInfo b, MediaCodec c) {
            if (out == null) {
                MediaFormat f = c.getOutputFormat(); rate = f.getInteger("sample-rate"); int ch = f.getInteger("channel-count"), enc = f.containsKey("pcm-encoding") ? f.getInteger("pcm-encoding") : 2; int mask = ch == 1 ? 4 : ch == 2 ? 12 : ch == 6 ? 252 : 6396;
                out = new AudioTrack(new AudioAttributes.Builder().setLegacyStreamType(stream).build(), new AudioFormat.Builder().setSampleRate(rate).setChannelMask(mask).setEncoding(enc).build(), Math.max(AudioTrack.getMinBufferSize(rate, mask, enc), rate / 5 * ch * 2), AudioTrack.MODE_STREAM, session); out.setStereoVolume(left, right); if (speed != 1) out.setPlaybackRate((int) (rate * speed));
            }
            if (first < 0) first = b.presentationTimeUs; if (playing) out.play(); d.position(b.offset).limit(b.offset + b.size);
            while (d.hasRemaining() && !quit && seen == turn) { if (out.write(d, d.remaining(), AudioTrack.WRITE_BLOCKING) < 0) return; if (d.hasRemaining()) try { Thread.sleep(20); } catch (InterruptedException e) { return; } }
        }
    }
    public static MediaFormat format(Media.Track t) { try { java.lang.reflect.Constructor<MediaFormat> c = MediaFormat.class.getDeclaredConstructor(Map.class); c.setAccessible(true); return c.newInstance(new HashMap<>(t.format)); } catch (ReflectiveOperationException e) { throw new RuntimeException(e); } }
    public void stream(int s) { stream = s; }
    public int stream() { return stream; }

    // ---- одиночный кадр и целый звук ----
    /** Кадр видео рядом с `us`. */
    public static android.graphics.Bitmap frame(Media m, long us, boolean exact) {
        for (Media.Track t : m.tracks) if (t.video()) {
            MediaCodec c = null; if (us < 0) us = 0;
            try {
                c = MediaCodec.createDecoderByType(t.mime); c.configure(format(t), null, null, 0); c.start(); MediaCodec.BufferInfo b = new MediaCodec.BufferInfo(); int i = t.seek(us); long end = SystemClock.uptimeMillis() + 8000; boolean fed = false; android.graphics.Bitmap last = null;
                while (SystemClock.uptimeMillis() < end) {
                    for (int k; !fed && (k = c.dequeueInputBuffer(0)) >= 0; ) { if (i >= t.n) { c.queueInputBuffer(k, 0, 0, 0, 4); fed = true; } else { byte[] d = m.sample(t, i); c.getInputBuffer(k).put(d); c.queueInputBuffer(k, 0, d.length, t.pts[i++], 0); } }
                    int k = c.dequeueOutputBuffer(b, 5000); if (k < 0) continue; boolean fin = (b.flags & 4) != 0; if (b.size > 0 && (!exact || b.presentationTimeUs >= us || last == null)) { last = Codec.of(c).picture(k, t.turn); if (!exact || b.presentationTimeUs >= us) return last; } if (fin) return last; c.releaseOutputBuffer(k, false);
                } return last;
            } catch (IOException | RuntimeException e) { Log.w("droid", "кадр видео", e); return null; } finally { if (c != null) c.release(); }
        } return null;
    }
    /** Весь звук файла (короткие сигналы `SoundPool`): 16 бит; `f` — частота и каналы. */
    public static byte[] sound(Media m, int[] f) throws IOException {
        for (Media.Track t : m.tracks) if (!t.video()) {
            MediaCodec c = MediaCodec.createDecoderByType(t.mime);
            try {
                c.configure(format(t), null, null, 0); c.start(); MediaCodec.BufferInfo b = new MediaCodec.BufferInfo(); java.io.ByteArrayOutputStream o = new java.io.ByteArrayOutputStream(); int i = 0; boolean fed = false;
                while (o.size() < 8 << 20) {
                    for (int k; !fed && (k = c.dequeueInputBuffer(0)) >= 0; ) { if (i >= t.n) { c.queueInputBuffer(k, 0, 0, 0, 4); fed = true; } else { byte[] d = m.sample(t, i); c.getInputBuffer(k).put(d); c.queueInputBuffer(k, 0, d.length, t.pts[i++], 0); } }
                    int k = c.dequeueOutputBuffer(b, 5000); if (k < 0) continue; if (b.size > 0) { byte[] d = new byte[b.size]; c.getOutputBuffer(k).get(d); o.write(d); } c.releaseOutputBuffer(k, false); if ((b.flags & 4) != 0) break;
                } MediaFormat r = c.getOutputFormat(); f[0] = r.getInteger("sample-rate"); f[1] = r.getInteger("channel-count"); return o.toByteArray();
            } finally { c.release(); }
        } throw new IOException("звука нет");
    }
}
