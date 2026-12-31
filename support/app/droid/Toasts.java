package droid;

import android.app.*;
import android.content.Context;
import android.os.*;
import android.view.*;
import android.widget.ToastPresenter;

/** Короткие сообщения поверх окна: и самого приложения («Скопировано»), и наши — что стало с тем, чем оно поделилось. */
public final class Toasts {
    private static final long SHORT = 2000, LONG = 3500;
    private static Runnable gone;
    private static Object now;

    // ---- методы INotificationManager ----
    public void enqueueTextToast(String pkg, IBinder token, CharSequence text, int duration, int display, ITransientNotificationCallback cb) { text(token, text, duration, cb); }
    public void enqueueToast(String pkg, IBinder token, ITransientNotification t, int duration, int display) {
        Am.MAIN.post(() -> put(token, duration, () -> { try { t.show(new Binder()); } catch (RemoteException e) { throw e.rethrowFromSystemServer(); } }, () -> { try { t.hide(); } catch (RemoteException e) { throw e.rethrowFromSystemServer(); } }));
    }
    public void cancelToast(String pkg, IBinder token) { Am.MAIN.post(() -> { if (now == token) clear(); }); }
    public boolean areNotificationsEnabled(String pkg) { return true; }

    /** Сообщение от нас. */
    static void say(String s) { text(new Binder(), s, 1, null); }

    private static void text(IBinder token, CharSequence s, int duration, ITransientNotificationCallback cb) {
        Am.MAIN.post(() -> {
            Context c = ActivityThread.currentApplication();
            ToastPresenter p = new ToastPresenter(c, Services.face("accessibility"), Services.face("notification"), Pm.get().app.packageName);
            View v = ToastPresenter.getTextToastView(c, s);
            int up = c.getResources().getDimensionPixelSize(com.android.internal.R.dimen.toast_y_offset);
            put(token, duration, () -> p.show(v, token, new Binder(), duration, Gravity.BOTTOM | Gravity.CENTER_HORIZONTAL, 0, up, 0, 0, cb), () -> p.hide(cb));
        });
    }
    /** Новое сменяет прежнее: очереди, как в телефоне, не ждём. */
    private static void put(Object token, int duration, Runnable show, Runnable hide) {
        clear(); now = token; gone = hide;
        try { show.run(); } catch (RuntimeException e) { android.util.Log.w("droid", "сообщение не показано", e); now = null; gone = null; return; }
        Am.MAIN.postDelayed(() -> { if (now == token && gone == hide) clear(); }, duration == 1 ? LONG : SHORT);
    }
    static void clear() { Runnable h = gone; gone = null; now = null; if (h != null) h.run(); }
}
