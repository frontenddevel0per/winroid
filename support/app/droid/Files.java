package droid;

import android.app.ActivityThread;
import android.content.*;
import android.content.pm.ProviderInfo;
import android.database.Cursor;
import android.database.MatrixCursor;
import android.net.Uri;
import android.os.*;
import android.provider.*;
import android.util.Log;
import java.io.*;
import java.util.*;
import java.util.concurrent.atomic.AtomicInteger;

/**
 * Файлы между приложением и компьютером. Выбранные на компьютере лежат в `/in/N/имя` (только чтение), сохраняемые приложением —
 * в `/out/N/имя`: дописали и закрыли — движок отдаёт их наружу. Адреса — `content://droid.files/in/N/имя` и `…/out/N/имя`.
 */
public final class Files extends ContentProvider {
    static final String AUTH = "droid.files";
    private static final Files ME = new Files();
    private static final AtomicInteger NEXT = new AtomicInteger(1);
    private static final class Ask { Atm.Rec to; String who; int code; /** снимок «с камеры»: куда положить */ Uri out; boolean shot, video; }
    private static final Map<Integer, Ask> WAIT = new HashMap<>();
    private static ProviderInfo info;

    static synchronized IContentProvider provider() {
        if (info == null) {
            info = new ProviderInfo(); info.authority = AUTH + ";media;downloads"; info.name = Files.class.getName(); info.packageName = Pm.get().app.packageName; info.applicationInfo = Pm.get().app.applicationInfo; info.exported = true; info.grantUriPermissions = true;
            ME.attachInfo(ActivityThread.currentApplication(), info);
        }
        return ME.getIContentProvider();
    }
    static ProviderInfo info() { return info; }
    static boolean ours(String auth) { return auth.equals(AUTH) || auth.equals("media") || auth.equals("downloads"); }

