package droid.com.google.android.gles_jni;

import com.google.android.gles_jni.EGLConfigImpl;
import droid.Gl;
import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import javax.microedition.khronos.egl.EGLConfig;
import javax.microedition.khronos.egl.EGLContext;
import javax.microedition.khronos.egl.EGLDisplay;
import javax.microedition.khronos.egl.EGLSurface;

/** Нативные методы старого EGL (на нём стоит {@code GLSurfaceView}). Первый параметр — сам объект. */
public final class EGLImpl {
    private static long get(Object o, String f) { if (o == null) return 0; try { Field x = o.getClass().getDeclaredField(f); x.setAccessible(true); return x.getLong(o); } catch (ReflectiveOperationException e) { throw new IllegalArgumentException(e); } }
    private static long d(EGLDisplay o) { return get(o, "mEGLDisplay"); }
    private static long c(EGLConfig o) { return get(o, "mEGLConfig"); }
    private static long x(EGLContext o) { return get(o, "mEGLContext"); }
    private static long s(EGLSurface o) { return get(o, "mEGLSurface"); }

    static void _nativeClassInit() {}
    static int getInitCount(EGLDisplay d) { return 1; }
    static boolean eglInitialize(com.google.android.gles_jni.EGLImpl t, EGLDisplay d, int[] v) { return Gl.put("eglInitialize", d(d), 0, 0, v, 0, 2); }
    static boolean eglQueryContext(com.google.android.gles_jni.EGLImpl t, EGLDisplay d, EGLContext c, int a, int[] v) { return Gl.put("eglQueryContext", d(d), x(c), a, v, 0, 1); }
    static boolean eglQuerySurface(com.google.android.gles_jni.EGLImpl t, EGLDisplay d, EGLSurface s, int a, int[] v) { return Gl.put("eglQuerySurface", d(d), s(s), a, v, 0, 1); }
    static boolean eglReleaseThread(com.google.android.gles_jni.EGLImpl t) { return Gl.call("eglReleaseThread", 0, 0, 0, 0) != 0; }
    private static boolean list(String n, EGLDisplay d, int[] a, EGLConfig[] out, int size, int[] num) {
        int[] ids = out == null ? null : new int[16]; long k = Gl.egl(n, d(d), size, 0, 0, a, ids);
        if (k < 0) return false;
        try {
            Constructor<EGLConfigImpl> m = EGLConfigImpl.class.getDeclaredConstructor(long.class); m.setAccessible(true);
            if (out != null) for (int i = 0; i < k; i++) out[i] = m.newInstance((long) ids[i]);
        } catch (ReflectiveOperationException e) { throw new RuntimeException(e); }
        if (num != null) num[0] = (int) k;
        return true;
    }
    static boolean eglChooseConfig(com.google.android.gles_jni.EGLImpl t, EGLDisplay d, int[] a, EGLConfig[] out, int size, int[] num) { return list("eglChooseConfig", d, a, out, size, num); }
    static boolean eglGetConfigs(com.google.android.gles_jni.EGLImpl t, EGLDisplay d, EGLConfig[] out, int size, int[] num) { return list("eglGetConfigs", d, null, out, size, num); }
    static boolean eglGetConfigAttrib(com.google.android.gles_jni.EGLImpl t, EGLDisplay d, EGLConfig c, int a, int[] v) { return Gl.put("eglGetConfigAttrib", d(d), c(c), a, v, 0, 1); }
    static int eglGetError(com.google.android.gles_jni.EGLImpl t) { return (int) Gl.call("eglGetError", 0, 0, 0, 0); }
    static boolean eglDestroyContext(com.google.android.gles_jni.EGLImpl t, EGLDisplay d, EGLContext c) { return Gl.call("eglDestroyContext", d(d), x(c), 0, 0) != 0; }
    static boolean eglDestroySurface(com.google.android.gles_jni.EGLImpl t, EGLDisplay d, EGLSurface s) { return Gl.call("eglDestroySurface", d(d), s(s), 0, 0) != 0; }
    static boolean eglMakeCurrent(com.google.android.gles_jni.EGLImpl t, EGLDisplay d, EGLSurface a, EGLSurface b, EGLContext c) { return Gl.call("eglMakeCurrent", d(d), s(a), s(b), x(c)) != 0; }
    static String eglQueryString(com.google.android.gles_jni.EGLImpl t, EGLDisplay d, int n) { return Gl.text(n); }
    static boolean eglSwapBuffers(com.google.android.gles_jni.EGLImpl t, EGLDisplay d, EGLSurface s) { return Gl.call("eglSwapBuffers", d(d), s(s), 0, 0) != 0; }
    static boolean eglTerminate(com.google.android.gles_jni.EGLImpl t, EGLDisplay d) { return true; }
    static boolean eglCopyBuffers(com.google.android.gles_jni.EGLImpl t, EGLDisplay d, EGLSurface s, Object p) { return false; }
    static boolean eglWaitGL(com.google.android.gles_jni.EGLImpl t) { return Gl.call("eglWaitGL", 0, 0, 0, 0) != 0; }
    static boolean eglWaitNative(com.google.android.gles_jni.EGLImpl t, int e, Object b) { return true; }
    static long _eglCreateContext(com.google.android.gles_jni.EGLImpl t, EGLDisplay d, EGLConfig c, EGLContext s, int[] a) { return Gl.egl("eglCreateContext", d(d), c(c), x(s), 0, a, null); }
    static long _eglCreatePbufferSurface(com.google.android.gles_jni.EGLImpl t, EGLDisplay d, EGLConfig c, int[] a) { return Gl.egl("eglCreatePbufferSurface", d(d), c(c), 0, 0, a, null); }
    static void _eglCreatePixmapSurface(com.google.android.gles_jni.EGLImpl t, EGLSurface s, EGLDisplay d, EGLConfig c, Object p, int[] a) { throw new UnsupportedOperationException("eglCreatePixmapSurface"); }
    static long _eglCreateWindowSurface(com.google.android.gles_jni.EGLImpl t, EGLDisplay d, EGLConfig c, Object w, int[] a) { return Gl.window(d(d), c(c), w, a); }
    static long _eglCreateWindowSurfaceTexture(com.google.android.gles_jni.EGLImpl t, EGLDisplay d, EGLConfig c, Object w, int[] a) { return Gl.window(d(d), c(c), w, a); }
    static long _eglGetDisplay(com.google.android.gles_jni.EGLImpl t, Object n) { return Gl.call("eglGetDisplay", 0, 0, 0, 0); }
    static long _eglGetCurrentContext(com.google.android.gles_jni.EGLImpl t) { return Gl.call("eglGetCurrentContext", 0, 0, 0, 0); }
    static long _eglGetCurrentDisplay(com.google.android.gles_jni.EGLImpl t) { return Gl.call("eglGetCurrentDisplay", 0, 0, 0, 0); }
    static long _eglGetCurrentSurface(com.google.android.gles_jni.EGLImpl t, int w) { return Gl.call("eglGetCurrentSurface", w, 0, 0, 0); }
}
