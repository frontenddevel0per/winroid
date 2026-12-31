package droid;

import android.content.IContentProvider;
import android.os.Bundle;
import android.os.SystemProperties;
import java.util.*;

/** Настройки телефона (Settings.System / Secure / Global): значения живут в памяти. */
public final class Prefs {
    static final IContentProvider PROVIDER = Fake.of(IContentProvider.class, new Prefs());
    private static final Map<String, String> V = new HashMap<>();
    static {
        String[] d = {
            "secure/android_id", SystemProperties.get("droid.android_id", "9774d56d682e549c"), "secure/default_input_method", "com.android.inputmethod.latin/.LatinIME", "secure/location_mode", "3", "secure/accessibility_enabled", "0", "secure/user_setup_complete", "1", "secure/install_non_market_apps", "0",
            "global/device_provisioned", "1", "global/airplane_mode_on", "0", "global/adb_enabled", "0", "global/development_settings_enabled", "0", "global/auto_time", "1", "global/auto_time_zone", "1", "global/wifi_on", "1", "global/mobile_data", "1", "global/device_name", SystemProperties.get("ro.product.model"),
            "global/window_animation_scale", "1", "global/transition_animation_scale", "1", "global/animator_duration_scale", "1", "global/stay_on_while_plugged_in", "0",
            "system/font_scale", "1.0", "system/screen_brightness", "128", "system/screen_brightness_mode", "0", "system/time_12_24", "24", "system/accelerometer_rotation", "0", "system/screen_off_timeout", "60000", "system/haptic_feedback_enabled", "1", "system/sound_effects_enabled", "0",
        };
        for (int i = 0; i < d.length; i += 2) V.put(d[i], d[i + 1]);
    }
    public synchronized Bundle call(String pkg, String feat, String auth, String method, String key, Bundle args) {
        Bundle r = new Bundle();
        int u = method.indexOf('_');
        String table = method.substring(u + 1);
        if (method.startsWith("GET_")) r.putString("value", V.get(table + "/" + key));
        else if (method.startsWith("PUT_")) V.put(table + "/" + key, args == null ? null : args.getString("value"));
        else if (method.startsWith("DELETE_")) V.remove(table + "/" + key);
        else if (method.startsWith("LIST_")) { r.putSerializable("value", new HashMap<String, String>()); }
        return r;
    }
    public String getType(android.net.Uri u) { return null; }
}
