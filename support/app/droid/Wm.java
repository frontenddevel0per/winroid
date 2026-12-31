package droid;

import android.graphics.*;
import android.os.*;
import android.util.MergedConfiguration;
import android.view.*;
import java.util.*;

/** Окна: каждое на весь экран или по просьбе приложения; складывает их движок. */
public final class Wm {
    private static final Wm ME = new Wm();
    static Wm get() { return ME; }
    static final class Win { IWindow w; WindowManager.LayoutParams a; SurfaceControl s; final Rect frame = new Rect(); int id; long z; boolean shown; }
    private static final Map<IBinder, Win> ALL = new LinkedHashMap<>();
    private static int next = 1;
    private final IWindowSession session = Fake.of(IWindowSession.class, new Session());

    public IWindowSession openSession(IWindowSessionCallback c) { return session; }
    public float getAnimationScale(int w) { return 1f; }
    public float[] getAnimationScales() { return new float[] {1f, 1f, 1f}; }
    public float getCurrentAnimatorScale() { return 1f; }
    public int getInitialDisplayDensity(int d) { return Screen.DPI; }
    public int getBaseDisplayDensity(int d) { return Screen.DPI; }
    public void getInitialDisplaySize(int d, Point p) { p.set(Screen.W, Screen.H); }
    public void getBaseDisplaySize(int d, Point p) { p.set(Screen.W, Screen.H); }
    public int getWindowingMode(int d) { return 1; }
    public int getDockedStackSide() { return -1; }
    public boolean getWindowInsets(WindowManager.LayoutParams a, int d, Rect c, Rect s, DisplayCutout.ParcelableWrapper w, InsetsState i) { c.setEmpty(); s.setEmpty(); i.setDisplayFrame(new Rect(0, 0, Screen.W, Screen.H)); return true; }
    public boolean isSafeModeEnabled() { return false; }

    static void place(Win w, int rw, int rh) {
        WindowManager.LayoutParams a = w.a;
        int W = a.width == -1 ? Screen.W : a.width > 0 && (rw <= 0) ? a.width : rw > 0 ? Math.min(rw, Screen.W) : Screen.W, H = a.height == -1 ? Screen.H : a.height > 0 && (rh <= 0) ? a.height : rh > 0 ? Math.min(rh, Screen.H) : Screen.H;
        Rect all = new Rect(0, 0, Screen.W, Screen.H);
        if (a.token != null && a.type >= 1000 && a.type < 2000) for (Win p : ALL.values()) if (p.w.asBinder() == a.token) all.set(p.frame);
        Gravity.apply(a.gravity, W, H, all, (int) (a.x + a.horizontalMargin * all.width()), (int) (a.y + a.verticalMargin * all.height()), w.frame);
        if ((a.flags & WindowManager.LayoutParams.FLAG_LAYOUT_NO_LIMITS) == 0) Gravity.applyDisplay(a.gravity, new Rect(0, 0, Screen.W, Screen.H), w.frame);
    }

    /** Место в стопке. Окна одного экрана держатся вместе: внизу само окно экрана, выше его диалоги, даже если диалог появился раньше; всплывающее —
     *  сразу над своим окном, а видео (типы MEDIA) — под ним. */
    private static long height(Win x) {
        WindowManager.LayoutParams a = x.a;
        if (a.token != null && a.type >= 1000 && a.type < 2000) for (Win p : ALL.values()) if (p.w.asBinder() == a.token) return p.z + (a.type == 1001 || a.type == 1004 ? x.id - (1 << 19) : x.id);
        long group = x.id; if (a.token != null) for (Win p : ALL.values()) if (p.a.token == a.token && p.z >> 41 > 0) { group = p.z >> 41; break; }
        return group << 41 | (a.type == WindowManager.LayoutParams.TYPE_BASE_APPLICATION ? 0L : 1L << 40) | (long) x.id << 20;
    }
    private static boolean system(Win x) { return x.a.type >= 2000; }

