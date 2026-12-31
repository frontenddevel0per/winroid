package droid;

import android.app.*;
import android.content.*;
import android.content.pm.*;
import android.content.res.CompatibilityInfo;
import android.os.*;
import android.os.Process;
import android.util.Log;
import java.util.*;

/** Диспетчер активити: запуск приложения, рассылки, службы, поставщики данных. */
public final class Am {
    private static final Am ME = new Am();
    static Am get() { return ME; }
    IApplicationThread thread;
    static final Handler MAIN = new Handler(Looper.getMainLooper());
    static CompatibilityInfo compat() { return CompatibilityInfo.DEFAULT_COMPATIBILITY_INFO; }

    // ---- запуск ----
    public void attachApplication(IApplicationThread t, long seq) {
        thread = t;
        MAIN.post(() -> {
            try {
                ApplicationInfo a = Pm.get().getApplicationInfo(Pm.get().app.packageName, PackageManager.GET_SHARED_LIBRARY_FILES | PackageManager.GET_META_DATA, 0);
                t.bindApplication(a.processName, a, ProviderInfoList.fromList(Pm.get().providers()), null, null, null, null, null, 0, false, false, false, false, Screen.config(), compat(), new HashMap<String, IBinder>(), new Bundle(), Build.UNKNOWN, null, null, new long[0]);
                Atm.get().start();
            } catch (RemoteException e) { throw e.rethrowFromSystemServer(); }
        });
    }

    // ---- поставщики ----
    /** Тип файла по адресу. Без ответа приложение ждёт его десятки секунд — часто на главном потоке. */
    public void getProviderMimeTypeAsync(android.net.Uri u, int user, RemoteCallback cb) {
        String t = null;
        try (ContentProviderClient c = ActivityThread.currentApplication().getContentResolver().acquireUnstableContentProviderClient(u)) { if (c != null) t = c.getType(u); } catch (RemoteException | RuntimeException e) { android.util.Log.w("droid", "тип файла не узнали: " + e.getClass().getSimpleName()); }
        Bundle b = new Bundle(); b.putString("result", t); cb.sendResult(b);
    }
    public ContentProviderHolder getContentProvider(IApplicationThread c, String pkg, String auth, int u, boolean stable) {
        if (Files.ours(auth)) { android.content.IContentProvider p = Files.provider(); ProviderInfo x = new ProviderInfo(Files.info()); x.authority = auth; ContentProviderHolder h = new ContentProviderHolder(x); h.provider = p; h.noReleaseNeeded = true; return h; }
        if (!auth.equals("settings")) { Log.v("droid", "нет поставщика " + auth); return null; }
        ProviderInfo i = new ProviderInfo();
        i.authority = "settings"; i.name = "com.android.providers.settings.SettingsProvider"; i.packageName = "com.android.providers.settings"; i.exported = true; i.multiprocess = false; i.applicationInfo = new ApplicationInfo(); i.applicationInfo.packageName = i.packageName; i.applicationInfo.uid = 1000;
        ContentProviderHolder h = new ContentProviderHolder(i);
        h.provider = Prefs.PROVIDER; h.noReleaseNeeded = true;
        return h;
    }
    public boolean refContentProvider(IBinder c, int s, int u) { return true; }

