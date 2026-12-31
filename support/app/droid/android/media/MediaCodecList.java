package droid.android.media;

import droid.Codec;
import java.util.*;

/** Нативные методы {@code android.media.MediaCodecList}: то, что умеет система компьютера. */
public final class MediaCodecList {
    static void native_init() {}
    static int native_getCodecCount() { return Codec.types().length; }
    static Map<String, Object> native_getGlobalSettings() { return new HashMap<>(); }
    static String getCodecName(int i) { return Codec.name(Codec.types()[i]); }
    static String getCanonicalName(int i) { return getCodecName(i); }
    /** Ставит производитель, работает на железе. */
    static int getAttributes(int i) { return 2 | 8; }
    static String[] getSupportedTypes(int i) { return new String[] {Codec.types()[i]}; }
    static android.media.MediaCodecInfo.CodecCapabilities getCodecCapabilities(int i, String type) { return Codec.caps(type); }
    static int findCodecByName(String n) { String[] t = Codec.types(); for (int i = 0; i < t.length; i++) if (Codec.name(t[i]).equals(n)) return i; return -2; }
}
