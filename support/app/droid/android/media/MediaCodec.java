package droid.android.media;

import android.view.Surface;
import droid.Codec;
import java.nio.ByteBuffer;
import java.util.Map;

/** Нативные методы {@code android.media.MediaCodec}. Первый параметр — сам объект. */
public final class MediaCodec {
    private static Codec of(android.media.MediaCodec c) { return Codec.of(c); }
    static void native_init() {}
    static void native_setup(android.media.MediaCodec c, String n, boolean type, boolean encoder) throws java.io.IOException { Codec.make(c, n, type, encoder); }
    static void native_configure(android.media.MediaCodec c, String[] k, Object[] v, Surface s, android.media.MediaCrypto x, android.os.IHwBinder d, int flags) { if (x != null) throw new IllegalArgumentException("защищённое видео не поддерживается"); of(c).configure(k, v, s); }
    static void native_start(android.media.MediaCodec c) { of(c).start(c); }
    static void native_stop(android.media.MediaCodec c) { of(c).stop(); }
    static void native_reset(android.media.MediaCodec c) { of(c).stop(); }
    static void native_flush(android.media.MediaCodec c) { of(c).flush(); }
    static void native_release(android.media.MediaCodec c) { Codec.release(c); }
    static void native_finalize(android.media.MediaCodec c) { Codec.release(c); }
    static void native_setCallback(android.media.MediaCodec c, android.media.MediaCodec.Callback b) { of(c).callback(b != null); }
    static void native_setSurface(android.media.MediaCodec c, Surface s) { of(c).surface(s); }
    static void native_enableOnFrameRenderedListener(android.media.MediaCodec c, boolean on) {}
    static int native_dequeueInputBuffer(android.media.MediaCodec c, long us) { return of(c).dequeueIn(us); }
    static void native_queueInputBuffer(android.media.MediaCodec c, int i, int at, int size, long pts, int flags) { of(c).queue(i, at, size, pts, flags); }
    static int native_dequeueOutputBuffer(android.media.MediaCodec c, android.media.MediaCodec.BufferInfo b, long us) { return of(c).dequeueOut(b, us); }
    static void releaseOutputBuffer(android.media.MediaCodec c, int i, boolean show, boolean timed, long ns) { of(c).release(i, show, timed ? ns : 0); }
    static Map<String, Object> getFormatNative(android.media.MediaCodec c, boolean in) { return of(c).format(in); }
    static Map<String, Object> getOutputFormatNative(android.media.MediaCodec c, int i) { return of(c).format(false); }
    static ByteBuffer getBuffer(android.media.MediaCodec c, boolean in, int i) { return of(c).buffer(in, i); }
    static ByteBuffer[] getBuffers(android.media.MediaCodec c, boolean in) { return of(c).buffers(in); }
    static android.media.Image getImage(android.media.MediaCodec c, boolean in, int i) { return null; }
    static String getCanonicalName(android.media.MediaCodec c) { return of(c).name; }
    static android.media.MediaCodecInfo getOwnCodecInfo(android.media.MediaCodec c) { return android.media.MediaCodecList.getInfoFor(of(c).name); }
    static void setParameters(android.media.MediaCodec c, String[] k, Object[] v) {}
    static void setVideoScalingMode(android.media.MediaCodec c, int m) {}
    static void signalEndOfInputStream(android.media.MediaCodec c) { throw new IllegalStateException("не кодировщик"); }
}
