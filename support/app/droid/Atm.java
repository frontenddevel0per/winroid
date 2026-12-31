package droid;

import android.app.*;
import android.app.servertransaction.*;
import android.content.*;
import android.content.pm.*;
import android.content.res.Configuration;
import android.os.*;
import android.util.Log;
import java.util.*;

/** Стопка активити одной задачи и их жизненный цикл. */
public final class Atm {
    private static final Atm ME = new Atm();
    static Atm get() { return ME; }
    static final int CREATED = 1, RESUMED = 3, PAUSED = 4, STOPPED = 5;

    static final class Rec {
        final Binder token = new Binder(), assist = new Binder();
        Intent intent; ActivityInfo info; Rec to; String who; int code, state, orientation = -1; boolean finishing; Bundle saved; List<ResultInfo> results = new ArrayList<>();
        ActivityManager.TaskDescription task;
    }
    private final ArrayList<Rec> stack = new ArrayList<>();
    /** Экран, над которым показать наше окно: тот, что просил, или верхний. Только с главного потока. */
    Activity shown(Rec r) { synchronized (this) { if (r == null || r.finishing || r != top()) r = top(); } return r == null ? null : ActivityThread.currentActivityThread().getActivity(r.token); }
    private Rec top() { for (int i = stack.size() - 1; i >= 0; i--) if (!stack.get(i).finishing) return stack.get(i); return null; }
    private Rec by(IBinder t) { for (Rec r : stack) if (r.token == t) return r; return null; }
    boolean visible() { Rec r = top(); return r != null && r.state == RESUMED; }
    Rec current() { return top(); }

    void start() {
        Intent i = Pm.get().launcher();
        if (i == null) { Log.w("droid", "у приложения нет стартового экрана"); return; }
        startActivity(null, null, null, i, null, null, null, 0, 0, null, null);
    }
    private void run(Rec r, ClientTransactionItem call, ActivityLifecycleItem to) {
        try {
            ClientTransaction t = ClientTransaction.obtain(Am.get().thread, r.token);
            if (call != null) t.addCallback(call);
            if (to != null) t.setLifecycleStateRequest(to);
            Am.get().thread.scheduleTransaction(t);
        } catch (RemoteException e) { throw e.rethrowFromSystemServer(); }
    }
    private static boolean seeThrough(ActivityInfo i) {
        android.content.res.TypedArray a = null;
        try {
            android.content.res.Resources r = ActivityThread.currentApplication().getResources();
            android.content.res.Resources.Theme t = r.newTheme();
            t.applyStyle(i.getThemeResource(), true);
            a = t.obtainStyledAttributes(com.android.internal.R.styleable.Window);
            return ActivityInfo.isTranslucentOrFloating(a);
        } catch (RuntimeException e) { return false; } finally { if (a != null) a.recycle(); }
    }

