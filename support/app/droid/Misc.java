package droid;

import android.content.ClipData;
import android.content.ClipDescription;
import android.content.IOnPrimaryClipChangedListener;
import android.content.pm.UserInfo;
import android.net.*;
import android.os.*;
import java.util.*;

/** Мелкие службы: у каждой несколько ответов. */
final class Misc {
    static Object get(String n) {
        switch (n) {
            case "user": return new User();
            case "power": return new Power();
            case "connectivity": return new Net();
            case "clipboard": return new Clip();
            case "appops": return new Ops();
            case "uimode": return new Ui();
            case "audio": return new Audio();
            case "platform_compat": return new Compat();
            case "input": return new Input();
            case "phone": return new Phone();
            case "input_method": return new Ime();
            case "mount": return new Mount();
            default: return null;
        }
    }
    public static final class User {
        public UserInfo getUserInfo(int u) { return u == 0 ? Am.get().getCurrentUser() : null; }
        public List<UserInfo> getUsers(boolean a, boolean b, boolean c) { return new ArrayList<>(Collections.singletonList(Am.get().getCurrentUser())); }
        public List<UserInfo> getProfiles(int u, boolean e) { return new ArrayList<>(Collections.singletonList(Am.get().getCurrentUser())); }
        public int[] getProfileIds(int u, boolean e) { return new int[] {0}; }
        public UserInfo getPrimaryUser() { return Am.get().getCurrentUser(); }
        public boolean isUserUnlocked(int u) { return true; }
        public boolean isUserUnlockingOrUnlocked(int u) { return true; }
        public boolean isUserRunning(int u) { return true; }
        public int getUserSerialNumber(int u) { return 0; }
        public Bundle getUserRestrictions(int u) { return new Bundle(); }
        public Bundle getApplicationRestrictions(String p) { return new Bundle(); }
        public Bundle getApplicationRestrictionsForUser(String p, int u) { return new Bundle(); }
        public String getUserName() { return "Owner"; }
    }
    /** Одно хранилище — «внутренняя память», папка /storage/emulated/0. */
    public static final class Mount {
        public android.os.storage.StorageVolume[] getVolumeList(int uid, String pkg, int flags) {
            java.io.File f = new java.io.File("/storage/emulated/0");
            return new android.os.storage.StorageVolume[] {new android.os.storage.StorageVolume("emulated;0", f, f, "Внутренняя память", true, false, true, false, 0, android.os.UserHandle.of(0), null, android.os.Environment.MEDIA_MOUNTED)};
        }
        public android.os.storage.VolumeInfo[] getVolumes(int flags) { return new android.os.storage.VolumeInfo[0]; }
        public android.os.storage.VolumeRecord[] getVolumeRecords(int flags) { return new android.os.storage.VolumeRecord[0]; }
        public android.os.storage.DiskInfo[] getDisks() { return new android.os.storage.DiskInfo[0]; }
        public boolean isUserKeyUnlocked(int u) { return true; }
        public String getPrimaryStorageUuid() { return null; }
        public int getEncryptionState() { return 0; }
        public String getMountedObbPath(String p) { return null; }
        public boolean isObbMounted(String p) { return false; }
        public void mkdirs(String pkg, String path) { new java.io.File(path).mkdirs(); }
    }
    public static final class Power {
        public boolean isInteractive() { return true; }
        public PowerSaveState getPowerSaveState(int s) { return new PowerSaveState.Builder().setBatterySaverEnabled(false).setGlobalBatterySaverEnabled(false).setLocationMode(0).setBrightnessFactor(1f).build(); }
        public boolean isWakeLockLevelSupported(int l) { return true; }
        public boolean isIgnoringBatteryOptimizations(String p) { return false; }
    }
    public static final class Net {
        private static final Network NET = new Network(100);
        private static NetworkInfo info() { NetworkInfo i = new NetworkInfo(ConnectivityManager.TYPE_WIFI, 0, "WIFI", ""); i.setDetailedState(NetworkInfo.DetailedState.CONNECTED, null, null); i.setIsAvailable(true); return i; }
        static NetworkCapabilities caps() {
            return new NetworkCapabilities().addTransportType(NetworkCapabilities.TRANSPORT_WIFI).addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET).addCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED).addCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED)
                .addCapability(NetworkCapabilities.NET_CAPABILITY_NOT_ROAMING).addCapability(NetworkCapabilities.NET_CAPABILITY_FOREGROUND).addCapability(NetworkCapabilities.NET_CAPABILITY_NOT_CONGESTED).addCapability(NetworkCapabilities.NET_CAPABILITY_NOT_SUSPENDED).setLinkDownstreamBandwidthKbps(50000).setLinkUpstreamBandwidthKbps(20000);
        }
        static LinkProperties link() { LinkProperties l = new LinkProperties(); l.setInterfaceName("wlan0"); try { l.addDnsServer(java.net.InetAddress.getByAddress(new byte[] {10, 0, 2, 3})); } catch (java.net.UnknownHostException e) { throw new AssertionError(e); } return l; }
        public Network getActiveNetwork() { return NET; }
        public Network getActiveNetworkForUid(int uid, boolean b) { return NET; }
        public NetworkInfo getActiveNetworkInfo() { return info(); }
        public NetworkInfo getActiveNetworkInfoForUid(int uid, boolean b) { return info(); }
        public NetworkInfo getNetworkInfo(int t) { return t == 1 ? info() : null; }
        public NetworkInfo getNetworkInfoForUid(Network n, int uid, boolean b) { return info(); }
        public NetworkInfo[] getAllNetworkInfo() { return new NetworkInfo[] {info()}; }
        public Network getNetworkForType(int t) { return t == 1 ? NET : null; }
        public Network[] getAllNetworks() { return new Network[] {NET}; }
        public boolean isNetworkSupported(int t) { return t == 0 || t == 1; }
        public boolean isActiveNetworkMetered() { return false; }
        public LinkProperties getLinkProperties(Network n) { return link(); }
        public LinkProperties getActiveLinkProperties() { return link(); }
        public LinkProperties getLinkPropertiesForType(int t) { return link(); }
        public NetworkCapabilities getNetworkCapabilities(Network n, String pkg) { return caps(); }
        public ProxyInfo getProxyForNetwork(Network n) { return null; }
        private NetworkRequest ask(NetworkCapabilities c, Messenger m, NetworkRequest.Type type) {
            NetworkRequest r = new NetworkRequest(new NetworkCapabilities(c), -1, next++, type);
            // ответ «сеть есть»: CALLBACK_AVAILABLE
            if (m != null && (c == null || !c.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) && !c.hasTransport(NetworkCapabilities.TRANSPORT_VPN))) Am.MAIN.post(() -> {
                Message x = Message.obtain();
                x.what = ConnectivityManager.CALLBACK_AVAILABLE; x.arg1 = 0;
                Bundle b = new Bundle();
                b.putParcelable("NetworkRequest", r); b.putParcelable("Network", NET); b.putParcelable("NetworkCapabilities", caps()); b.putParcelable("LinkProperties", link());
                x.setData(b);
                try { m.send(x); } catch (RemoteException e) { throw e.rethrowFromSystemServer(); }
            });
            return r;
        }
        private int next = 1;
        public NetworkRequest listenForNetwork(NetworkCapabilities c, Messenger m, IBinder b, String pkg) { return ask(c, m, NetworkRequest.Type.LISTEN); }
        public NetworkRequest requestNetwork(NetworkCapabilities c, Messenger m, int t, IBinder b, int legacy, String pkg, String feat) { return ask(c == null ? caps() : c, m, c == null ? NetworkRequest.Type.TRACK_DEFAULT : NetworkRequest.Type.REQUEST); }
    }
    public static final class Clip {
        private ClipData d; private final List<IOnPrimaryClipChangedListener> l = new ArrayList<>();
        public void setPrimaryClip(ClipData c, String p, int u) throws RemoteException { d = c; if (c != null && c.getItemCount() > 0 && c.getItemAt(0).getText() != null) Host.copied(c.getItemAt(0).getText().toString()); for (IOnPrimaryClipChangedListener x : new ArrayList<>(l)) x.dispatchPrimaryClipChanged(); }
        public void clearPrimaryClip(String p, int u) { d = null; }
        public ClipData getPrimaryClip(String p, int u) { return d; }
        public ClipDescription getPrimaryClipDescription(String p, int u) { return d == null ? null : d.getDescription(); }
        public boolean hasPrimaryClip(String p, int u) { return d != null; }
        public boolean hasClipboardText(String p, int u) { return d != null && d.getItemCount() > 0 && d.getItemAt(0).getText() != null; }
        public void addPrimaryClipChangedListener(IOnPrimaryClipChangedListener x, String p, int u) { l.add(x); }
        public void removePrimaryClipChangedListener(IOnPrimaryClipChangedListener x, String p, int u) { l.remove(x); }
    }
    /** Всё, на что у приложения есть разрешение, можно. */
    public static final class Ops {
        public int checkPackage(int uid, String p) { return 0; }
        public boolean shouldCollectNotes(int op) { return false; }
    }
    public static final class Ui { public int getCurrentModeType() { return 1; } public int getNightMode() { return SystemProperties.getBoolean("droid.dark", false) ? 2 : 1; } }
    public static final class Audio {
        public int getStreamVolume(int s) { return 7; }
        public int getStreamMaxVolume(int s) { return 15; }
        public int getRingerModeExternal() { return 2; }
        public int getRingerModeInternal() { return 2; }
        public int requestAudioFocus(android.media.AudioAttributes a, int h, IBinder b, android.media.IAudioFocusDispatcher d, String c, String p, int f, android.media.audiopolicy.IAudioPolicyCallback x, int sdk) { return 1; }
        public int abandonAudioFocus(android.media.IAudioFocusDispatcher d, String c, android.media.AudioAttributes a, String p) { return 1; }
    }
    /** Поведение по версии, под которую собрано приложение. */
    public static final class Compat {
        public boolean isChangeEnabled(long id, android.content.pm.ApplicationInfo a) { return dalvik.system.VMRuntime.getRuntime() != null; }
        public boolean isChangeEnabledByPackageName(long id, String p, int u) { return true; }
        public boolean isChangeEnabledByUid(long id, int uid) { return true; }
    }
    /** Палец и виртуальная клавиатура. */
    public static final class Input {
        private final Map<Integer, android.view.InputDevice> all = new HashMap<>();
        public int[] getInputDeviceIds() { return new int[] {-1, 1}; }
        public synchronized android.view.InputDevice getInputDevice(int id) {
            if (id != -1 && id != 1) return null;
            android.view.InputDevice d = all.get(id);
            if (d == null) try {
                java.lang.reflect.Constructor<android.view.KeyCharacterMap> k = android.view.KeyCharacterMap.class.getDeclaredConstructor(long.class);
                k.setAccessible(true);
                java.lang.reflect.Constructor<android.view.InputDevice> c = android.view.InputDevice.class.getDeclaredConstructor(int.class, int.class, int.class, String.class, int.class, int.class, String.class, boolean.class, int.class, int.class, android.view.KeyCharacterMap.class, boolean.class, boolean.class, boolean.class);
                c.setAccessible(true);
                boolean touch = id == 1;
                d = c.newInstance(id, 2, 0, touch ? "touchscreen" : "Virtual", 0, 0, touch ? "touchscreen" : "a718a782d34bc767f4689c232d64d527998ea7fd", false, touch ? 0x1002 : 0x301, touch ? 0 : 2, k.newInstance(1L), false, false, false);
                if (touch) {
                    java.lang.reflect.Method r = android.view.InputDevice.class.getDeclaredMethod("addMotionRange", int.class, int.class, float.class, float.class, float.class, float.class, float.class);
                    r.setAccessible(true);
                    r.invoke(d, 0, 0x1002, 0f, Screen.W - 1f, 0f, 0f, 0f); r.invoke(d, 1, 0x1002, 0f, Screen.H - 1f, 0f, 0f, 0f); r.invoke(d, 2, 0x1002, 0f, 1f, 0f, 0f, 0f); r.invoke(d, 3, 0x1002, 0f, 1f, 0f, 0f, 0f);
                }
                all.put(id, d);
            } catch (ReflectiveOperationException e) { throw new RuntimeException(e); }
            return d;
        }
        public boolean isInputDeviceEnabled(int id) { return true; }
        public boolean hasKeys(int id, int mask, int[] keys, boolean[] r) { for (int i = 0; i < r.length; i++) r[i] = keys[i] == 4 || keys[i] == 24 || keys[i] == 25 || keys[i] == 26; return true; }
    }
    public static final class Phone {
        public int getActivePhoneType() { return 1; }
        public int getActivePhoneTypeForSlot(int s) { return 1; }
        public int getActiveModemCount() { return 1; }
        public int getPhoneCount() { return 1; }
        public boolean hasIccCardUsingSlotIndex(int s) { return true; }
        public String getNetworkCountryIsoForPhone(int p) { return "ru"; }
    }
    public static final class Ime {
        // экранной клавиатуры нет: печатают на настоящей, текст приходит в поле с фокусом через type()
        private static com.android.internal.view.IInputContext input;
        private static int action, seq;
        private static boolean on;
        private static final com.android.internal.view.IInputMethodSession SESSION = Fake.of(com.android.internal.view.IInputMethodSession.class, null);
        public boolean showSoftInput(com.android.internal.view.IInputMethodClient c, IBinder w, int f, ResultReceiver r) { if (r != null) r.send(0, null); return true; }
        public boolean hideSoftInput(com.android.internal.view.IInputMethodClient c, IBinder w, int f, ResultReceiver r) { if (r != null) r.send(1, null); return true; }
        public com.android.internal.view.InputBindResult startInputOrWindowGainedFocus(int why, com.android.internal.view.IInputMethodClient c, IBinder w, int f, int mode, int wf, android.view.inputmethod.EditorInfo e, com.android.internal.view.IInputContext i, int missing, int sdk) {
            if (e == null) return new com.android.internal.view.InputBindResult(com.android.internal.view.InputBindResult.ResultCode.SUCCESS_REPORT_WINDOW_FOCUS_ONLY, null, null, null, -1, null);
            if (!on) try { on = true; c.setActive(true, false); } catch (RemoteException x) { throw x.rethrowFromSystemServer(); }
            input = i; action = e.imeOptions & android.view.inputmethod.EditorInfo.IME_MASK_ACTION;
            return new com.android.internal.view.InputBindResult(com.android.internal.view.InputBindResult.ResultCode.SUCCESS_WITH_IME_SESSION, SESSION, null, "com.android.inputmethod.latin/.LatinIME", ++seq, null);
        }
        public List<android.view.inputmethod.InputMethodInfo> getInputMethodList(int u) { return new ArrayList<>(); }
        public List<android.view.inputmethod.InputMethodInfo> getEnabledInputMethodList(int u) { return new ArrayList<>(); }
        /** Набранный текст (зовёт движок). Нет поля с фокусом — пропадает. */
        static void type(String s) throws RemoteException { if (input != null) input.commitText(s, 1); }
        /** Есть ли поле, куда печатать. */
        static boolean ready() { return input != null; }
    }
}
