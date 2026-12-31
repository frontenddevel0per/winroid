package droid;

import android.os.IBinder;
import android.os.IServiceManager;
import java.lang.reflect.Field;
import java.util.HashMap;
import java.util.Map;

/** Имя службы → интерфейс и кто за неё отвечает. Создаются при первом обращении. */
public final class Services {
    private static final Map<String, IBinder> LIVE = new HashMap<>();
    private static final Map<String, String> FACES = new HashMap<>();
    static {
        String[] f = {
            "activity", "android.app.IActivityManager", "activity_task", "android.app.IActivityTaskManager", "package", "android.content.pm.IPackageManager", "permissionmgr", "android.permission.IPermissionManager",
            "window", "android.view.IWindowManager", "display", "android.hardware.display.IDisplayManager", "input_method", "com.android.internal.view.IInputMethodManager", "power", "android.os.IPowerManager", "user", "android.os.IUserManager",
            "connectivity", "android.net.IConnectivityManager", "notification", "android.app.INotificationManager", "clipboard", "android.content.IClipboard", "audio", "android.media.IAudioService", "accessibility", "android.view.accessibility.IAccessibilityManager",
            "uimode", "android.app.IUiModeManager", "alarm", "android.app.IAlarmManager", "jobscheduler", "android.app.job.IJobScheduler", "appops", "com.android.internal.app.IAppOpsService", "vibrator", "android.os.IVibratorService",
            "phone", "com.android.internal.telephony.ITelephony", "iphonesubinfo", "com.android.internal.telephony.IPhoneSubInfo", "isub", "com.android.internal.telephony.ISub", "telephony.registry", "com.android.internal.telephony.ITelephonyRegistry", "carrier_config", "com.android.internal.telephony.ICarrierConfigLoader",
            "wifi", "android.net.wifi.IWifiManager", "location", "android.location.ILocationManager", "device_policy", "android.app.admin.IDevicePolicyManager", "batterystats", "com.android.internal.app.IBatteryStats", "batteryproperties", "android.os.IBatteryPropertiesRegistrar",
            "keyguard", "android.app.IKeyguard", "trust", "android.app.trust.ITrustManager", "input", "android.hardware.input.IInputManager", "account", "android.accounts.IAccountManager", "content", "android.content.IContentService", "webviewupdate", "android.webkit.IWebViewUpdateService",
            "netpolicy", "android.net.INetworkPolicyManager", "netstats", "android.net.INetworkStatsService", "mount", "android.os.storage.IStorageManager", "storagestats", "android.app.usage.IStorageStatsManager", "thermalservice", "android.os.IThermalService", "shortcut", "android.content.pm.IShortcutService",
            "usagestats", "android.app.usage.IUsageStatsManager", "deviceidle", "android.os.IDeviceIdleController", "biometric", "android.hardware.biometrics.IBiometricService", "auth", "android.hardware.biometrics.IAuthService", "fingerprint", "android.hardware.fingerprint.IFingerprintService", "face", "android.hardware.face.IFaceService",
            "statusbar", "com.android.internal.statusbar.IStatusBarService", "role", "android.app.role.IRoleManager", "media_session", "android.media.session.ISessionManager", "media_router", "android.media.IMediaRouterService", "bluetooth_manager", "android.bluetooth.IBluetoothManager", "launcherapps", "android.content.pm.ILauncherApps",
            "companiondevice", "android.companion.ICompanionDeviceManager", "search", "android.app.ISearchManager", "textservices", "com.android.internal.textservice.ITextServicesManager", "dropbox", "com.android.internal.os.IDropBoxManagerService", "platform_compat", "com.android.internal.compat.IPlatformCompat", "uri_grants", "android.app.IUriGrantsManager",
            "overlay", "android.content.om.IOverlayManager", "graphicsstats", "android.view.IGraphicsStats", "servicediscovery", "android.net.nsd.INsdManager", "lock_settings", "com.android.internal.widget.ILockSettings", "wallpaper", "android.app.IWallpaperManager", "print", "android.print.IPrintManager", "country_detector", "android.location.ICountryDetector",
            "telecom", "com.android.internal.telecom.ITelecomService", "isms", "com.android.internal.telephony.ISms", "restrictions", "android.content.IRestrictionsManager", "crossprofileapps", "android.content.pm.ICrossProfileApps", "slice", "android.app.slice.ISliceManager", "network_management", "android.os.INetworkManagementService", "color_display", "android.hardware.display.IColorDisplayManager",
            "contentcapture", null, "autofill", null, "nfc", null, "SurfaceFlinger", null, "gpu", null, "media.camera", null,
        };
        for (int i = 0; i < f.length; i += 2) FACES.put(f[i], f[i + 1]);
    }

    /** Медиасессии: управлять проигрыванием снаружи некому, но сама сессия у приложения есть. */
    static final class Sessions {
        public android.media.session.ISession createSession(String pkg, android.media.session.ISessionCallback cb, String tag, android.os.Bundle info, int user) { return Fake.of(android.media.session.ISession.class, new One()); }
        static final class One { private final android.media.session.ISessionController c = Fake.of(android.media.session.ISessionController.class, null); public android.media.session.ISessionController getController() { return c; } }
    }
    private static Object impl(String name) {
        switch (name) {
            case "activity": return Am.get();
            case "activity_task": return Atm.get();
            case "package": case "permissionmgr": return Pm.get();
            case "window": return Wm.get();
            case "notification": return new Toasts();
            case "media_session": return new Sessions();
            case "display": return Screen.get();
            case "content": case "user": case "power": case "connectivity": case "clipboard": case "appops": case "uimode": case "audio": case "platform_compat": case "input": case "device_policy": case "webviewupdate": case "input_method": case "mount": case "telephony.registry": case "phone": case "iphonesubinfo": case "isub": case "accessibility": case "account": return Misc.get(name);
            default: return null;
        }
    }
    public static synchronized IBinder find(String name) {
        IBinder b = LIVE.get(name);
        if (b != null || LIVE.containsKey(name)) return b;
        String face = FACES.get(name);
        if (face == null && !FACES.containsKey(name)) android.util.Log.v("droid", "нет службы " + name);
        b = face == null ? null : Fake.binder(face, impl(name));
        LIVE.put(name, b);
        return b;
    }
    @SuppressWarnings("unchecked")
    static <T extends android.os.IInterface> T face(String name) { return (T) find(name).queryLocalInterface(FACES.get(name)); }

    /** Методы IServiceManager. */
    public static final class Manager {
        public IBinder getService(String n) { return find(n); }
        public IBinder checkService(String n) { return find(n); }
        public boolean isDeclared(String n) { return false; }
        public void addService(String n, IBinder b, boolean x, int d) { synchronized (Services.class) { LIVE.put(n, b); } }
        public String[] listServices(int d) { return FACES.keySet().toArray(new String[0]); }
    }
    static void install() throws ReflectiveOperationException {
        Field f = Class.forName("android.os.ServiceManager").getDeclaredField("sServiceManager");
        f.setAccessible(true);
        f.set(null, Fake.of(IServiceManager.class, new Manager()));
    }
}