    /** Методы IWindowSession. */
    public static final class Session {
        public int addToDisplayAsUser(IWindow w, int seq, WindowManager.LayoutParams a, int vis, int d, int u, Rect f, Rect ci, Rect si, DisplayCutout.ParcelableWrapper cut, InputChannel in, InsetsState st, InsetsSourceControl[] ctl) {
            Win x = new Win();
            x.w = w; x.a = new WindowManager.LayoutParams(); x.a.copyFrom(a);
            synchronized (ALL) { x.id = next++; x.z = height(x); ALL.put(w.asBinder(), x); }
            place(x, 0, 0);
            f.set(x.frame); ci.setEmpty(); si.setEmpty();
            st.setDisplayFrame(new Rect(0, 0, Screen.W, Screen.H));
            if (in != null) channel(in, x.id);
            return WindowManagerGlobal.ADD_FLAG_APP_VISIBLE | WindowManagerGlobal.ADD_FLAG_IN_TOUCH_MODE;
        }
        public int addToDisplay(IWindow w, int seq, WindowManager.LayoutParams a, int vis, int d, Rect f, Rect ci, Rect si, DisplayCutout.ParcelableWrapper cut, InputChannel in, InsetsState st, InsetsSourceControl[] ctl) { return addToDisplayAsUser(w, seq, a, vis, d, 0, f, ci, si, cut, in, st, ctl); }
        public int relayout(IWindow w, int seq, WindowManager.LayoutParams a, int rw, int rh, int vis, int flags, long frame, Rect of, Rect oc, Rect ov, Rect os, Rect ob, DisplayCutout.ParcelableWrapper cut, MergedConfiguration mc, SurfaceControl out, InsetsState st, InsetsSourceControl[] ctl, Point size, SurfaceControl blast) {
            Win x;
            synchronized (ALL) { x = ALL.get(w.asBinder()); }
            if (x == null) return 0;
            if (a != null) x.a.copyFrom(a);
            place(x, rw, rh);
            of.set(x.frame); oc.setEmpty(); ov.setEmpty(); os.setEmpty(); ob.set(0, 0, x.frame.width(), x.frame.height());
            // Картинка больше окна на поле под тень (surfaceInsets): приложение рисует с этим отступом, поэтому и кладём её левее и выше
            Rect in = x.a.surfaceInsets;
            size.set(x.frame.width() + in.left + in.right, x.frame.height() + in.top + in.bottom);
            st.setDisplayFrame(new Rect(0, 0, Screen.W, Screen.H));
            android.content.res.Configuration c = Screen.config();
            mc.setConfiguration(c, new android.content.res.Configuration());
            int r = WindowManagerGlobal.RELAYOUT_RES_IN_TOUCH_MODE;
            if (vis == View.VISIBLE) {
                if (x.s == null) { x.s = new SurfaceControl.Builder().setName(String.valueOf(x.a.getTitle())).setBufferSize(size.x, size.y).setCallsite("droid").build(); r |= WindowManagerGlobal.RELAYOUT_RES_SURFACE_CHANGED | WindowManagerGlobal.RELAYOUT_RES_FIRST_TIME; }
                x.shown = true;
                out.copyFrom(x.s, "relayout");
            } else { x.shown = false; out.release(); if (x.s != null) { x.s.release(); x.s = null; } }
            window(x.id, x.z, x.s == null ? 0 : x.s.mNativeObject, x.shown, x.frame.left, x.frame.top, x.frame.right, x.frame.bottom, x.a.type, x.a.flags, x.a.dimAmount, x.frame.left - in.left, x.frame.top - in.top, size.x, size.y);
            return r;
        }
        public void remove(IWindow w) { Win x; synchronized (ALL) { x = ALL.remove(w.asBinder()); } if (x == null) return; window(x.id, 0, 0, false, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0); if (x.s != null) x.s.release(); focus(); }
        public void finishDrawing(IWindow w, SurfaceControl.Transaction t) { if (t != null) t.apply(); focus(); }
        public boolean getInTouchMode() { return true; }
        public void getDisplayFrame(IWindow w, Rect r) { r.set(0, 0, Screen.W, Screen.H); }
        public boolean performHapticFeedback(int e, boolean a) { return true; }
        public IWindowId getWindowId(IBinder b) { return null; }
    }
    private static IBinder focused;
    /** Клавиатурный фокус — у верхнего видимого окна, которое его принимает. */
    static void focus() {
        Win top = null;
        synchronized (ALL) { for (Win x : ALL.values()) if (x.shown && (x.a.flags & WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE) == 0 && (top == null || system(x) != system(top) ? top == null || system(x) : x.z > top.z)) top = x; }
        IBinder now = top == null ? null : top.w.asBinder();
        if (now == focused) return;
        try {
            Win old; synchronized (ALL) { old = ALL.get(focused); }
            focused = now;
            if (old != null) old.w.windowFocusChanged(false, true);
            if (top != null) top.w.windowFocusChanged(true, true);
        } catch (RemoteException e) { throw e.rethrowFromSystemServer(); }
    }
    static native void channel(InputChannel c, int id);
    static native void window(int id, long z, long surface, boolean shown, int l, int t, int r, int b, int type, int flags, float dim, int x, int y, int w, int h);
}
