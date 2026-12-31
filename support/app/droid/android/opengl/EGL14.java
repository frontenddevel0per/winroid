package droid.android.opengl;

import android.opengl.EGLConfig;
import android.opengl.EGLContext;
import android.opengl.EGLDisplay;
import android.opengl.EGLSurface;
import droid.Gl;
import java.lang.reflect.Constructor;

/** Нативные методы {@code android.opengl.EGL14}. */
public final class EGL14 {
    private static <T> T make(Class<T> c, long h) {
        try { Constructor<T> k = c.getDeclaredConstructor(long.class); k.setAccessible(true); return k.newInstance(h); } catch (ReflectiveOperationException e) { throw new RuntimeException(e); }
    }
    private static EGLSurface surface(long h) { return h == 0 ? android.opengl.EGL14.EGL_NO_SURFACE : make(EGLSurface.class, h); }
    private static EGLContext context(long h) { return h == 0 ? android.opengl.EGL14.EGL_NO_CONTEXT : make(EGLContext.class, h); }
    private static EGLDisplay display(long h) { return h == 0 ? android.opengl.EGL14.EGL_NO_DISPLAY : make(EGLDisplay.class, h); }
    private static long h(android.opengl.EGLObjectHandle o) { if (o == null) throw new NullPointerException(); return o.getNativeHandle(); }