    // ---- просьбы приложения ----
    /** Выбор, создание и «Поделиться». false — не наше дело. */
    static boolean handle(Intent i, Atm.Rec from, String who, int code) {
        String a = String.valueOf(i.getAction());
        if (a.equals(Intent.ACTION_CHOOSER)) { Intent x = i.getParcelableExtra(Intent.EXTRA_INTENT); return x != null && (handle(x, from, who, code) || Host.open(x, from, who, code)); }
        switch (a) {
            case Intent.ACTION_GET_CONTENT: case Intent.ACTION_OPEN_DOCUMENT: case Intent.ACTION_PICK: case "android.provider.action.PICK_IMAGES": {
                if (from == null || code < 0 || a.equals(Intent.ACTION_PICK) && Desk.contacts(i, null)) return false;
                String[] m = i.getStringArrayExtra(Intent.EXTRA_MIME_TYPES); String type = i.getType();
                Ask k = new Ask(); k.to = from; k.who = who; k.code = code; int id = NEXT.getAndIncrement(); WAIT.put(id, k);
                ask(id, m != null && m.length > 0 ? String.join(",", m) : type != null ? type : a.endsWith("PICK_IMAGES") ? "image/*,video/*" : "*/*", i.getBooleanExtra(Intent.EXTRA_ALLOW_MULTIPLE, false) || i.hasExtra("android.provider.extra.PICK_IMAGES_MAX"));
                return true;
            }
            // камеры нет: вместо съёмки — готовый снимок с компьютера
            case MediaStore.ACTION_IMAGE_CAPTURE: case MediaStore.ACTION_VIDEO_CAPTURE: {
                if (from == null || code < 0) return false;
                Ask k = new Ask(); k.to = from; k.who = who; k.code = code; k.shot = true; k.video = a.equals(MediaStore.ACTION_VIDEO_CAPTURE); k.out = i.getParcelableExtra(MediaStore.EXTRA_OUTPUT); int id = NEXT.getAndIncrement(); WAIT.put(id, k);
                Toasts.say(k.video ? "Камеры нет — выберите видео на компьютере" : "Камеры нет — выберите фото на компьютере"); ask(id, k.video ? "video/*" : "image/*", false); return true;
            }
            case Intent.ACTION_CREATE_DOCUMENT: {
                if (from == null || code < 0) return false;
                String n = i.getStringExtra(Intent.EXTRA_TITLE);
                Uri u = fresh(n == null ? "файл" : n);
                answer(from, who, code, new Intent().setData(u)); return true;
            }
            case Intent.ACTION_SEND: case Intent.ACTION_SEND_MULTIPLE: case Intent.ACTION_VIEW: {
                List<Uri> l = new ArrayList<>();
                if (a.equals(Intent.ACTION_VIEW)) { if (i.getData() != null) l.add(i.getData()); } else if (a.equals(Intent.ACTION_SEND)) { Uri u = i.getParcelableExtra(Intent.EXTRA_STREAM); if (u != null) l.add(u); } else { List<Uri> x = i.getParcelableArrayListExtra(Intent.EXTRA_STREAM); if (x != null) l.addAll(x); }
                l.removeIf(u -> !"content".equals(u.getScheme()) && !"file".equals(u.getScheme()));
                if (a.equals(Intent.ACTION_VIEW)) { if (l.isEmpty()) return false; new Thread(() -> { for (Uri u : l) give(u); }).start(); return true; }
                CharSequence t = i.getCharSequenceExtra(Intent.EXTRA_TEXT); if (l.isEmpty() && (t == null || t.length() == 0)) return false;
                Share.show(from, t, l); return true;
            }
            default: return false;
        }
    }
    private static void answer(Atm.Rec to, String who, int code, Intent data) {
        if (data != null) data.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_WRITE_URI_PERMISSION | Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION);
        Am.MAIN.post(() -> Atm.get().deliver(to, who, code, data == null ? 0 : -1, data));
    }
    static native void ask(int id, String types, boolean many);
    /** Файлы выбраны (зовёт движок). */
    static void picked(int id, String[] files) {
        Ask k = WAIT.remove(id); if (k == null) return;
        if (files.length == 0) { answer(k.to, k.who, k.code, null); return; }
        if (k.shot) { new Thread(() -> shot(k, uri(files[0]))).start(); return; }
        Intent d = new Intent().setData(uri(files[0]));
        ClipData c = null; for (String f : files) { ClipData.Item x = new ClipData.Item(uri(f)); if (c == null) c = new ClipData("", new String[] {type(f)}, x); else c.addItem(x); }
        d.setClipData(c); answer(k.to, k.who, k.code, d);
    }
    private static void shot(Ask k, Uri u) {
        ContentResolver r = ActivityThread.currentApplication().getContentResolver(); Intent d = new Intent();
        try {
            if (k.out != null) { try (InputStream in = r.openInputStream(u); OutputStream o = r.openOutputStream(k.out)) { byte[] b = new byte[65536]; int n; while ((n = in.read(b)) > 0) o.write(b, 0, n); } if (k.video) d.setData(k.out); }
            else if (k.video) d.setData(u);
            // без адреса камера возвращает маленькую картинку
            else try (InputStream in = r.openInputStream(u)) { android.graphics.Bitmap b = android.graphics.BitmapFactory.decodeStream(in); if (b == null) throw new IOException("не картинка"); float z = Math.min(1, 320f / Math.max(b.getWidth(), b.getHeight())); d.putExtra("data", android.graphics.Bitmap.createScaledBitmap(b, Math.max(1, (int) (b.getWidth() * z)), Math.max(1, (int) (b.getHeight() * z)), true)); }
        } catch (IOException | RuntimeException e) { Log.w("droid", "снимок не передан", e); Toasts.say("Не удалось передать снимок"); d = null; }
        answer(k.to, k.who, k.code, d);
    }
    static String name(Uri u) {
        ContentResolver r = ActivityThread.currentApplication().getContentResolver(); String n = null;
        try (Cursor c = r.query(u, null, null, null, null)) { if (c != null && c.moveToFirst()) { int k = c.getColumnIndex(OpenableColumns.DISPLAY_NAME); if (k >= 0) n = c.getString(k); } } catch (RuntimeException e) { /* имени нет — возьмём из адреса */ }
        if (n == null) n = u.getLastPathSegment() == null ? "файл" : new File(u.getLastPathSegment()).getName();
        return n;
    }
    /** Текст — файлом. BOM: без него старые программы Windows портят русский. */
    static void give(String name, String text) { try (OutputStream o = new FileOutputStream(path(fresh(name)))) { o.write(("\ufeff" + text).getBytes("UTF-8")); } catch (IOException e) { Log.w("droid", "файл не отдан", e); Toasts.say("Не удалось сохранить файл"); } }
    /** Отдать файл приложения наружу. */
    static void give(Uri u) {
        ContentResolver r = ActivityThread.currentApplication().getContentResolver(); String n = name(u);
        try (InputStream in = r.openInputStream(u); OutputStream o = new FileOutputStream(path(fresh(n)))) { byte[] b = new byte[65536]; int k; while ((k = in.read(b)) > 0) o.write(b, 0, k); } catch (IOException | RuntimeException e) { Toasts.say("Не удалось сохранить файл"); Log.w("droid", "файл не отдан", e); }
    }

    // ---- адреса ----
    private static Uri uri(String p) { return new Uri.Builder().scheme("content").authority(AUTH).path(p).build(); }
    private static File path(Uri u) throws FileNotFoundException {
        if (!AUTH.equals(u.getAuthority())) { File f = MEDIA.get(u.getLastPathSegment()); if (f == null) throw new FileNotFoundException(u.toString()); return f; }
        List<String> s = u.getPathSegments();
        if (s.size() != 3 || !s.get(0).equals("in") && !s.get(0).equals("out") || !s.get(1).matches("\\d+") || s.get(2).contains("/") || s.get(2).startsWith("..")) throw new FileNotFoundException(u.toString());
        return new File("/" + s.get(0) + "/" + s.get(1) + "/" + s.get(2));
    }
    private static Uri fresh(String name) { String n = new File(name.replace('\\', '/')).getName(); if (n.isEmpty() || n.startsWith("..")) n = "файл"; String d = "/out/" + NEXT.getAndIncrement(); new File(d).mkdirs(); return uri(d + "/" + n); }
    private static String type(String p) { int k = p.lastIndexOf('.'); String t = k < 0 ? null : android.webkit.MimeTypeMap.getSingleton().getMimeTypeFromExtension(p.substring(k + 1).toLowerCase(Locale.ROOT)); return t == null ? "application/octet-stream" : t; }
    private static final Map<String, File> MEDIA = Collections.synchronizedMap(new HashMap<>());

    // ---- поставщик ----
    @Override public boolean onCreate() { return true; }
    @Override public String getType(Uri u) { try { return type(path(u).getName()); } catch (FileNotFoundException e) { return null; } }
    @Override public Cursor query(Uri u, String[] cols, String w, String[] a, String order) {
        if (cols == null) cols = new String[] {OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE, "document_id", "mime_type", "last_modified", "flags"};
        MatrixCursor c = new MatrixCursor(cols); File f; try { f = path(u); } catch (FileNotFoundException e) { return c; }
        Object[] r = new Object[cols.length];
        for (int i = 0; i < r.length; i++) switch (cols[i]) { case "_display_name": case "title": r[i] = f.getName(); break; case "_size": r[i] = f.length(); break; case "document_id": case "_id": r[i] = u.getLastPathSegment(); break; case "mime_type": r[i] = type(f.getName()); break; case "last_modified": r[i] = f.lastModified(); break; case "date_modified": case "date_added": r[i] = f.lastModified() / 1000; break; case "flags": r[i] = 0; break; default: r[i] = null; }
        c.addRow(r); return c;
    }
    /** Сохранение через MediaStore («Загрузки», «Фото»). */
    @Override public Uri insert(Uri u, ContentValues v) {
        String n = v == null ? null : v.getAsString(MediaStore.MediaColumns.DISPLAY_NAME); String t = v == null ? null : v.getAsString("mime_type");
        if (n == null) n = "файл"; if (n.indexOf('.') < 0 && t != null) { String x = android.webkit.MimeTypeMap.getSingleton().getExtensionFromMimeType(t); if (x != null) n += "." + x; }
        try { Uri f = fresh(n); String id = String.valueOf(NEXT.getAndIncrement()); MEDIA.put(id, path(f)); return Uri.withAppendedPath(u, id); } catch (FileNotFoundException e) { return null; }
    }
    @Override public int update(Uri u, ContentValues v, String w, String[] a) { return 1; }
    @Override public int delete(Uri u, String w, String[] a) { try { return path(u).delete() ? 1 : 0; } catch (FileNotFoundException e) { return 0; } }
    @Override public ParcelFileDescriptor openFile(Uri u, String mode) throws FileNotFoundException {
        File f = path(u); boolean in = f.getPath().startsWith("/in/"); if (in && mode.contains("w")) throw new FileNotFoundException("только чтение: " + f.getName()); return ParcelFileDescriptor.open(f, in ? ParcelFileDescriptor.MODE_READ_ONLY : ParcelFileDescriptor.parseMode(mode));
    }
}
