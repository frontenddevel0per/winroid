package droid.android.media;

import android.os.Parcel;
import android.view.Surface;
import droid.Media;
import droid.Player;
import java.io.*;
import java.util.*;

/** Нативные методы {@code android.media.MediaPlayer}. Первый параметр — сам объект. */
public final class MediaPlayer {
    private static Player of(android.media.MediaPlayer p) { return Player.of(p); }
    static void native_init() {}
    static void native_setup(android.media.MediaPlayer p, Object ref) { Player.make(p, ref); }
    static void native_finalize(android.media.MediaPlayer p) { Player.release(p); }
    static void _release(android.media.MediaPlayer p) { Player.release(p); }
    static void _reset(android.media.MediaPlayer p) { of(p).reset(); }
    static void _setDataSource(android.media.MediaPlayer p, FileDescriptor fd, long at, long len) throws IOException { Media.Source s = Media.file(fd, at, len); of(p).source(() -> s); }
    static void _setDataSource(android.media.MediaPlayer p, android.media.MediaDataSource d) { of(p).source(() -> Media.data(d)); }
    static void nativeSetDataSource(android.media.MediaPlayer p, android.os.IBinder h, String path, String[] k, String[] v) { Map<String, String> m = new HashMap<>(); if (k != null) for (int i = 0; i < k.length; i++) m.put(k[i], v[i]); of(p).source(() -> Media.url(path, m)); }
    static void _setVideoSurface(android.media.MediaPlayer p, Surface s) { of(p).surface(s); }
    static void _prepare(android.media.MediaPlayer p) throws IOException { of(p).prepare(); }
    static void prepareAsync(android.media.MediaPlayer p) { of(p).prepareAsync(); }
    static void _start(android.media.MediaPlayer p) { of(p).start(); }
    static void _pause(android.media.MediaPlayer p) { of(p).pause(); }
    static void _stop(android.media.MediaPlayer p) { of(p).stop(); }
    static void _seekTo(android.media.MediaPlayer p, long ms, int mode) { of(p).seek(ms, true); }
    static void _setVolume(android.media.MediaPlayer p, float l, float r) { of(p).volume(l, r); }
    static boolean isPlaying(android.media.MediaPlayer p) { return of(p).playing(); }
    static int getCurrentPosition(android.media.MediaPlayer p) { return of(p).position(); }
    static int getDuration(android.media.MediaPlayer p) { return of(p).duration(); }
    static int getVideoWidth(android.media.MediaPlayer p) { return of(p).width(); }
    static int getVideoHeight(android.media.MediaPlayer p) { return of(p).height(); }
    static void setLooping(android.media.MediaPlayer p, boolean on) { of(p).loop = on; }
    static boolean isLooping(android.media.MediaPlayer p) { return of(p).loop; }
    static void _setAudioStreamType(android.media.MediaPlayer p, int s) { of(p).stream(s); }
    static int _getAudioStreamType(android.media.MediaPlayer p) { return of(p).stream(); }
    static int getAudioSessionId(android.media.MediaPlayer p) { return of(p).session; }
    static void setAudioSessionId(android.media.MediaPlayer p, int s) { of(p).session = s; }
    static void setPlaybackParams(android.media.MediaPlayer p, android.media.PlaybackParams x) { float s = x.getSpeed(); if (s == 0) { of(p).pause(); return; } of(p).speed(s); of(p).start(); }
    static android.media.PlaybackParams getPlaybackParams(android.media.MediaPlayer p) { return new android.media.PlaybackParams().allowDefaults().setSpeed(of(p).speed()); }
    static boolean setParameter(android.media.MediaPlayer p, int k, Parcel v) { return true; }
    /** Дорожки: `INVOKE_ID_GET_TRACK_INFO` ждёт список, остальное — «не умею». */
    static int native_invoke(android.media.MediaPlayer p, Parcel in, Parcel out) { out.writeInt(0); out.setDataPosition(0); return 0; }
    static boolean native_getMetadata(android.media.MediaPlayer p, boolean a, boolean b, Parcel r) { return false; }
    static int native_setMetadataFilter(android.media.MediaPlayer p, Parcel r) { return 0; }
    static int native_setRetransmitEndpoint(android.media.MediaPlayer p, String a, int b) { return 0; }
}
