package droid.android.media;

import android.media.AudioTrack;
import android.util.Log;
import droid.Media;
import droid.Player;
import java.io.*;
import java.util.*;
import java.util.concurrent.atomic.AtomicInteger;

/** Нативные методы {@code android.media.SoundPool}: короткие сигналы целиком в памяти. */
public final class SoundPool {
    private static final class St { Object ref; int max; final Map<Integer, byte[]> sound = new HashMap<>(); final Map<Integer, int[]> kind = new HashMap<>(); final Map<Integer, AudioTrack> play = new LinkedHashMap<>(); boolean mute; }
    private static final Map<android.media.SoundPool, St> ALL = Collections.synchronizedMap(new WeakHashMap<>());
    private static final AtomicInteger NEXT = new AtomicInteger(1);
    private static St of(android.media.SoundPool p) { St s = ALL.get(p); return s == null ? new St() : s; }
    static int native_setup(android.media.SoundPool p, Object ref, int max, Object attr) { St s = new St(); s.ref = ref; s.max = Math.max(1, max); ALL.put(p, s); return 0; }
    static void native_release(android.media.SoundPool p) { St s = ALL.remove(p); if (s != null) synchronized (s) { for (AudioTrack t : s.play.values()) t.release(); s.play.clear(); } }
    static int _load(android.media.SoundPool p, FileDescriptor fd, long at, long len, int prio) {
        St s = of(p); int id = NEXT.getAndIncrement(); Media.Source f; try { f = Media.file(fd, at, len); } catch (IOException e) { return 0; }
        new Thread(() -> { int st = -1; try (Media m = new Media(f)) { int[] k = new int[2]; byte[] b = Player.sound(m, k); synchronized (s) { s.sound.put(id, b); s.kind.put(id, k); } st = 0; } catch (IOException | RuntimeException e) { Log.w("droid", "звук не загружен: " + e); f.close(); }
            try { java.lang.reflect.Method x = android.media.SoundPool.class.getDeclaredMethod("postEventFromNative", Object.class, int.class, int.class, int.class, Object.class); x.setAccessible(true); x.invoke(null, s.ref, 1, id, st, null); } catch (ReflectiveOperationException e) { Log.w("droid", "звук", e); } }, "sound-load").start(); return id;
    }
    static boolean unload(android.media.SoundPool p, int id) { St s = of(p); synchronized (s) { return s.sound.remove(id) != null; } }
    static int _play(android.media.SoundPool p, int id, float l, float r, int prio, int loop, float rate) {
        St s = of(p); synchronized (s) {
            byte[] b = s.sound.get(id); int[] k = s.kind.get(id); if (b == null || b.length == 0) return 0; s.play.values().removeIf(t -> { boolean e = t.getPlaybackHeadPosition() * 2L * t.getChannelCount() >= t.getBufferSizeInFrames() * 2L * t.getChannelCount() && loopEnded(t); if (e) t.release(); return e; });
            while (s.play.size() >= s.max) { Integer o = s.play.keySet().iterator().next(); s.play.remove(o).release(); }
            AudioTrack t = new AudioTrack(3, k[0], k[1] == 1 ? 4 : 12, 2, b.length, AudioTrack.MODE_STATIC); t.write(b, 0, b.length); if (loop != 0) t.setLoopPoints(0, b.length / 2 / k[1], loop); t.setStereoVolume(s.mute ? 0 : l, s.mute ? 0 : r); if (rate != 1) t.setPlaybackRate((int) (k[0] * rate)); t.play(); int n = NEXT.getAndIncrement(); s.play.put(n, t); return n;
        }
    }
    private static boolean loopEnded(AudioTrack t) { return true; }
    private static void with(android.media.SoundPool p, int n, java.util.function.Consumer<AudioTrack> f) { St s = of(p); synchronized (s) { AudioTrack t = s.play.get(n); if (t != null) f.accept(t); } }
    static void stop(android.media.SoundPool p, int n) { with(p, n, t -> { t.release(); of(p).play.remove(n); }); }
    static void pause(android.media.SoundPool p, int n) { with(p, n, AudioTrack::pause); }
    static void resume(android.media.SoundPool p, int n) { with(p, n, AudioTrack::play); }
    static void autoPause(android.media.SoundPool p) { St s = of(p); synchronized (s) { for (AudioTrack t : s.play.values()) t.pause(); } }
    static void autoResume(android.media.SoundPool p) { St s = of(p); synchronized (s) { for (AudioTrack t : s.play.values()) t.play(); } }
    static void _setVolume(android.media.SoundPool p, int n, float l, float r) { with(p, n, t -> t.setStereoVolume(l, r)); }
    static void _mute(android.media.SoundPool p, boolean on) { of(p).mute = on; }
    static void setLoop(android.media.SoundPool p, int n, int k) {}
    static void setPriority(android.media.SoundPool p, int n, int k) {}
    static void setRate(android.media.SoundPool p, int n, float k) { with(p, n, t -> t.setPlaybackRate((int) (t.getSampleRate() * k))); }
}