    // ---- запуск ----
    /** Сейчас экран просит страница: ей видны только экраны, открытые для всех. */
    static final ThreadLocal<Boolean> PAGE = new ThreadLocal<>();
    public synchronized int startActivity(IApplicationThread c, String pkg, String feat, Intent in, String type, IBinder to, String who, int code, int flags, ProfilerInfo prof, Bundle opts) {
        Intent i = new Intent(in);
        List<ResolveInfo> l = Pm.get().activities(i, i.getType(), i.getComponent() == null ? PackageManager.MATCH_DEFAULT_ONLY : 0);
        if (PAGE.get() != null) { l = new ArrayList<>(l); l.removeIf(x -> !x.activityInfo.exported); }
        // «Поделиться» без адресата — наружу, даже если приложение и само умеет такое принимать: иначе оно отправило бы себе
        boolean share = i.getComponent() == null && i.getPackage() == null && (Intent.ACTION_SEND.equals(i.getAction()) || Intent.ACTION_SEND_MULTIPLE.equals(i.getAction()));
        if (share || l.isEmpty() || !l.get(0).activityInfo.packageName.equals(Pm.get().app.packageName)) {
            // наружу: ссылка, выбор файла, «Поделиться» — отдаём хозяину
            if (Host.open(i, by(to), who, code)) return ActivityManager.START_SUCCESS;
            return i.getComponent() != null ? ActivityManager.START_CLASS_NOT_FOUND : ActivityManager.START_INTENT_NOT_RESOLVED;
        }
        ActivityInfo a = l.get(0).activityInfo;
        i.setComponent(new ComponentName(a.packageName, a.name));
        Rec from = top(), src = by(to);
        boolean single = a.launchMode == ActivityInfo.LAUNCH_SINGLE_TASK || a.launchMode == ActivityInfo.LAUNCH_SINGLE_INSTANCE || (i.getFlags() & Intent.FLAG_ACTIVITY_CLEAR_TOP) != 0;
        if ((i.getFlags() & (Intent.FLAG_ACTIVITY_CLEAR_TASK | Intent.FLAG_ACTIVITY_NEW_TASK)) == (Intent.FLAG_ACTIVITY_CLEAR_TASK | Intent.FLAG_ACTIVITY_NEW_TASK)) { for (Rec r : new ArrayList<>(stack)) end(r, r == from); from = null; }
        Rec old = null;
        for (Rec r : stack) if (!r.finishing && r.info.name.equals(a.name)) old = r;
        boolean reuseTop = old != null && old == from && (a.launchMode == ActivityInfo.LAUNCH_SINGLE_TOP || (i.getFlags() & Intent.FLAG_ACTIVITY_SINGLE_TOP) != 0);
        if (old != null && (single || reuseTop || (i.getFlags() & Intent.FLAG_ACTIVITY_REORDER_TO_FRONT) != 0)) {
            if (a.launchMode == ActivityInfo.LAUNCH_MULTIPLE && !reuseTop && (i.getFlags() & (Intent.FLAG_ACTIVITY_SINGLE_TOP | Intent.FLAG_ACTIVITY_REORDER_TO_FRONT)) == 0) { end(old, old == from); } else {
                for (int k = stack.size() - 1; stack.get(k) != old; k--) if (single) end(stack.get(k), stack.get(k) == from);
                if (old != from) { stack.remove(old); stack.add(old); }
                old.intent = i;
                List<com.android.internal.content.ReferrerIntent> n = new ArrayList<>(Collections.singletonList(new com.android.internal.content.ReferrerIntent(i, a.packageName)));
                run(old, NewIntentItem.obtain(n, old.state == RESUMED), old.state == RESUMED ? null : ResumeActivityItem.obtain(false));
                old.state = RESUMED;
                return old == from ? ActivityManager.START_DELIVERED_TO_TOP : ActivityManager.START_TASK_TO_FRONT;
            }
        }
        if (from != null && from.state == RESUMED) { from.state = PAUSED; run(from, null, PauseActivityItem.obtain(from.finishing, false, 0, false)); }
        Rec r = new Rec();
        r.intent = i; r.info = a; r.to = code >= 0 ? src : null; r.who = who; r.code = code;
        stack.add(r);
        launch(r);
        if (from != null && !from.finishing && !seeThrough(a)) { Rec f = from; Am.MAIN.postDelayed(() -> stop(f), 500); }
        return ActivityManager.START_SUCCESS;
    }
    private void launch(Rec r) {
        Configuration c = Screen.config();
        r.state = RESUMED;
        run(r, LaunchActivityItem.obtain(new Intent(r.intent), System.identityHashCode(r), new ActivityInfo(r.info), c, new Configuration(), Am.compat(), Pm.get().app.packageName, null, 2, r.saved, null, r.results.isEmpty() ? null : r.results, null, false, null, r.assist, null), ResumeActivityItem.obtain(false));
        r.results = new ArrayList<>();
    }
    private synchronized void stop(Rec r) { if (r != top() && r.state == PAUSED && stack.contains(r)) { r.state = STOPPED; run(r, null, StopActivityItem.obtain(0)); } }
    public int startActivities(IApplicationThread c, String pkg, String feat, Intent[] in, String[] types, IBinder to, Bundle opts, int u) { int r = 0; for (Intent i : in) r = startActivity(c, pkg, feat, i, null, to, null, -1, 0, null, opts); return r; }
    public WaitResult startActivityAndWait(IApplicationThread c, String pkg, String feat, Intent in, String type, IBinder to, String who, int code, int flags, ProfilerInfo prof, Bundle opts, int u) { WaitResult w = new WaitResult(); w.result = startActivity(c, pkg, feat, in, type, to, who, code, flags, prof, opts); return w; }