    /** «Ничего» у EGL — объекты с нулём внутри; их ждут от нативного кода. */
    static void _nativeClassInit() { android.opengl.EGL14.EGL_NO_CONTEXT = make(EGLContext.class, 0); android.opengl.EGL14.EGL_NO_DISPLAY = make(EGLDisplay.class, 0); android.opengl.EGL14.EGL_NO_SURFACE = make(EGLSurface.class, 0); }
    static int eglGetError() { return (int) Gl.call("eglGetError", 0, 0, 0, 0); }
    static EGLDisplay eglGetDisplay(int id) { return display(Gl.call("eglGetDisplay", id, 0, 0, 0)); }
    static EGLDisplay eglGetDisplay(long id) { return display(Gl.call("eglGetDisplay", id, 0, 0, 0)); }
    static boolean eglInitialize(EGLDisplay d, int[] major, int ma, int[] minor, int mi) {
        int[] v = new int[2]; boolean ok = Gl.egl("eglInitialize", h(d), 0, 0, 0, v, null) != 0;
        if (ok) { if (major != null) major[ma] = v[0]; if (minor != null) minor[mi] = v[1]; }
        return ok;
    }
    static boolean eglTerminate(EGLDisplay d) { return Gl.call("eglTerminate", h(d), 0, 0, 0) != 0; }
    static String eglQueryString(EGLDisplay d, int name) { return Gl.text(name); }
    private static boolean list(String n, EGLDisplay d, int[] attrs, EGLConfig[] out, int at, int size, int[] num, int nat) {
        int[] ids = out == null ? null : new int[16]; long k = Gl.egl(n, h(d), size, 0, 0, attrs, ids);
        if (k < 0) return false;
        if (out != null) for (int i = 0; i < k; i++) out[at + i] = make(EGLConfig.class, ids[i]);
        if (num != null) num[nat] = (int) k;
        return true;
    }
    static boolean eglGetConfigs(EGLDisplay d, EGLConfig[] out, int at, int size, int[] num, int nat) { return list("eglGetConfigs", d, null, out, at, size, num, nat); }
    static boolean eglChooseConfig(EGLDisplay d, int[] a, int aat, EGLConfig[] out, int at, int size, int[] num, int nat) { return list("eglChooseConfig", d, Gl.from(a, aat), out, at, size, num, nat); }
    static boolean eglGetConfigAttrib(EGLDisplay d, EGLConfig c, int a, int[] v, int at) { return Gl.put("eglGetConfigAttrib", h(d), h(c), a, v, at, 1); }
    static EGLSurface _eglCreateWindowSurface(EGLDisplay d, EGLConfig c, Object w, int[] a, int at) { return surface(Gl.window(h(d), h(c), w, Gl.from(a, at))); }
    static EGLSurface _eglCreateWindowSurfaceTexture(EGLDisplay d, EGLConfig c, Object w, int[] a, int at) { return surface(Gl.window(h(d), h(c), w, Gl.from(a, at))); }
    static EGLSurface eglCreatePbufferSurface(EGLDisplay d, EGLConfig c, int[] a, int at) { return surface(Gl.egl("eglCreatePbufferSurface", h(d), h(c), 0, 0, Gl.from(a, at), null)); }
    static EGLSurface eglCreatePixmapSurface(EGLDisplay d, EGLConfig c, int p, int[] a, int at) { throw new UnsupportedOperationException("eglCreatePixmapSurface"); }
    static boolean eglDestroySurface(EGLDisplay d, EGLSurface s) { return Gl.call("eglDestroySurface", h(d), h(s), 0, 0) != 0; }
    static boolean eglQuerySurface(EGLDisplay d, EGLSurface s, int a, int[] v, int at) { return Gl.put("eglQuerySurface", h(d), h(s), a, v, at, 1); }
    static boolean eglBindAPI(int a) { return a == android.opengl.EGL14.EGL_OPENGL_ES_API; }
    static int eglQueryAPI() { return android.opengl.EGL14.EGL_OPENGL_ES_API; }
    static boolean eglWaitClient() { return Gl.call("eglWaitClient", 0, 0, 0, 0) != 0; }
    static boolean eglWaitGL() { return Gl.call("eglWaitGL", 0, 0, 0, 0) != 0; }
    static boolean eglWaitNative(int e) { return true; }
    static boolean eglReleaseThread() { return Gl.call("eglReleaseThread", 0, 0, 0, 0) != 0; }
    static boolean eglSurfaceAttrib(EGLDisplay d, EGLSurface s, int a, int v) { return true; }
    static boolean eglBindTexImage(EGLDisplay d, EGLSurface s, int b) { return false; }
    static boolean eglReleaseTexImage(EGLDisplay d, EGLSurface s, int b) { return false; }
    static boolean eglSwapInterval(EGLDisplay d, int i) { return Gl.call("eglSwapInterval", h(d), i, 0, 0) != 0; }
    static EGLContext eglCreateContext(EGLDisplay d, EGLConfig c, EGLContext s, int[] a, int at) { return context(Gl.egl("eglCreateContext", h(d), h(c), h(s), 0, Gl.from(a, at), null)); }
    static boolean eglDestroyContext(EGLDisplay d, EGLContext c) { return Gl.call("eglDestroyContext", h(d), h(c), 0, 0) != 0; }
    static boolean eglMakeCurrent(EGLDisplay d, EGLSurface draw, EGLSurface read, EGLContext c) { return Gl.call("eglMakeCurrent", h(d), h(draw), h(read), h(c)) != 0; }
    static EGLContext eglGetCurrentContext() { return context(Gl.call("eglGetCurrentContext", 0, 0, 0, 0)); }
    static EGLSurface eglGetCurrentSurface(int which) { return surface(Gl.call("eglGetCurrentSurface", which, 0, 0, 0)); }
    static EGLDisplay eglGetCurrentDisplay() { return display(Gl.call("eglGetCurrentDisplay", 0, 0, 0, 0)); }
    static boolean eglQueryContext(EGLDisplay d, EGLContext c, int a, int[] v, int at) { return Gl.put("eglQueryContext", h(d), h(c), a, v, at, 1); }
    static boolean eglSwapBuffers(EGLDisplay d, EGLSurface s) { return Gl.call("eglSwapBuffers", h(d), h(s), 0, 0) != 0; }
    static boolean eglCopyBuffers(EGLDisplay d, EGLSurface s, int t) { return false; }
}