    // ---- рассылки ----
    private static final class Rcv { IIntentReceiver r; IntentFilter f; }
    private final List<Rcv> receivers = new ArrayList<>();
    private static Intent battery() {
        return new Intent(Intent.ACTION_BATTERY_CHANGED).putExtra("level", 87).putExtra("scale", 100).putExtra("status", 3).putExtra("health", 2).putExtra("present", true).putExtra("plugged", 0).putExtra("voltage", 4012).putExtra("temperature", 291).putExtra("technology", "Li-ion");
    }
    public Intent registerReceiverWithFeature(IApplicationThread c, String pkg, String feat, IIntentReceiver r, IntentFilter f, String perm, int u, int flags) {
        if (r != null) synchronized (receivers) { Rcv x = new Rcv(); x.r = r; x.f = f; receivers.add(x); }
        return f.hasAction(Intent.ACTION_BATTERY_CHANGED) ? battery() : null;
    }
    public Intent registerReceiver(IApplicationThread c, String pkg, IIntentReceiver r, IntentFilter f, String perm, int u, int flags) { return registerReceiverWithFeature(c, pkg, null, r, f, perm, u, flags); }
    public void unregisterReceiver(IIntentReceiver r) { synchronized (receivers) { receivers.removeIf(x -> x.r.asBinder() == r.asBinder()); } }
    int send(Intent i, IIntentReceiver result, int code, String data, Bundle extras, boolean ordered) {
        i = new Intent(i);
        String type = i.getType();
        List<Rcv> l;
        synchronized (receivers) { l = new ArrayList<>(receivers); }
        try {
            if (i.getComponent() == null) for (Rcv x : l) if (x.f.match(i.getAction(), type, i.getScheme(), i.getData(), i.getCategories(), "droid") >= 0) thread.scheduleRegisteredReceiver(x.r, i, code, data, extras, ordered, false, 0, 2);
            if (i.getComponent() != null || i.getPackage() != null) for (ResolveInfo r : Pm.get().receivers(i, type, 0)) { Intent k = new Intent(i).setComponent(new ComponentName(r.activityInfo.packageName, r.activityInfo.name)); thread.scheduleReceiver(k, r.activityInfo, compat(), code, data, extras, false, 0, 2); }
            if (result != null) thread.scheduleRegisteredReceiver(result, i, code, data, extras, false, false, 0, 2);
        } catch (RemoteException e) { throw e.rethrowFromSystemServer(); }
        return 0;
    }
    public int broadcastIntentWithFeature(IApplicationThread c, String feat, Intent i, String type, IIntentReceiver result, int code, String data, Bundle extras, String[] perms, int op, Bundle opts, boolean ordered, boolean sticky, int u) { return send(i, result, code, data, extras, ordered); }
    public int broadcastIntent(IApplicationThread c, Intent i, String type, IIntentReceiver result, int code, String data, Bundle extras, String[] perms, int op, Bundle opts, boolean ordered, boolean sticky, int u) { return send(i, result, code, data, extras, ordered); }

