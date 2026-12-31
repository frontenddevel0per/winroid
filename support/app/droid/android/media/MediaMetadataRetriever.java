package droid.android.media;

import android.graphics.Bitmap;
import droid.Media;
import droid.Player;
import java.io.*;
import java.util.*;

/** Нативные методы {@code android.media.MediaMetadataRetriever}: сведения о ролике и кадр для превью. */
public final class MediaMetadataRetriever {
    private static final Map<android.media.MediaMetadataRetriever, Media> ALL = Collections.synchronizedMap(new WeakHashMap<>());
    private static Media of(android.media.MediaMetadataRetriever r) { Media m = ALL.get(r); if (m == null) throw new IllegalStateException("No retriever available"); return m; }
    private static void set(android.media.MediaMetadataRetriever r, Media.Source s) { try { release(r); ALL.put(r, new Media(s)); } catch (IOException e) { s.close(); throw new RuntimeException("setDataSource failed: status = 0x80000000", e); } }
    static void native_init() {}
    static void native_setup(android.media.MediaMetadataRetriever r) {}
    static void native_finalize(android.media.MediaMetadataRetriever r) { release(r); }
    static void release(android.media.MediaMetadataRetriever r) { Media m = ALL.remove(r); if (m != null) m.close(); }
    static void setDataSource(android.media.MediaMetadataRetriever r, FileDescriptor fd, long at, long len) { try { set(r, Media.file(fd, at, len)); } catch (IOException e) { throw new RuntimeException("setDataSource failed: status = 0x80000000", e); } }
    static void _setDataSource(android.media.MediaMetadataRetriever r, android.media.MediaDataSource d) { set(r, Media.data(d)); }
    static void _setDataSource(android.media.MediaMetadataRetriever r, android.os.IBinder h, String u, String[] k, String[] v) { Map<String, String> m = new HashMap<>(); if (k != null) for (int i = 0; i < k.length; i++) m.put(k[i], v[i]); set(r, Media.url(u, m)); }
    static String nativeExtractMetadata(android.media.MediaMetadataRetriever r, int k) {
        Media m = of(r); Media.Track a = null, v = null; for (Media.Track t : m.tracks) if (t.video()) v = v == null ? t : v; else a = a == null ? t : a;
        switch (k) {
            case 9: return String.valueOf(m.duration / 1000); case 10: return String.valueOf(m.tracks.size()); case 12: return m.mime; case 16: return a == null ? null : "yes"; case 17: return v == null ? null : "yes";
            case 18: return v == null ? null : String.valueOf(v.num("width")); case 19: return v == null ? null : String.valueOf(v.num("height")); case 24: return v == null ? null : String.valueOf(v.turn); case 32: return v == null ? null : String.valueOf(v.n); case 25: return v == null || v.num("frame-rate") == 0 ? null : String.valueOf(v.num("frame-rate"));
            case 20: { long n = 0; for (Media.Track t : m.tracks) for (int i = 0; i < t.n; i++) n += t.size[i]; return m.duration == 0 ? null : String.valueOf(n * 8000000 / m.duration); } default: return null;
        }
    }
    private static Bitmap fit(Bitmap b, int w, int h) { if (b == null || w <= 0 || h <= 0) return b; float k = Math.min((float) w / b.getWidth(), (float) h / b.getHeight()); return Bitmap.createScaledBitmap(b, Math.max(1, Math.round(b.getWidth() * k)), Math.max(1, Math.round(b.getHeight() * k)), true); }
    static Bitmap _getFrameAtTime(android.media.MediaMetadataRetriever r, long us, int mode, int w, int h, android.media.MediaMetadataRetriever.BitmapParams p) { return fit(Player.frame(of(r), us, mode == 3), w, h); }
    static List<Bitmap> _getFrameAtIndex(android.media.MediaMetadataRetriever r, int at, int n, android.media.MediaMetadataRetriever.BitmapParams p) { List<Bitmap> l = new ArrayList<>(); for (Media.Track t : of(r).tracks) if (t.video()) for (int i = at; i < Math.min(t.n, at + n); i++) { Bitmap b = Player.frame(of(r), t.pts[i], true); if (b != null) l.add(b); } return l; }
    static byte[] getEmbeddedPicture(android.media.MediaMetadataRetriever r, int type) { return null; }
}
