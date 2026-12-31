package droid;

import android.content.ComponentName;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.*;
import android.net.Uri;
import android.os.Process;
import android.util.ArraySet;
import java.io.File;
import java.util.*;

/** Пакеты: приложение клиента и сама система. Разбирает APK штатный PackageParser. */
public final class Pm {
    private static final Pm ME = new Pm();
    static Pm get() { return ME; }
    final Map<String, PackageParser.Package> all = new LinkedHashMap<>();
    PackageParser.Package app;
    private final PackageUserState state = new PackageUserState();
    private final Map<ComponentName, Integer> enabled = new HashMap<>();
    private final long installed = System.currentTimeMillis();
    private static final Set<String> DENIED = new HashSet<>();

    static final String[] FEATURES = {
        "android.hardware.touchscreen", "android.hardware.touchscreen.multitouch", "android.hardware.touchscreen.multitouch.distinct", "android.hardware.wifi", "android.hardware.telephony", "android.hardware.telephony.gsm", "android.hardware.location", "android.hardware.location.network", "android.hardware.screen.portrait", "android.hardware.screen.landscape",
        "android.hardware.ram.normal", "android.hardware.faketouch", "android.hardware.camera.any", "android.software.webview", "android.software.input_methods", "android.software.app_widgets", "android.software.autofill", "android.software.print", "android.software.connectionservice", "android.software.activities_on_secondary_displays",
    };

    void load(String path, String libs, String abi) throws Exception {
        PackageParser p = new PackageParser();
        p.setCallback(new PackageParser.Callback() { public boolean hasFeature(String f) { return hasSystemFeature(f, 0); } public String[] getOverlayPaths(String a, String b) { return null; } public String[] getOverlayApks(String a) { return null; } });
        PackageParser.Package a = p.parsePackage(new File(path), 0);
        PackageParser.collectCertificates(a, false);
        ApplicationInfo i = a.applicationInfo;
        paths(a, path);
        i.uid = Process.myUid();
        i.credentialProtectedDataDir = i.dataDir = "/data/user/0/" + a.packageName; i.deviceProtectedDataDir = "/data/user_de/0/" + a.packageName;
        i.nativeLibraryDir = libs; i.nativeLibraryRootDir = libs; i.primaryCpuAbi = abi;
        i.flags |= ApplicationInfo.FLAG_INSTALLED | ApplicationInfo.FLAG_HAS_CODE;
        i.targetSdkVersion = a.applicationInfo.targetSdkVersion;
        state.installed = true;
        app = a;
        all.put(a.packageName, a);
    }
    /** То, что после разбора дописывает установщик системы: пути и имена процессов. */
    private static void paths(PackageParser.Package a, String path) {
        ApplicationInfo i = a.applicationInfo;
        if (i.processName == null) i.processName = i.packageName;
        for (PackageParser.Activity c : a.activities) if (c.info.processName == null) c.info.processName = i.processName;
        for (PackageParser.Activity c : a.receivers) if (c.info.processName == null) c.info.processName = i.processName;
        for (PackageParser.Service c : a.services) if (c.info.processName == null) c.info.processName = i.processName;
        for (PackageParser.Provider c : a.providers) if (c.info.processName == null) c.info.processName = i.processName;
        i.sourceDir = i.publicSourceDir = path; i.scanSourceDir = i.scanPublicSourceDir = new File(path).getParent();
    }
    void loadSystem() throws Exception {
        PackageParser p = new PackageParser();
        PackageParser.Package a = p.parsePackage(new File("/system/framework/framework-res.apk"), PackageParser.PARSE_IS_SYSTEM_DIR);
        paths(a, "/system/framework/framework-res.apk");
        a.applicationInfo.uid = 1000;
        a.applicationInfo.flags |= ApplicationInfo.FLAG_SYSTEM;
        all.put("android", a);
    }

    private PackageParser.Package pkg(String n) { return all.get(n); }
    private boolean on(ComponentName n, ComponentInfo c, int flags) { int s = enabled.getOrDefault(n, 0); return (flags & PackageManager.MATCH_DISABLED_COMPONENTS) != 0 || (s == 0 ? c.enabled : s == 1); }

