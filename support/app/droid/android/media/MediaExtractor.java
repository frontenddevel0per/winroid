package droid.android.media;

import droid.Media;
import java.io.*;
import java.nio.ByteBuffer;
import java.util.*;

/** Нативные методы {@code android.media.MediaExtractor}. Первый параметр — сам объект. */
public final class MediaExtractor {
    private static final class St { Media m; final TreeSet<Integer> on = new TreeSet<>(); int[] at; int now = -1;
        /** Следующий по времени кадр среди выбранных дорожек. */
        void next() { now = -1; for (int i : on) if (at[i] < m.tracks.get(i).n && (now < 0 || m.tracks.get(i).pts[at[i]] < m.tracks.get(now).pts[at[now]])) now = i; } }
    private static final Map<android.media.MediaExtractor, St> ALL = Collections.synchronizedMap(new WeakHashMap<>());
    private static St of(android.media.MediaExtractor e) { St s = ALL.get(e); if (s == null || s.m == null) throw new IllegalStateException(); return s; }
    static void native_init() {}
    static void native_setup(android.media.MediaExtractor e) { ALL.put(e, new St()); }
    static void native_finalize(android.media.MediaExtractor e) { release(e); }
    static void release(android.media.MediaExtractor e) { St s = ALL.remove(e); if (s != null && s.m != null) s.m.close(); }
    private static void set(android.media.MediaExtractor e, Media.Source s) throws IOException { St x = ALL.get(e); if (x == null) throw new IOException("released"); x.m = new Media(s); x.at = new int[x.m.tracks.size()]; }
    static void setDataSource(android.media.MediaExtractor e, FileDescriptor fd, long at, long len) throws IOException { set(e, Media.file(fd, at, len)); }
    static void setDataSource(android.media.MediaExtractor e, android.media.MediaDataSource d) throws IOException { set(e, Media.data(d)); }
    static void nativeSetDataSource(android.media.MediaExtractor e, android.os.IBinder h, String path, String[] k, String[] v) throws IOException { Map<String, String> m = new HashMap<>(); if (k != null) for (int i = 0; i < k.length; i++) m.put(k[i], v[i]); set(e, Media.url(path, m)); }
    static int getTrackCount(android.media.MediaExtractor e) { St s = ALL.get(e); return s == null || s.m == null ? 0 : s.m.tracks.size(); }
    static Map<String, Object> getTrackFormatNative(android.media.MediaExtractor e, int i) { return new HashMap<>(of(e).m.tracks.get(i).format); }
    static Map<String, Object> getFileFormatNative(android.media.MediaExtractor e) { Map<String, Object> m = new HashMap<>(); m.put("mime", of(e).m.mime); return m; }
    static void selectTrack(android.media.MediaExtractor e, int i) { St s = of(e); if (i < 0 || i >= s.at.length) throw new IllegalArgumentException(); s.on.add(i); s.next(); }
    static void unselectTrack(android.media.MediaExtractor e, int i) { St s = of(e); s.on.remove(i); s.next(); }
    static void seekTo(android.media.MediaExtractor e, long us, int mode) {
        St s = of(e); long to = us; for (int i : s.on) if (s.m.tracks.get(i).video()) { Media.Track t = s.m.tracks.get(i); int k = t.seek(us); if (mode == 1 || mode == 2) for (int j = k + 1; j < t.n; j++) if (t.key[j]) { if (mode == 1 && t.pts[k] < us || mode == 2 && t.pts[j] - us < us - t.pts[k]) k = j; break; } s.at[i] = k; to = t.pts[k]; }
        for (int i : s.on) if (!s.m.tracks.get(i).video()) s.at[i] = s.m.tracks.get(i).seek(to); s.next();
    }
    static boolean advance(android.media.MediaExtractor e) { St s = of(e); if (s.now < 0) return false; s.at[s.now]++; s.next(); return s.now >= 0; }
    static int readSampleData(android.media.MediaExtractor e, ByteBuffer b, int at) { St s = of(e); if (s.now < 0) return -1; try { byte[] d = s.m.sample(s.m.tracks.get(s.now), s.at[s.now]); if (d.length > b.capacity() - at) throw new IllegalArgumentException(); ByteBuffer x = b.duplicate(); x.clear(); x.position(at); x.put(d); b.position(at).limit(at + d.length); return d.length; } catch (IOException x) { return -1; } }
    static int getSampleTrackIndex(android.media.MediaExtractor e) { return of(e).now; }
    static long getSampleTime(android.media.MediaExtractor e) { St s = of(e); return s.now < 0 ? -1 : s.m.tracks.get(s.now).pts[s.at[s.now]]; }
    static long getSampleSize(android.media.MediaExtractor e) { St s = of(e); return s.now < 0 ? -1 : s.m.tracks.get(s.now).size[s.at[s.now]]; }
    static int getSampleFlags(android.media.MediaExtractor e) { St s = of(e); return s.now < 0 ? -1 : s.m.tracks.get(s.now).key[s.at[s.now]] ? 1 : 0; }
    static boolean getSampleCryptoInfo(android.media.MediaExtractor e, android.media.MediaCodec.CryptoInfo i) { return false; }
    static long getCachedDuration(android.media.MediaExtractor e) { return -1; }
    static boolean hasCacheReachedEndOfStream(android.media.MediaExtractor e) { return true; }
    static List<Object> native_getAudioPresentations(android.media.MediaExtractor e, int i) { return new ArrayList<>(); }
}
