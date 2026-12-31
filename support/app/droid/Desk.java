package droid;

import android.content.*;
import android.content.pm.*;
import android.net.Uri;
import android.os.Build;
import android.provider.MediaStore;

/**
 * «Компьютер» глазами приложения. Прежде чем поделиться или открыть файл, приложения спрашивают систему, есть ли кому, и без ответа
 * до просьбы не доходят. Отвечаем «есть» ровно на то, что умеем (`Files.handle`, `Host.open`).
 */
final class Desk {
    static final ComponentName NAME = new ComponentName("ru.tocomputer.files", "ru.tocomputer.files.Open");
    static boolean can(Intent i, String type) {
        if (i.getComponent() != null) return i.getComponent().equals(NAME);
        if (i.getPackage() != null && !i.getPackage().equals(NAME.getPackageName())) return false;
        String s = i.getScheme() == null ? "" : i.getScheme().toLowerCase(java.util.Locale.ROOT);
        switch (String.valueOf(i.getAction())) {
            case Intent.ACTION_CHOOSER: case Intent.ACTION_SEND: case Intent.ACTION_SEND_MULTIPLE:
            case Intent.ACTION_GET_CONTENT: case Intent.ACTION_OPEN_DOCUMENT: case Intent.ACTION_CREATE_DOCUMENT: case "android.provider.action.PICK_IMAGES": case MediaStore.ACTION_IMAGE_CAPTURE: case MediaStore.ACTION_VIDEO_CAPTURE: return true;
            case Intent.ACTION_PICK: return !contacts(i, type);
            case Intent.ACTION_VIEW: return s.equals("content") || s.equals("file") || Host.LINKS.contains(s);
            case Intent.ACTION_DIAL: case Intent.ACTION_SENDTO: return Host.LINKS.contains(s);
            default: return settings(i.getAction());
        }
    }
    /** Экраны настроек самого телефона. */
    static boolean settings(String a) { return a != null && a.startsWith("android.settings."); }
    /** Выбор из записной книжки: её у нас нет. */
    static boolean contacts(Intent i, String type) {
        Uri u = i.getData(); String t = type != null ? type : i.getType();
        return u != null && String.valueOf(u.getAuthority()).contains("contacts") || t != null && t.startsWith("vnd.android.cursor");
    }
    static ApplicationInfo app() {
        ApplicationInfo a = new ApplicationInfo(); a.packageName = a.processName = NAME.getPackageName(); a.nonLocalizedLabel = "Компьютер"; a.uid = 10999; a.enabled = true; a.flags = ApplicationInfo.FLAG_INSTALLED | ApplicationInfo.FLAG_HAS_CODE; a.targetSdkVersion = Build.VERSION.SDK_INT;
        return a;
    }
    static ActivityInfo info() {
        ActivityInfo a = new ActivityInfo(); a.packageName = a.processName = NAME.getPackageName(); a.name = NAME.getClassName(); a.nonLocalizedLabel = "Компьютер"; a.exported = a.enabled = true; a.applicationInfo = app();
        return a;
    }
    /** Приложения узнают браузер по фильтру (действие, категория и обе веб-схемы без адресов сайтов) и читают сведения о его пакете. */
    static PackageInfo pack() {
        PackageInfo p = new PackageInfo(); p.packageName = NAME.getPackageName(); p.versionName = "1.0"; p.setLongVersionCode(1); p.applicationInfo = app(); p.activities = new ActivityInfo[] {info()}; p.firstInstallTime = p.lastUpdateTime = Build.TIME;
        p.signatures = new Signature[] {new Signature(NAME.getPackageName().getBytes())}; return p;
    }
    static ResolveInfo found(Intent i) {
        ResolveInfo r = found(); String s = i.getScheme();
        if (Intent.ACTION_VIEW.equals(i.getAction()) && s != null && s.toLowerCase(java.util.Locale.ROOT).startsWith("http")) { r.filter.addAction(Intent.ACTION_VIEW); r.filter.addCategory(Intent.CATEGORY_BROWSABLE); r.filter.addCategory(Intent.CATEGORY_DEFAULT); r.filter.addDataScheme("http"); r.filter.addDataScheme("https"); r.match = IntentFilter.MATCH_CATEGORY_SCHEME; r.handleAllWebDataURI = true; }
        return r;
    }
    private static ResolveInfo found() { ResolveInfo r = new ResolveInfo(); r.activityInfo = info(); r.nonLocalizedLabel = "Компьютер"; r.isDefault = true; r.match = IntentFilter.MATCH_CATEGORY_TYPE; r.filter = new IntentFilter(); return r; }
}