    public boolean isPackageAvailable(String n, int u) { return pkg(n) != null || Desk.NAME.getPackageName().equals(n); }
    public ApplicationInfo getApplicationInfo(String n, int flags, int u) { if (Desk.NAME.getPackageName().equals(n)) return Desk.app(); PackageParser.Package p = pkg(n); return p == null ? null : PackageParser.generateApplicationInfo(p, flags, state, 0); }
    public PackageInfo getPackageInfo(String n, int flags, int u) { if (Desk.NAME.getPackageName().equals(n)) return Desk.pack();
        PackageParser.Package p = pkg(n);
        if (p == null) return null;
        return PackageParser.generatePackageInfo(p, new int[] {3003, 3002}, flags, installed, installed, new ArraySet<>(p.requestedPermissions), state, 0);
    }
    public PackageInfo getPackageInfoVersioned(VersionedPackage v, int flags, int u) { return getPackageInfo(v.getPackageName(), flags, u); }
    public int getPackageUid(String n, int flags, int u) { PackageParser.Package p = pkg(n); return p == null ? -1 : p.applicationInfo.uid; }
    public int[] getPackageGids(String n, int flags, int u) { return pkg(n) == null ? null : new int[] {3003, 3002}; }
    public String[] getPackagesForUid(int uid) { for (PackageParser.Package p : all.values()) if (p.applicationInfo.uid == uid) return new String[] {p.packageName}; return null; }
    public String getNameForUid(int uid) { String[] p = getPackagesForUid(uid); return p == null ? null : p[0]; }
    public String[] getNamesForUids(int[] u) { String[] r = new String[u.length]; for (int i = 0; i < r.length; i++) r[i] = getNameForUid(u[i]); return r; }
    public List<String> getAllPackages() { return new ArrayList<>(all.keySet()); }
    public ParceledListSlice getInstalledPackages(int flags, int u) { List<PackageInfo> r = new ArrayList<>(); for (String n : all.keySet()) r.add(getPackageInfo(n, flags, u)); return new ParceledListSlice<>(r); }
    public ParceledListSlice getInstalledApplications(int flags, int u) { List<ApplicationInfo> r = new ArrayList<>(); for (String n : all.keySet()) r.add(getApplicationInfo(n, flags, u)); return new ParceledListSlice<>(r); }
    public String getInstallerPackageName(String n) { return null; }
    public InstallSourceInfo getInstallSourceInfo(String n) { return new InstallSourceInfo(null, null, null, null); }
    public boolean isInstantApp(String n, int u) { return false; }
    public String[] currentToCanonicalPackageNames(String[] n) { return n; }
    public String[] canonicalToCurrentPackageNames(String[] n) { return n; }
    public int checkSignatures(String a, String b) { return a.equals(b) ? 0 : pkg(a) == null || pkg(b) == null ? -4 : -3; }
    public boolean hasSigningCertificate(String n, byte[] c, int type) {
        PackageParser.Package p = pkg(n);
        if (p == null) return false;
        return type == PackageManager.CERT_INPUT_SHA256 ? p.mSigningDetails.hasSha256Certificate(c) : p.mSigningDetails.hasCertificate(c);
    }

