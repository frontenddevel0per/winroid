package droid;

import android.app.ActivityThread;
import android.os.Looper;
import android.util.Log;
import java.lang.reflect.*;

/** Точка входа: `droid.App /путь/base.apk /папка/библиотек abi`. */
public final class App {
    public static void main(String[] a) throws Throwable {
        Looper.prepareMainLooper();
        call("com.android.internal.os.RuntimeInit", "commonInit");
        call("android.app.ActivityThread$AndroidOs", "install");
        android.os.Environment.initForCurrentUser();
        call("android.app.ActivityThread", "initializeMainlineModules");
        Services.install();
        Web.install();
        Pm.get().loadSystem();
        Pm.get().load(a[0], a[1], a[2]);
        Keys.install(Pm.get().app.packageName); dirs(Pm.get().app.packageName);
        Host.schemes(String.join(",", Pm.get().schemes()));
        ActivityThread t;
        Constructor<ActivityThread> c = ActivityThread.class.getDeclaredConstructor();
        c.setAccessible(true);
        t = c.newInstance();
        Method m = ActivityThread.class.getDeclaredMethod("attach", boolean.class, long.class);
        m.setAccessible(true);
        try { m.invoke(t, false, 0L); } catch (InvocationTargetException e) { throw e.getCause(); }
        Field h = ActivityThread.class.getDeclaredField("sMainThreadHandler");
        h.setAccessible(true);
        if (h.get(null) == null) { Method g = ActivityThread.class.getDeclaredMethod("getHandler"); g.setAccessible(true); h.set(null, g.invoke(t)); }
        Looper.loop();
    }
    private static void dirs(String pkg) {
        for (String d : new String[] {"/data/user/0/", "/data/user_de/0/"}) for (String s : new String[] {"", "/cache", "/code_cache", "/files", "/shared_prefs", "/databases", "/no_backup"}) new java.io.File(d + pkg + s).mkdirs();
        for (String s : new String[] {"files", "cache"}) new java.io.File("/storage/emulated/0/Android/data/" + pkg + "/" + s).mkdirs();
    }
    private static void call(String c, String m) throws Throwable {
        try { Method x = Class.forName(c).getDeclaredMethod(m); x.setAccessible(true); x.invoke(null); } catch (InvocationTargetException e) { throw e.getCause(); }
    }
}
