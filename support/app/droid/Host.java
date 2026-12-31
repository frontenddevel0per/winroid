package droid;

import android.content.Intent;
import android.util.Log;

/** Связь с программой на компьютере: ссылки наружу, скрыть и закрыть окно. */
final class Host {
    /** Что уходит на компьютер; решает всё равно движок (`host.rs`). */
    static final java.util.List<String> LINKS = java.util.Arrays.asList("http", "https", "tel", "mailto");
    /** Приложение просит открыть что-то не у себя. */
    static boolean open(Intent i, Atm.Rec from, String who, int code) {
        // без адреса и содержимого: в них бывают данные клиента
        Log.w("droid", "наружу: " + i.getAction() + ", " + i.getType() + ", " + i.getScheme() + (i.hasExtra(Intent.EXTRA_STREAM) ? ", файл" : "") + (i.hasExtra(Intent.EXTRA_TEXT) ? ", текст" : ""));
        if (Desk.settings(i.getAction())) { Toasts.say("Здесь эта настройка не нужна"); if (from != null && code >= 0) Atm.get().deliver(from, who, code, 0, null); return true; }
        if (Files.handle(i, from, who, code)) return true;
        String s = i.getScheme();
        if ((Intent.ACTION_VIEW.equals(i.getAction()) || Intent.ACTION_DIAL.equals(i.getAction()) || Intent.ACTION_SENDTO.equals(i.getAction())) && s != null && LINKS.contains(s.toLowerCase(java.util.Locale.ROOT))) { if (link(i.getDataString())) Atm.get().away(); return true; }
        return false;
    }
    /** Ссылка в приложение с компьютера: открыть, если оно такую принимает. */
    static void come(String url) {
        Intent i = new Intent(Intent.ACTION_VIEW, android.net.Uri.parse(url)).addCategory(Intent.CATEGORY_BROWSABLE).setPackage(Pm.get().app.packageName).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        if (Pm.get().activities(i, null, android.content.pm.PackageManager.MATCH_DEFAULT_ONLY).isEmpty()) { Log.w("droid", "приложение не принимает ссылку " + i.getScheme()); return; }
        Atm.get().startActivity(null, null, null, i, null, null, null, -1, 0, null, null);
    }
    /** Нарисовать все окна заново (зовёт движок). */
    static void repaint() { for (android.view.View v : android.view.WindowManagerGlobal.getInstance().getWindowViews()) v.invalidate(); }
    /** false — такую ссылку движок наружу не отдаёт. */
    static native boolean link(String url);
    /** К приложению вернулись: тронули окно (зовёт движок). */
    static void back() { Atm.get().back(); }
    /** Какие ссылки приложение принимает из браузера. */
    static native void schemes(String list);
    static native void hide();
    static native void empty();
    /** Приложение скопировало текст: он нужен и на компьютере. */
    static native void copied(String s);
    /** Окно закрывают (зовёт движок): дать приложению сохраниться, как при уходе в фон. */
    static void close() { Atm.get().shut(); Am.MAIN.post(() -> { android.app.QueuedWork.waitToFinish(); empty(); }); }
}