    // ---- части приложения ----
    private PackageParser.Activity activity(List<PackageParser.Activity> l, ComponentName n) { for (PackageParser.Activity a : l) if (a.getComponentName().equals(n)) return a; return null; }
    public ActivityInfo getActivityInfo(ComponentName n, int flags, int u) { if (n.equals(Desk.NAME)) return Desk.info(); PackageParser.Package p = pkg(n.getPackageName()); PackageParser.Activity a = p == null ? null : activity(p.activities, n); return a == null || !on(n, a.info, flags) ? null : PackageParser.generateActivityInfo(a, flags, state, 0); }
    public ActivityInfo getReceiverInfo(ComponentName n, int flags, int u) { PackageParser.Package p = pkg(n.getPackageName()); PackageParser.Activity a = p == null ? null : activity(p.receivers, n); return a == null || !on(n, a.info, flags) ? null : PackageParser.generateActivityInfo(a, flags, state, 0); }
    public ServiceInfo getServiceInfo(ComponentName n, int flags, int u) { PackageParser.Package p = pkg(n.getPackageName()); if (p != null) for (PackageParser.Service s : p.services) if (s.getComponentName().equals(n) && on(n, s.info, flags)) return PackageParser.generateServiceInfo(s, flags, state, 0); return null; }
    public ProviderInfo getProviderInfo(ComponentName n, int flags, int u) { PackageParser.Package p = pkg(n.getPackageName()); if (p != null) for (PackageParser.Provider s : p.providers) if (s.getComponentName().equals(n)) return PackageParser.generateProviderInfo(s, flags, state, 0); return null; }
    public ProviderInfo resolveContentProvider(String auth, int flags, int u) { for (PackageParser.Package p : all.values()) for (PackageParser.Provider s : p.providers) if (s.info.authority != null && Arrays.asList(s.info.authority.split(";")).contains(auth)) return PackageParser.generateProviderInfo(s, flags, state, 0); return null; }
    List<ProviderInfo> providers() { List<ProviderInfo> r = new ArrayList<>(); for (PackageParser.Provider s : app.providers) if (on(s.getComponentName(), s.info, 0) && (s.info.processName == null || s.info.processName.equals(app.applicationInfo.processName))) r.add(PackageParser.generateProviderInfo(s, PackageManager.GET_META_DATA | PackageManager.GET_URI_PERMISSION_PATTERNS, state, 0)); r.sort((a, b) -> b.initOrder - a.initOrder); return r; }
    public ParceledListSlice queryContentProviders(String process, int uid, int flags, String meta) { return new ParceledListSlice<>(process == null || uid == Process.myUid() ? providers() : new ArrayList<ProviderInfo>()); }