    // ---- службы ----
    private static final class Svc { final Binder token = new Binder(); ServiceInfo info; ComponentName name; int starts; boolean started; final Map<Intent.FilterComparison, Bind> binds = new HashMap<>(); }
    private static final class Bind { IBinder got; boolean asked; final List<IServiceConnection> to = new ArrayList<>(); }
    private final Map<ComponentName, Svc> services = new HashMap<>();
    private Svc service(Intent i) throws RemoteException {
        List<ResolveInfo> l = Pm.get().services(i, i.getType(), 0);
        if (l.isEmpty()) { Log.v("droid", "нет службы для " + i); return null; }
        ServiceInfo s = l.get(0).serviceInfo;
        ComponentName n = new ComponentName(s.packageName, s.name);
        Svc v = services.get(n);
        if (v == null) { v = new Svc(); v.info = s; v.name = n; services.put(n, v); thread.scheduleCreateService(v.token, s, compat(), 2); }
        return v;
    }
    private Svc by(IBinder token) { for (Svc s : services.values()) if (s.token == token) return s; return null; }
    private void drop(Svc s) throws RemoteException { if (!s.started && s.binds.values().stream().allMatch(b -> b.to.isEmpty())) { services.remove(s.name); thread.scheduleStopService(s.token); } }
    public synchronized ComponentName startService(IApplicationThread c, Intent i, String type, boolean fg, String pkg, String feat, int u) throws RemoteException {
        Svc s = service(i);
        if (s == null) return null;
        s.started = true;
        thread.scheduleServiceArgs(s.token, new ParceledListSlice<>(Collections.singletonList(new ServiceStartArgs(false, ++s.starts, 0, new Intent(i)))));
        return s.name;
    }
    public synchronized int stopService(IApplicationThread c, Intent i, String type, int u) throws RemoteException { List<ResolveInfo> l = Pm.get().services(i, i.getType(), 0); Svc s = l.isEmpty() ? null : services.get(new ComponentName(l.get(0).serviceInfo.packageName, l.get(0).serviceInfo.name)); if (s == null) return 0; s.started = false; drop(s); return 1; }
    public synchronized boolean stopServiceToken(ComponentName n, IBinder token, int id) throws RemoteException { Svc s = by(token); if (s == null || id >= 0 && id != s.starts) return false; s.started = false; drop(s); return true; }
    public synchronized int bindIsolatedService(IApplicationThread c, IBinder token, Intent i, String type, IServiceConnection to, int flags, String inst, String pkg, int u) throws RemoteException {
        Svc s = service(i);
        if (s == null) return 0;
        Bind b = s.binds.computeIfAbsent(new Intent.FilterComparison(i), k -> new Bind());
        b.to.add(to);
        if (b.got != null) to.connected(s.name, b.got, false); else if (!b.asked) { b.asked = true; thread.scheduleBindService(s.token, i, false, 2); }
        return 1;
    }
    public int bindService(IApplicationThread c, IBinder token, Intent i, String type, IServiceConnection to, int flags, String pkg, int u) throws RemoteException { return bindIsolatedService(c, token, i, type, to, flags, null, pkg, u); }
    public synchronized void publishService(IBinder token, Intent i, IBinder got) throws RemoteException { Svc s = by(token); Bind b = s == null ? null : s.binds.get(new Intent.FilterComparison(i)); if (b == null) return; b.got = got; for (IServiceConnection x : b.to) x.connected(s.name, got, false); }
    public synchronized boolean unbindService(IServiceConnection c) throws RemoteException {
        boolean any = false;
        for (Svc s : new ArrayList<>(services.values())) for (Iterator<Map.Entry<Intent.FilterComparison, Bind>> it = s.binds.entrySet().iterator(); it.hasNext(); ) {
            Map.Entry<Intent.FilterComparison, Bind> e = it.next();
            if (!e.getValue().to.removeIf(x -> x.asBinder() == c.asBinder())) continue;
            any = true;
            if (e.getValue().to.isEmpty()) { it.remove(); thread.scheduleUnbindService(s.token, e.getKey().getIntent()); drop(s); }
        }
        return any;
    }

    // ---- отложенные намерения ----
    private static final class Pending { int type; Intent[] intents; String key; int flags; IIntentSender face; IBinder to; int code; String who; }
    private final List<Pending> pending = new ArrayList<>();
    public final class Sender {
        final Pending p;
        Sender(Pending p) { this.p = p; }
        public void send(int code, Intent fill, String type, IBinder white, IIntentReceiver done, String perm, Bundle opts) throws RemoteException {
            Intent i = p.intents == null || p.intents.length == 0 ? new Intent() : new Intent(p.intents[p.intents.length - 1]);
            if (fill != null && (p.flags & PendingIntent.FLAG_IMMUTABLE) == 0) i.fillIn(fill, p.flags);
            switch (p.type) {
                case 1: Am.this.send(i, done, code, null, null, false); return;
                case 2: Atm.get().startActivity(null, null, null, i, null, null, null, 0, 0, null, opts); break;
                case 4: case 5: startService(null, i, null, p.type == 5, null, null, 0); break;
                case 3: Atm.get().result(p.to, p.who, p.code, code, i); break;
            }
            if (done != null) done.performReceive(i, code, null, null, false, false, 0);
        }
    }
    public IIntentSender getIntentSenderWithFeature(int type, String pkg, String feat, IBinder token, String who, int code, Intent[] in, String[] types, int flags, Bundle opts, int u) {
        Intent last = in == null || in.length == 0 ? null : in[in.length - 1];
        String key = type + "|" + code + "|" + who + "|" + (last == null ? "" : new Intent.FilterComparison(last).hashCode() + last.toUri(0).replaceAll("([SBbicdflsZ]\\.[^;]*;)", ""));
        synchronized (pending) {
            for (Iterator<Pending> it = pending.iterator(); it.hasNext(); ) {
                Pending p = it.next();
                if (!p.key.equals(key)) continue;
                if ((flags & PendingIntent.FLAG_CANCEL_CURRENT) != 0) { it.remove(); break; }
                if ((flags & PendingIntent.FLAG_UPDATE_CURRENT) != 0) p.intents = in;
                return p.face;
            }
            if ((flags & PendingIntent.FLAG_NO_CREATE) != 0) return null;
            Pending p = new Pending();
            p.type = type; p.key = key; p.flags = flags; p.to = token; p.code = code; p.who = who;
            if (in != null) { p.intents = new Intent[in.length]; for (int i = 0; i < in.length; i++) p.intents[i] = new Intent(in[i]); }
            p.face = Fake.of(IIntentSender.class, new Sender(p));
            pending.add(p);
            return p.face;
        }
    }
    public IIntentSender getIntentSender(int type, String pkg, IBinder token, String who, int code, Intent[] in, String[] types, int flags, Bundle opts, int u) { return getIntentSenderWithFeature(type, pkg, null, token, who, code, in, types, flags, opts, u); }
    public void cancelIntentSender(IIntentSender s) { synchronized (pending) { pending.removeIf(p -> p.face == s); } }
    public int sendIntentSender(IIntentSender t, IBinder white, int code, Intent i, String type, IIntentReceiver done, String perm, Bundle opts) throws RemoteException { synchronized (pending) { if (pending.stream().noneMatch(p -> p.face == t)) return -1; } t.send(code, i, type, white, done, perm, opts); return 0; }
    public String getPackageForIntentSender(IIntentSender s) { return Pm.get().app.packageName; }
    public String getCreatorPackage(IIntentSender s) { return Pm.get().app.packageName; }
    public int getUidForIntentSender(IIntentSender s) { return Process.myUid(); }
    public boolean isIntentSenderAnActivity(IIntentSender s) { synchronized (pending) { return pending.stream().anyMatch(p -> p.face == s && p.type == 2); } }