    // ---- завершение ----
    private void end(Rec r, boolean front) { if (r.finishing) return; r.finishing = true; run(r, null, DestroyActivityItem.obtain(true, 0)); }
    void result(IBinder to, String who, int code, int result, Intent data) { Rec r = by(to); if (r != null) deliver(r, who, code, result, data); }
    synchronized void deliver(Rec r, String who, int code, int result, Intent data) {
        ResultInfo x = new ResultInfo(who, code, result, data);
        if (r.state == RESUMED) run(r, ActivityResultItem.obtain(new ArrayList<>(Collections.singletonList(x))), null); else r.results.add(x);
    }
    public synchronized boolean finishActivity(IBinder t, int code, Intent data, int mode) {
        Rec r = by(t);
        if (r == null || r.finishing) return r != null;
        boolean front = r == top();
        if (r.to != null && !r.to.finishing) r.to.results.add(new ResultInfo(r.who, r.code, code, data));
        if (r.state == RESUMED) { r.state = PAUSED; run(r, null, PauseActivityItem.obtain(true, false, 0, false)); }
        r.finishing = true;
        Rec n = top();
        if (front && n != null) resume(n);
        Am.MAIN.post(() -> run(r, null, DestroyActivityItem.obtain(true, 0)));
        if (n == null) Host.empty();
        return true;
    }
    private void resume(Rec n) {
        ActivityResultItem res = n.results.isEmpty() ? null : ActivityResultItem.obtain(n.results);
        n.results = new ArrayList<>();
        n.state = RESUMED;
        run(n, res, ResumeActivityItem.obtain(false));
    }
    public boolean finishActivityAffinity(IBinder t) { for (Rec r : new ArrayList<>(stack)) finishActivity(r.token, 0, null, 0); return true; }
    public void finishSubActivity(IBinder t, String who, int code) { Rec me = by(t); for (Rec r : new ArrayList<>(stack)) if (r.to == me && r.code == code) finishActivity(r.token, 0, null, 0); }
    public synchronized boolean moveActivityTaskToBack(IBinder t, boolean any) { Rec r = top(); if (r != null && r.state == RESUMED) { r.state = PAUSED; run(r, null, PauseActivityItem.obtain(false, false, 0, false)); } Host.hide(); return true; }
    synchronized void shut() {
        for (int i = stack.size() - 1; i >= 0; i--) { Rec r = stack.get(i); if (r.finishing) continue; if (r.state == RESUMED) { r.state = PAUSED; run(r, null, PauseActivityItem.obtain(false, false, 0, false)); } if (r.state == PAUSED) { r.state = STOPPED; run(r, null, StopActivityItem.obtain(0)); } }
    }
    /** Поверх приложения открылось чужое окно (ссылка ушла в браузер): на телефоне экран получает паузу, а когда вернулись — продолжение. */
    synchronized void away() { Rec r = top(); if (r != null && r.state == RESUMED) { r.state = PAUSED; run(r, null, PauseActivityItem.obtain(false, false, 0, false)); } }
    synchronized void back() { Rec r = top(); if (r != null && r.state == PAUSED) resume(r); }
    synchronized void front() { Rec r = top(); if (r == null) start(); else if (r.state != RESUMED) resume(r); }
    public boolean navigateUpTo(IBinder t, Intent i, int code, Intent data) { finishActivity(t, code, data, 0); return true; }
    public void activityDestroyed(IBinder t) { synchronized (this) { stack.remove(by(t)); } }
    public void activityStopped(IBinder t, Bundle s, PersistableBundle p, CharSequence d) { Rec r = by(t); if (r != null) r.saved = s; }
    public void activityIdle(IBinder t, Configuration c, boolean s) { }
    public void activityResumed(IBinder t) { }
    public void activityPaused(IBinder t) { }

    // ---- вопросы ----
    public ComponentName getCallingActivity(IBinder t) { Rec r = by(t); return r == null || r.to == null ? null : r.to.intent.getComponent(); }
    public String getCallingPackage(IBinder t) { Rec r = by(t); return r == null || r.to == null ? null : r.to.info.packageName; }
    public String getLaunchedFromPackage(IBinder t) { return Pm.get().app.packageName; }
    public int getLaunchedFromUid(IBinder t) { return android.os.Process.myUid(); }
    public int getTaskForActivity(IBinder t, boolean root) { Rec r = by(t); return r == null || root && stack.indexOf(r) != 0 ? -1 : 1; }
    public boolean isTopOfTask(IBinder t) { Rec r = top(); return r != null && r.token == t; }
    public boolean willActivityBeVisible(IBinder t) { return isTopOfTask(t); }
    public void setRequestedOrientation(IBinder t, int o) { Rec r = by(t); if (r != null) r.orientation = o; }
    public int getRequestedOrientation(IBinder t) { Rec r = by(t); return r == null ? -1 : r.orientation; }
    public android.graphics.Rect getTaskBounds(int id) { return new android.graphics.Rect(0, 0, Screen.W, Screen.H); }
    public ConfigurationInfo getDeviceConfigurationInfo() { ConfigurationInfo c = new ConfigurationInfo(); c.reqTouchScreen = 3; c.reqKeyboardType = 1; c.reqGlEsVersion = 0x30000; return c; }
    public List<IBinder> getAppTasks(String pkg) { return new ArrayList<>(); }
    public List<ActivityManager.RunningTaskInfo> getTasks(int n) { return new ArrayList<>(); }
    public boolean convertFromTranslucent(IBinder t) { return true; }
    public boolean convertToTranslucent(IBinder t, Bundle o) { return true; }
}