    private static boolean match(IntentFilter f, Intent i, String type) { return f.match(i.getAction(), type, i.getScheme(), i.getData(), i.getCategories(), "droid") >= 0; }
    private static boolean filled(ResolveInfo x) { return x.activityInfo != null || x.serviceInfo != null || x.providerInfo != null; }
    private <C extends PackageParser.Component<? extends IntentFilter>> List<ResolveInfo> query(Intent i, String type, int flags, java.util.function.Function<PackageParser.Package, List<C>> part, java.util.function.BiConsumer<ResolveInfo, C> put) {
        List<ResolveInfo> r = new ArrayList<>();
        if (i.getComponent() == null && i.getSelector() != null) i = i.getSelector();
        ComponentName want = i.getComponent();
        for (PackageParser.Package p : all.values()) {
            if (i.getPackage() != null && !i.getPackage().equals(p.packageName)) continue;
            for (C c : part.apply(p)) {
                if (want != null) { if (c.getComponentName().equals(want)) { ResolveInfo x = new ResolveInfo(); put.accept(x, c); if (filled(x)) r.add(x); } continue; }
                for (IntentFilter f : c.intents) {
                    if (!match(f, i, type) || (flags & PackageManager.MATCH_DEFAULT_ONLY) != 0 && !f.hasCategory(Intent.CATEGORY_DEFAULT)) continue;
                    ResolveInfo x = new ResolveInfo();
                    put.accept(x, c);
                    if (!filled(x)) break;
                    x.filter = new IntentFilter(f); x.priority = f.getPriority(); x.match = IntentFilter.MATCH_CATEGORY_SCHEME; x.isDefault = f.hasCategory(Intent.CATEGORY_DEFAULT);
                    r.add(x);
                    break;
                }
            }
        }
        r.sort((a, b) -> b.priority - a.priority);
        return r;
    }
    /** Схемы ссылок, которые приложение открывает из браузера (кроме обычных веб-адресов). */
    java.util.Set<String> schemes() {
        java.util.Set<String> r = new java.util.TreeSet<>();
        for (PackageParser.Activity a : app.activities) for (IntentFilter f : a.intents) if (f.hasAction(Intent.ACTION_VIEW) && f.hasCategory(Intent.CATEGORY_BROWSABLE)) for (int k = 0; k < f.countDataSchemes(); k++) { String s = f.getDataScheme(k).toLowerCase(java.util.Locale.ROOT); if (!s.startsWith("http")) r.add(s); }
        return r;
    }
    List<ResolveInfo> activities(Intent i, String type, int flags) { List<ResolveInfo> r = own(i, type, flags); if (Desk.can(i, type)) r.add(Desk.found(i)); return r; }
    private List<ResolveInfo> own(Intent i, String type, int flags) { return query(i, type, flags, p -> p.activities, (x, c) -> x.activityInfo = getActivityInfo(c.getComponentName(), flags, 0)); }
    List<ResolveInfo> receivers(Intent i, String type, int flags) { return query(i, type, flags, p -> p.receivers, (x, c) -> x.activityInfo = getReceiverInfo(c.getComponentName(), flags, 0)); }
    List<ResolveInfo> services(Intent i, String type, int flags) { return query(i, type, flags, p -> p.services, (x, c) -> x.serviceInfo = getServiceInfo(c.getComponentName(), flags, 0)); }
    public ParceledListSlice queryIntentActivities(Intent i, String type, int flags, int u) { return new ParceledListSlice<>(activities(i, type, flags)); }
    public ParceledListSlice queryIntentReceivers(Intent i, String type, int flags, int u) { return new ParceledListSlice<>(receivers(i, type, flags)); }
    public ParceledListSlice queryIntentServices(Intent i, String type, int flags, int u) { return new ParceledListSlice<>(services(i, type, flags)); }
    public ResolveInfo resolveIntent(Intent i, String type, int flags, int u) { List<ResolveInfo> l = activities(i, type, flags); return l.isEmpty() ? null : l.get(0); }
    public ResolveInfo resolveService(Intent i, String type, int flags, int u) { List<ResolveInfo> l = services(i, type, flags); return l.isEmpty() ? null : l.get(0); }
    Intent launcher() {
        Intent i = new Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER).setPackage(app.packageName);
        List<ResolveInfo> l = activities(i, null, 0);
        if (l.isEmpty()) return null;
        ActivityInfo a = l.get(0).activityInfo;
        return i.setComponent(new ComponentName(a.packageName, a.name)).setFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
    }

    public int getComponentEnabledSetting(ComponentName n, int u) { return enabled.getOrDefault(n, 0); }
    public void setComponentEnabledSetting(ComponentName n, int s, int flags, int u) { enabled.put(n, s); }
    public int getApplicationEnabledSetting(String n, int u) { if (pkg(n) == null) throw new IllegalArgumentException("Unknown package: " + n); return 0; }

    // ---- возможности и разрешения ----
    public boolean hasSystemFeature(String n, int v) { return Arrays.asList(FEATURES).contains(n); }
    public ParceledListSlice getSystemAvailableFeatures() { List<FeatureInfo> r = new ArrayList<>(); for (String n : FEATURES) { FeatureInfo f = new FeatureInfo(); f.name = n; r.add(f); } return new ParceledListSlice<>(r); }
    public String[] getSystemSharedLibraryNames() { return new String[] {"android.test.base", "android.test.mock", "android.test.runner", "org.apache.http.legacy"}; }
    public int checkPermission(String perm, String n, int u) { PackageParser.Package p = pkg(n); return p != null && p.requestedPermissions.contains(perm) && !DENIED.contains(perm) ? 0 : -1; }
    public int checkUidPermission(String perm, int uid) { String[] p = getPackagesForUid(uid); return p == null ? -1 : checkPermission(perm, p[0], 0); }
    public int getPermissionFlags(String a, String b, int u) { return 0; }
    public PermissionInfo getPermissionInfo(String n, String who, int flags) { for (PackageParser.Package p : all.values()) for (PackageParser.Permission x : p.permissions) if (x.info.name.equals(n)) return PackageParser.generatePermissionInfo(x, flags); return null; }
    public PermissionGroupInfo getPermissionGroupInfo(String n, int flags) { for (PackageParser.Package p : all.values()) for (PackageParser.PermissionGroup x : p.permissionGroups) if (x.info.name.equals(n)) return PackageParser.generatePermissionGroupInfo(x, flags); return null; }
    public boolean canRequestPackageInstalls(String n, int u) { return false; }
    public String getPermissionControllerPackageName() { return "com.android.permissioncontroller"; }
    public String getServicesSystemSharedLibraryPackageName() { return "android"; }
    public String getSharedSystemSharedLibraryPackageName() { return "android"; }
    public int getInstallLocation() { return 0; }
}