    // ---- состояние ----
    public UserInfo getCurrentUser() { return new UserInfo(0, "Owner", UserInfo.FLAG_ADMIN | UserInfo.FLAG_PRIMARY | UserInfo.FLAG_INITIALIZED); }
    public int getCurrentUserId() { return 0; }
    public boolean isUserRunning(int u, int f) { return u == 0; }
    public int checkPermission(String perm, int pid, int uid) { return uid == 0 || uid == 1000 ? 0 : Pm.get().checkUidPermission(perm, uid); }
    public int checkPermissionWithToken(String perm, int pid, int uid, IBinder b) { return checkPermission(perm, pid, uid); }
    public void getMemoryInfo(ActivityManager.MemoryInfo m) { m.totalMem = Process.getTotalMemory(); m.availMem = Process.getFreeMemory(); m.threshold = 150L << 20; m.lowMemory = false; }
    private void fill(ActivityManager.RunningAppProcessInfo i) { i.processName = Pm.get().app.applicationInfo.processName; i.pid = Process.myPid(); i.uid = Process.myUid(); i.pkgList = new String[] {Pm.get().app.packageName}; i.importance = Atm.get().visible() ? 100 : 400; i.importanceReasonCode = 0; i.lru = 0; i.lastTrimLevel = 0; }
    public void getMyMemoryState(ActivityManager.RunningAppProcessInfo i) { fill(i); }
    public List<ActivityManager.RunningAppProcessInfo> getRunningAppProcesses() { ActivityManager.RunningAppProcessInfo i = new ActivityManager.RunningAppProcessInfo(); fill(i); return new ArrayList<>(Collections.singletonList(i)); }
    public Debug.MemoryInfo[] getProcessMemoryInfo(int[] p) { Debug.MemoryInfo[] r = new Debug.MemoryInfo[p.length]; for (int i = 0; i < r.length; i++) { r[i] = new Debug.MemoryInfo(); Debug.getMemoryInfo(r[i]); } return r; }
    public android.content.res.Configuration getConfiguration() { return Screen.config(); }
    public void handleApplicationCrash(IBinder app, ApplicationErrorReport.ParcelableCrashInfo c) { Log.e("droid", "приложение упало: " + c.stackTrace); }
    public boolean handleApplicationWtf(IBinder app, String tag, boolean sys, ApplicationErrorReport.ParcelableCrashInfo c, int pid) { return false; }
    public int getUidProcessState(int uid, String pkg) { return 2; }
}
