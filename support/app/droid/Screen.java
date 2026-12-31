package droid;

import android.content.res.Configuration;
import android.graphics.Point;
import android.graphics.Rect;
import android.hardware.display.IDisplayManagerCallback;
import android.os.LocaleList;
import android.os.SystemProperties;
import android.view.Display;
import android.view.DisplayInfo;
import android.view.Surface;

/** Экран: один, размеры из свойств `droid.screen.*`. */
public final class Screen {
    private static final Screen ME = new Screen();
    static Screen get() { return ME; }
    static final int W = SystemProperties.getInt("droid.screen.width", 720), H = SystemProperties.getInt("droid.screen.height", 1280), DPI = SystemProperties.getInt("ro.sf.lcd_density", 320);

    static DisplayInfo info() {
        DisplayInfo i = new DisplayInfo();
        i.displayId = 0; i.layerStack = 0; i.name = "Built-in Screen"; i.type = Display.TYPE_INTERNAL; i.uniqueId = "local:0"; i.flags = Display.FLAG_SECURE | Display.FLAG_SUPPORTS_PROTECTED_BUFFERS;
        i.appWidth = i.logicalWidth = W; i.appHeight = i.logicalHeight = H;
        i.smallestNominalAppWidth = i.smallestNominalAppHeight = Math.min(W, H); i.largestNominalAppWidth = i.largestNominalAppHeight = Math.max(W, H);
        i.rotation = Surface.ROTATION_0; i.modeId = i.defaultModeId = 1; i.supportedModes = new Display.Mode[] {new Display.Mode(1, W, H, 60f)}; i.supportedColorModes = new int[] {0};
        i.logicalDensityDpi = DPI; i.physicalXDpi = i.physicalYDpi = DPI; i.state = Display.STATE_ON; i.ownerUid = 0;
        i.presentationDeadlineNanos = 1_000_000; i.appVsyncOffsetNanos = 0;
        return i;
    }
    static Configuration config() {
        Configuration c = new Configuration();
        c.setToDefaults();
        c.fontScale = 1f;
        c.mcc = 250; c.mnc = 1;
        c.setLocales(LocaleList.forLanguageTags(SystemProperties.get("ro.product.locale", "ru-RU")));
        c.densityDpi = DPI;
        c.screenWidthDp = W * 160 / DPI; c.screenHeightDp = H * 160 / DPI; c.smallestScreenWidthDp = Math.min(c.screenWidthDp, c.screenHeightDp);
        c.compatScreenWidthDp = c.screenWidthDp; c.compatScreenHeightDp = c.screenHeightDp; c.compatSmallestScreenWidthDp = c.smallestScreenWidthDp;
        c.orientation = W < H ? Configuration.ORIENTATION_PORTRAIT : Configuration.ORIENTATION_LANDSCAPE;
        c.screenLayout = Configuration.SCREENLAYOUT_SIZE_NORMAL | (Math.max(W, H) * 10 >= Math.min(W, H) * 17 ? Configuration.SCREENLAYOUT_LONG_YES : Configuration.SCREENLAYOUT_LONG_NO) | Configuration.SCREENLAYOUT_LAYOUTDIR_LTR | Configuration.SCREENLAYOUT_ROUND_NO;
        c.uiMode = Configuration.UI_MODE_TYPE_NORMAL | (SystemProperties.getBoolean("droid.dark", false) ? Configuration.UI_MODE_NIGHT_YES : Configuration.UI_MODE_NIGHT_NO);
        c.colorMode = Configuration.COLOR_MODE_WIDE_COLOR_GAMUT_NO | Configuration.COLOR_MODE_HDR_NO;
        c.touchscreen = Configuration.TOUCHSCREEN_FINGER; c.keyboard = Configuration.KEYBOARD_NOKEYS; c.keyboardHidden = Configuration.KEYBOARDHIDDEN_YES; c.hardKeyboardHidden = Configuration.HARDKEYBOARDHIDDEN_YES;
        c.navigation = Configuration.NAVIGATION_NONAV; c.navigationHidden = Configuration.NAVIGATIONHIDDEN_YES;
        Rect r = new Rect(0, 0, W, H);
        c.windowConfiguration.setBounds(r); c.windowConfiguration.setAppBounds(r); c.windowConfiguration.setRotation(Surface.ROTATION_0);
        c.windowConfiguration.setWindowingMode(1); c.windowConfiguration.setActivityType(1);
        c.seq = 1;
        return c;
    }

    // ---- IDisplayManager ----
    public DisplayInfo getDisplayInfo(int id) { return id == 0 ? info() : null; }
    public int[] getDisplayIds() { return new int[] {0}; }
    public Point getStableDisplaySize() { return new Point(W, H); }
    public void registerCallback(IDisplayManagerCallback c) { }
    public int getPreferredWideGamutColorSpaceId() { return 0; }
}
