package droid;

import android.graphics.SurfaceTexture;
import android.view.Surface;
import android.view.SurfaceHolder;

/** EGL движка: вход для {@code EGL14} и {@code EGLImpl}. Ручки — числа, 0 — «нет». */
public final class Gl {
    /** Имя функции C и её аргументы; списки и ответы — в массивах. */
    public static native long egl(String name, long a, long b, long c, long d, int[] p, int[] q);
    public static native String text(int name);
    static native long layer(Surface s);
    public static long call(String n, long a, long b, long c, long d) { return egl(n, a, b, c, d, null, null); }
    /** Кусок массива от {@code at}: движок читает с начала. */
    public static int[] from(int[] v, int at) { return v == null || at == 0 ? v : java.util.Arrays.copyOfRange(v, at, v.length); }
    /** Функции, что пишут одно-два числа. */
    public static boolean put(String n, long a, long b, long c, int[] v, int at, int k) {
        int[] r = new int[2]; boolean ok = egl(n, a, b, c, 0, r, null) != 0;
        if (ok && v != null) System.arraycopy(r, 0, v, at, k);
        return ok;
    }
    public static Surface surface(Object w) {
        if (w instanceof Surface) return (Surface) w;
        if (w instanceof SurfaceHolder) return ((SurfaceHolder) w).getSurface();
        if (w instanceof SurfaceTexture) return new Surface((SurfaceTexture) w);
        throw new IllegalArgumentException("Make sure the SurfaceView or associated SurfaceHolder has a valid Surface");
    }
    public static long window(long display, long config, Object w, int[] attrs) {
        Surface s = surface(w);
        return s == null || !s.isValid() ? 0 : egl("eglCreateWindowSurface", display, config, layer(s), 0, attrs, null);
    }
}
