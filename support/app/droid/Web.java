package droid;

import android.content.Context;
import android.content.Intent;
import android.graphics.Canvas;
import android.graphics.Rect;
import android.net.Uri;
import android.os.*;
import android.util.Base64;
import android.util.Log;
import android.view.*;
import android.webkit.*;
import java.io.*;
import java.lang.ref.WeakReference;
import java.lang.reflect.*;
import java.util.*;
import java.util.concurrent.*;
import org.json.*;

/**
 * `WebView` приложения. Саму страницу держит посредник снаружи песочницы (`src/web.rs`), здесь — всё, что видит приложение: загрузка,
 * ответы его `WebViewClient`, методы для страницы, ввод. Методы зовутся по именам через {@link Fake}: интерфейсы системы огромные.
 */
public final class Web {
    static native void send(String json);
    /** Просьба с ответом: ждём не дольше `ms`. */
    static native String ask(String json, int k, int ms);
    static native void draw(long canvas, int id, int w, int h);
    static native void drop(int id);
    /** Где файл приложения лежит на компьютере. */
    static native String real(String path);

    /** Слабые ссылки: приложения свои `WebView` часто просто бросают, и страницу за ними закрывает сборщик мусора. */
    private static final Map<Integer, WeakReference<Web>> ALL = new ConcurrentHashMap<>();
    private static Web service; private static boolean swept;
    private static Web get(int id) { WeakReference<Web> r = ALL.get(id); return r == null ? null : r.get(); }
    private static List<Web> live() { List<Web> l = new ArrayList<>(); for (WeakReference<Web> r : ALL.values()) { Web w = r.get(); if (w != null) l.add(w); } return l; }
    private static void gone(int id) { if (ALL.remove(id) == null) return; send("{\"e\":\"web\",\"id\":" + id + ",\"op\":\"close\"}"); drop(id); }
    private static int last, asked;
    private static Handler ui, bridge;
    private static final ExecutorService POOL = Executors.newCachedThreadPool(r -> { Thread t = new Thread(r, "web-request"); t.setDaemon(true); return t; });
    static synchronized int num() { return ++asked; }

    /** Подставить себя вместо отсутствующего пакета WebView. */
    static void install() { try { Field f = Class.forName("android.webkit.WebViewFactory").getDeclaredField("sProviderInstance"); f.setAccessible(true); f.set(null, Fake.face(Class.forName("android.webkit.WebViewFactoryProvider"), new WebKit())); } catch (ReflectiveOperationException e) { Log.w("droid", "WebView", e); } }
    static String agent() { return "Mozilla/5.0 (Linux; Android " + Build.VERSION.RELEASE + "; " + Build.MODEL + " Build/" + Build.ID + "; wv) AppleWebKit/537.36 (KHTML, like Gecko) Version/4.0 Chrome/138.0.0.0 Mobile Safari/537.36"; }

    final int id; final WebView view; final WebView.PrivateAccess up; final WebConf conf; private final float scale;
    private WebViewClient client; private WebChromeClient chrome; private DownloadListener loads; private WebView.FindListener finds; private WebViewRenderProcessClient proc;
    private final Map<String, Object> faces = new LinkedHashMap<>(); private final Map<Integer, ValueCallback<String>> js = new HashMap<>();
    private String url, title, wanted, main; private int progress = 100, at = -1, w, h, contentW, contentH, bg = -1, sx, sy; private JSONArray hist = new JSONArray(); private boolean mine, dead, none, every, typing, paused, stopped; private String field = "";
    /** Без вида — служебная страница: через неё идут cookie, когда ни одного `WebView` ещё нет. */
    Web(WebView v, WebView.PrivateAccess p) {
        synchronized (Web.class) { id = ++last; if (ui == null) { ui = new Handler(Looper.getMainLooper()); HandlerThread t = new HandlerThread("JavaBridge"); t.start(); bridge = new Handler(t.getLooper()); } }
        view = v; up = p; conf = new WebConf(this); conf.allowFileAccess = v == null || v.getContext().getApplicationInfo().targetSdkVersion < 30; android.util.DisplayMetrics m = (v == null ? android.app.ActivityThread.currentApplication() : v.getContext()).getResources().getDisplayMetrics(); scale = m.density; w = v == null ? 16 : m.widthPixels; h = v == null ? 16 : m.heightPixels; ALL.put(id, new WeakReference<>(this)); int n = id; sun.misc.Cleaner.create(this, () -> gone(n));
        op("open", "w", w, "h", h, "scale", scale, "ua", conf.getUserAgentString());
    }
    private String line(String op, Object... a) { try { JSONObject o = new JSONObject(); o.put("id", id).put("op", op); for (int i = 0; i < a.length; i += 2) o.put((String) a[i], a[i + 1] == null ? JSONObject.NULL : a[i + 1]); return "{\"e\":\"web\"," + o.toString().substring(1); } catch (JSONException e) { throw new RuntimeException(e); } }
    void op(String op, Object... a) { if (!dead) send(line(op, a)); }
    Object askFor(String op, Object... a) { int k = num(); Object[] b = Arrays.copyOf(a, a.length + 2); b[a.length] = "k"; b[a.length + 1] = k; String r = ask(line(op, b), k, 4000); try { return r == null ? null : new JSONTokener(r).nextValue(); } catch (JSONException e) { return null; } }
    static synchronized Web any() { for (Web w : live()) if (!w.none && !w.dead) return w; return service = new Web(null, null); }

    // ---- что пришло от страницы (главный поток) ----
    static void come(int id, String s) { Web w = get(id); if (w == null) return; try { w.on(new JSONObject(s)); } catch (JSONException e) { Log.w("droid", "страница", e); } }
    static void frame(int id) { Web w = get(id); if (w != null && w.view != null) w.view.invalidate(); }
    private void reply(int k, Object... a) { Object[] b = Arrays.copyOf(a, a.length + 2); b[a.length] = "k"; b[a.length + 1] = k; op("reply", b); }
    private void on(JSONObject o) throws JSONException {
        String ev = o.getString("ev"), u = o.optString("url"); int k = o.optInt("k");
        if (ev.equals("none")) { none = true; if (view != null) view.invalidate(); if (wanted != null && client != null) client.onPageFinished(view, wanted); return; }
        if (ev.equals("js")) { ValueCallback<String> c = js.remove(k); if (c != null) c.onReceiveValue(o.optString("v", "null")); return; }
        if (view == null) return;
        switch (ev) {
            case "progress": progress(o.getInt("p")); break;
            case "start": if (skip(u)) break; url = u; progress(30); if (client != null) client.onPageStarted(view, u, null); if (client != null) client.onPageCommitVisible(view, u); break;
            case "url": if (skip(u)) break; url = u; if (client != null) client.doUpdateVisitedHistory(view, u, false); break;
            case "title": title = o.getString("title"); if (chrome != null) chrome.onReceivedTitle(view, title); break;
            case "info": hist = o.getJSONArray("list"); at = o.getInt("at"); break;
            case "done": done(o, u); break;
            case "page": page(o.getJSONObject("v")); break;
            case "fetch": fetch(o, k, u); break;
            case "alien": { Req r = new Req(u, "GET", new HashMap<>(), true, false); if (client == null) out(u); else if (!over(r) && u.equals(wanted)) client.onReceivedError(view, r, new Err(WebViewClient.ERROR_UNSUPPORTED_SCHEME, "net::ERR_UNKNOWN_URL_SCHEME")); break; }
            case "call": { String a = o.getString("a"); bridge.post(() -> call(k, a)); break; }
            case "dialog": dialog(k, o.getInt("kind"), o.getString("text"), o.optString("def"), u); break;
            case "perm": perm(k, o.getInt("kind"), u); break;
            case "popup": popup(u, o.optBoolean("user")); break;
            case "files": files(o.getInt("node"), o.optBoolean("many"), o.optString("accept"), o.optBoolean("capture")); break;
            case "bye": if (chrome != null) chrome.onCloseWindow(view); break;
            case "gone": Log.w("droid", "страница упала, открываем заново"); reload(); break;
            case "load": if (loads != null) loads.onDownloadStart(u, conf.getUserAgentString(), o.optString("disp"), o.optString("mime"), o.optLong("size")); else if (u.startsWith("http")) out(u); break;
            case "auth": if (client == null) { reply(k, "ok", false); break; } client.onReceivedHttpAuthRequest(view, new HttpAuthHandler() { @Override public void proceed(String n, String p) { reply(k, "ok", true, "user", n, "pass", p); } @Override public void cancel() { reply(k, "ok", false); } @Override public boolean useHttpAuthUsernamePassword() { return true; } }, Uri.parse(u).getHost(), realm(o.optString("ask"))); break;
            case "cert": cert(k, u, o.getInt("why"), o.getJSONArray("chain")); break;
        }
    }
    private static String realm(String s) { java.util.regex.Matcher m = java.util.regex.Pattern.compile("realm=\"([^\"]*)").matcher(s); return m.find() ? m.group(1) : ""; }
    /** Служебные пустые страницы движка приложению не показываем. */
    private boolean skip(String u) { return u.isEmpty() || u.equals("about:blank") && wanted != null && !wanted.startsWith("about:blank"); }
    private void progress(int p) { if (p == progress) return; progress = p; if (chrome != null) chrome.onProgressChanged(view, p); }
    private void done(JSONObject o, String u) throws JSONException {
        int why = o.getInt("why"), http = o.getInt("http"); boolean ok = o.getBoolean("ok"); String a = o.optString("asked"); if (!ok && http < 400) {
            if (why == 14 || stopped) { stopped = false; progress(100); return; } // отменили: приложение забрало переход себе или началась другая загрузка
            if (client != null) { Req r = new Req(a.isEmpty() ? u : a, "GET", new HashMap<>(), true, false); int c = why == 13 ? WebViewClient.ERROR_HOST_LOOKUP : why == 7 ? WebViewClient.ERROR_TIMEOUT : why >= 1 && why <= 5 ? WebViewClient.ERROR_FAILED_SSL_HANDSHAKE : why == 0 ? WebViewClient.ERROR_UNKNOWN : WebViewClient.ERROR_CONNECT; client.onReceivedError(view, r, new Err(c, c == WebViewClient.ERROR_HOST_LOOKUP ? "net::ERR_NAME_NOT_RESOLVED" : c == WebViewClient.ERROR_TIMEOUT ? "net::ERR_TIMED_OUT" : "net::ERR_CONNECTION_FAILED")); }
            u = a.isEmpty() ? u : a;
        } else if (http >= 400 && client != null) client.onReceivedHttpError(view, new Req(u, "GET", new HashMap<>(), true, false), new WebResourceResponse("text/html", "utf-8", http, "Error", new HashMap<>(), new ByteArrayInputStream(new byte[0])));
        if (u.equals("about:blank") && skip(u)) u = wanted; if (ok) url = u; progress(100); if (client != null) client.onPageFinished(view, u);
    }
    private void page(JSONObject v) {
        if (v.has("f")) { boolean f = v.optBoolean("f"); field = v.optString("t"); if (f != typing) { typing = f; android.view.inputmethod.InputMethodManager m = view.getContext().getSystemService(android.view.inputmethod.InputMethodManager.class); if (f && !view.hasFocus()) view.requestFocus(); m.restartInput(view); if (f) m.showSoftInput(view, 0); } return; }
        int x = (int) Math.round(v.optDouble("x") * scale), y = (int) Math.round(v.optDouble("y") * scale), ch = (int) Math.round(v.optDouble("h") * scale); contentW = (int) Math.round(v.optDouble("w") * scale);
        if (ch != contentH) { contentH = ch; ViewGroup.LayoutParams p = view.getLayoutParams(); if (p != null && p.height == ViewGroup.LayoutParams.WRAP_CONTENT) view.requestLayout(); }
        if (x != sx || y != sy) { int ox = sx, oy = sy; sx = x; sy = y; up.setScrollXRaw(x); up.setScrollYRaw(y); up.onScrollChanged(x, y, ox, oy); view.invalidate(); }
    }
    private boolean over(Req r) { try { return client.shouldOverrideUrlLoading(view, r); } catch (android.content.ActivityNotFoundException e) { return true; } }
    private void fetch(JSONObject o, int k, String u) throws JSONException {
        boolean doc = o.getBoolean("doc"), own = o.optBoolean("own"), again = o.optBoolean("again"); String m = o.optString("method", "GET"), fr = o.optString("frame"); Map<String, String> hd = new HashMap<>(); JSONObject j = o.optJSONObject("headers"); if (j != null) for (Iterator<String> i = j.keys(); i.hasNext(); ) { String n = i.next(); hd.put(n, j.optString(n)); }
        if (doc && main == null) main = fr; boolean top = doc && fr.equals(main); Req r = new Req(u, m, hd, top, again);
        stopped &= !top; if (top && m.equals("GET") && !own) { if (client == null) { if (!mine) { stopped = true; reply(k, "do", "fail"); out(u); return; } } else if (over(r)) { stopped = true; reply(k, "do", "fail"); return; } }
        if (top) mine = own || again && mine;
        if (client == null || !every) { reply(k, "do", "go"); return; } WebViewClient c = client;
        POOL.execute(() -> { WebResourceResponse a = null; try { a = c.shouldInterceptRequest(view, r); } catch (RuntimeException e) { Log.w("droid", "shouldInterceptRequest", e); } give(k, a); });
    }
    private void give(int k, WebResourceResponse a) {
        if (a == null) { reply(k, "do", "go"); return; }
        try {
            ByteArrayOutputStream b = new ByteArrayOutputStream(); InputStream s = a.getData(); if (s != null) try (InputStream i = s) { byte[] z = new byte[1 << 15]; for (int n; (n = i.read(z)) > 0; ) b.write(z, 0, n); } int code = a.getStatusCode(); if (s == null && code == 0) code = 404;
            JSONObject hd = new JSONObject(); if (a.getResponseHeaders() != null) for (Map.Entry<String, String> e : a.getResponseHeaders().entrySet()) if (e.getKey() != null) hd.put(e.getKey(), e.getValue()); if (a.getMimeType() != null) { for (Iterator<String> i = hd.keys(); i.hasNext(); ) if (i.next().equalsIgnoreCase("content-type")) i.remove(); hd.put("Content-Type", a.getMimeType() + (a.getEncoding() == null ? "" : "; charset=" + a.getEncoding())); }
            reply(k, "do", "give", "code", code == 0 ? 200 : code, "headers", hd, "body", Base64.encodeToString(b.toByteArray(), Base64.NO_WRAP));
        } catch (IOException | JSONException e) { reply(k, "do", "fail"); }
    }
    private void out(String u) { try { Context c = view.getContext(); Intent i = u.startsWith("intent:") ? Intent.parseUri(u, Intent.URI_INTENT_SCHEME) : new Intent(Intent.ACTION_VIEW, Uri.parse(u)); i.addCategory(Intent.CATEGORY_BROWSABLE).setComponent(null); i.setSelector(null); i.setClipData(null); i.setFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        // страница открывает ссылки, а не файлы и данные самого приложения
        String m = String.valueOf(i.getScheme()).toLowerCase(Locale.ROOT); if (i.getData() == null || !Intent.ACTION_VIEW.equals(i.getAction()) || Arrays.asList("content", "file", "android.resource", "data", "javascript", "about", "blob").contains(m)) { Log.w("droid", "ссылка со страницы не открыта"); return; }
        Atm.PAGE.set(true); try { c.startActivity(i); } finally { Atm.PAGE.remove(); } } catch (java.net.URISyntaxException | RuntimeException e) { Log.w("droid", "ссылка со страницы не открылась"); } }
    private void popup(String u, boolean user) {
        if (!conf.supportMultipleWindows() || chrome == null) { op("url", "url", u, "own", false); return; }
        WebView.WebViewTransport t = view.new WebViewTransport(); Message m = new Handler(Looper.getMainLooper(), x -> { WebView n = t.getWebView(); if (n != null) { Web to = of(n); if (to != null) { to.mine = false; to.op("url", "url", u, "own", false); } } return true; }).obtainMessage(1, t); if (!chrome.onCreateWindow(view, false, user, m)) Log.v("droid", "новое окно не нужно");
    }
    // ---- «прикрепить файл» на странице ----
    /** Выбирает файл приложение (как на телефоне), а странице посредник отдаёт копию. Не ответили — страница остаётся без файла. */
    private void files(int node, boolean many, String accept, boolean capture) {
        if (chrome == null || view == null) return; List<String> t = new ArrayList<>(); for (String x : accept.split(",")) if (!x.trim().isEmpty()) t.add(x.trim()); String[] types = t.isEmpty() ? new String[] {""} : t.toArray(new String[0]);
        boolean[] once = {false};
        chrome.onShowFileChooser(view, u -> { if (once[0]) return; once[0] = true; if (u != null && u.length > 0) POOL.execute(() -> give(node, u)); }, new WebChromeClient.FileChooserParams() {
            @Override public int getMode() { return many ? MODE_OPEN_MULTIPLE : MODE_OPEN; }
            @Override public String[] getAcceptTypes() { return types; }
            @Override public boolean isCaptureEnabled() { return capture; }
            @Override public CharSequence getTitle() { return null; }
            @Override public String getFilenameHint() { return null; }
            @Override public Intent createIntent() {
                List<String> m = new ArrayList<>(); for (String x : types) { String y = x.startsWith(".") ? MimeTypeMap.getSingleton().getMimeTypeFromExtension(x.substring(1).toLowerCase(Locale.ROOT)) : x; if (y != null && y.indexOf('/') > 0 && !m.contains(y)) m.add(y); }
                Intent i = new Intent(Intent.ACTION_GET_CONTENT).addCategory(Intent.CATEGORY_OPENABLE).setType(m.size() == 1 ? m.get(0) : "*/*"); if (m.size() > 1) i.putExtra(Intent.EXTRA_MIME_TYPES, m.toArray(new String[0])); if (many) i.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true); return i;
            }
        });
    }
    private void give(int node, Uri[] list) {
        Context c = view.getContext(); JSONArray out = new JSONArray(); int n = 0; synchronized (Web.class) { if (!swept) { swept = true; android.os.FileUtils.deleteContents(new File(c.getCacheDir(), "page-files")); } } // копии прошлого запуска
        for (Uri u : list) {
            String name = null; try (android.database.Cursor q = "content".equals(u.getScheme()) ? c.getContentResolver().query(u, new String[] {android.provider.OpenableColumns.DISPLAY_NAME}, null, null, null) : null) { if (q != null && q.moveToFirst()) name = q.getString(0); } catch (RuntimeException e) { Log.w("droid", "имя файла", e); }
            if (name == null) name = u.getLastPathSegment(); name = name == null ? "файл" : name.substring(name.lastIndexOf('/') + 1); if (name.isEmpty() || name.startsWith(".")) name = "файл" + name;
            File d = new File(c.getCacheDir(), "page-files/" + System.nanoTime() + "-" + n++), f = new File(d, name);
            try (InputStream in = c.getContentResolver().openInputStream(u)) { d.mkdirs(); try (OutputStream o = new FileOutputStream(f)) { android.os.FileUtils.copy(in, o); } out.put(real(f.getPath())); } catch (IOException | RuntimeException e) { Log.w("droid", "файл для страницы", e); }
        }
        if (out.length() > 0) op("files", "node", node, "paths", out);
    }
    static Web of(WebView v) { for (Web w : live()) if (w.view == v) return w; return null; }

    // ---- диалоги, разрешения, сертификаты ----
    private void dialog(int k, int kind, String text, String def, String u) {
        boolean[] did = {false}; JsPromptResult r = new JsPromptResult(x -> { if (did[0]) return; did[0] = true; if (kind == 2 && x.getResult()) reply(k, "ok", true, "text", String.valueOf(((JsPromptResult) x).getStringResult())); else reply(k, "ok", x.getResult()); });
        boolean own = chrome != null && (kind == 0 ? chrome.onJsAlert(view, u, text, r) : kind == 1 ? chrome.onJsConfirm(view, u, text, r) : kind == 2 ? chrome.onJsPrompt(view, u, text, def, r) : chrome.onJsBeforeUnload(view, u, text, r)); if (own) return; if (kind == 3) { r.confirm(); return; }
        try {
            android.app.AlertDialog.Builder b = new android.app.AlertDialog.Builder(view.getContext()).setMessage(text).setOnCancelListener(d -> r.cancel()); android.widget.EditText e = new android.widget.EditText(view.getContext()); if (kind == 2) { e.setText(def); b.setView(e); }
            b.setPositiveButton(android.R.string.ok, (d, i) -> { if (kind == 2) r.confirm(e.getText().toString()); else r.confirm(); }); if (kind != 0) b.setNegativeButton(android.R.string.cancel, (d, i) -> r.cancel()); b.show();
        } catch (WindowManager.BadTokenException e) { r.cancel(); }
    }
    private void perm(int k, int kind, String u) {
        if (kind == 3) { if (chrome == null) { reply(k, "ok", false); return; } String o = origin(u); chrome.onGeolocationPermissionsShowPrompt(o, (x, yes, keep) -> reply(k, "ok", yes)); return; }
        String[] what = kind == 2 ? new String[] {PermissionRequest.RESOURCE_VIDEO_CAPTURE} : kind == 1 ? new String[] {PermissionRequest.RESOURCE_AUDIO_CAPTURE} : null; if (what == null || chrome == null) { reply(k, "ok", false); return; }
        chrome.onPermissionRequest(new PermissionRequest() { @Override public Uri getOrigin() { return Uri.parse(origin(u)); } @Override public String[] getResources() { return what; } @Override public void grant(String[] r) { reply(k, "ok", r != null && Arrays.asList(r).contains(what[0])); } @Override public void deny() { reply(k, "ok", false); } });
    }
    private static String origin(String u) { Uri x = Uri.parse(u); return x.getScheme() + "://" + x.getHost() + (x.getPort() > 0 ? ":" + x.getPort() : "") + "/"; }
    /** Edge сертификату не верит. Верит ли приложение (свои корни издателя — в его `network_security_config`), решает система Android. */
    private void cert(int k, String u, int why, JSONArray chain) {
        POOL.execute(() -> {
            java.security.cert.X509Certificate[] c = new java.security.cert.X509Certificate[chain.length()]; String host = Uri.parse(u).getHost(); boolean ok = false;
            try {
                java.security.cert.CertificateFactory f = java.security.cert.CertificateFactory.getInstance("X.509"); for (int i = 0; i < c.length; i++) c[i] = (java.security.cert.X509Certificate) f.generateCertificate(new ByteArrayInputStream(chain.getString(i).getBytes("US-ASCII")));
                if (why == 5) { javax.net.ssl.TrustManagerFactory t = javax.net.ssl.TrustManagerFactory.getInstance("PKIX"); t.init((java.security.KeyStore) null); new android.net.http.X509TrustManagerExtensions((javax.net.ssl.X509TrustManager) t.getTrustManagers()[0]).checkServerTrusted(c, c[0].getPublicKey().getAlgorithm().equals("EC") ? "ECDHE_ECDSA" : "ECDHE_RSA", host); ok = named(c[0], host); }
            } catch (Exception e) { Log.w("droid", "сертификат страницы " + host + ": " + e.getMessage()); }
            boolean yes = ok; ui.post(() -> {
                if (yes || client == null) { reply(k, "ok", yes); return; } int t = why == 1 ? android.net.http.SslError.SSL_IDMISMATCH : why == 2 ? android.net.http.SslError.SSL_EXPIRED : why == 5 ? android.net.http.SslError.SSL_UNTRUSTED : android.net.http.SslError.SSL_INVALID;
                if (c.length == 0 || c[0] == null) { reply(k, "ok", false); return; } client.onReceivedSslError(view, new SslErrorHandler() { @Override public void proceed() { reply(k, "ok", true); } @Override public void cancel() { reply(k, "ok", false); } }, new android.net.http.SslError(t, c[0], u));
            });
        });
    }
    static boolean named(java.security.cert.X509Certificate c, String host) throws java.security.cert.CertificateException {
        Collection<List<?>> l = c.getSubjectAlternativeNames(); if (l == null || host == null) return false; host = host.toLowerCase(Locale.ROOT);
        for (List<?> n : l) if (Integer.valueOf(2).equals(n.get(0))) { String s = String.valueOf(n.get(1)).toLowerCase(Locale.ROOT); if (s.equals(host) || s.startsWith("*.") && host.indexOf('.') > 0 && host.substring(host.indexOf('.')).equals(s.substring(1)) && s.indexOf('.', 2) > 0) return true; } return false;
    }

    // ---- методы приложения для страницы ----
    public void addJavascriptInterface(Object o, String n) { synchronized (faces) { faces.put(n, o); } script(); }
    public void removeJavascriptInterface(String n) { synchronized (faces) { faces.remove(n); } script(); }
    private void script() {
        StringBuilder b = new StringBuilder(); synchronized (faces) { for (Map.Entry<String, Object> e : faces.entrySet()) { Set<String> m = new TreeSet<>(); for (Method x : e.getValue().getClass().getMethods()) if (x.isAnnotationPresent(JavascriptInterface.class)) m.add(x.getName()); b.append("{const o={};for(const m of ").append(new JSONArray(m)).append(")o[m]=(...a)=>{const r=ask(").append(JSONObject.quote(e.getKey())).append(",m,a);return r};window[").append(JSONObject.quote(e.getKey())).append("]=o}\n"); } }
        op("iface", "code", b.length() == 0 ? "" : "const pr=window.prompt.bind(window);const ask=(n,m,a)=>{const s=pr('\\u0001droid',JSON.stringify([n,m,a.map(x=>x===undefined?null:x)]));if(s===null)return;const r=JSON.parse(s);if('e' in r)throw new Error(r.e);return r.v};\n" + b);
    }
    private void call(int k, String s) {
        String r; try {
            JSONArray a = new JSONArray(s), v = a.getJSONArray(2); Object o; synchronized (faces) { o = faces.get(a.getString(0)); } if (o == null) throw new NoSuchMethodException(); Method m = null; for (Method x : o.getClass().getMethods()) if (x.getName().equals(a.getString(1)) && x.isAnnotationPresent(JavascriptInterface.class) && (m == null || x.getParameterCount() == v.length())) m = x; if (m == null || m.getParameterCount() != v.length()) throw new NoSuchMethodException("Method not found");
            Object[] p = new Object[v.length()]; for (int i = 0; i < p.length; i++) p[i] = arg(v.opt(i), m.getParameterTypes()[i]); m.setAccessible(true); Object x = m.invoke(o, p); JSONObject j = new JSONObject(); if (x == null) { if (m.getReturnType() != void.class) j.put("v", JSONObject.NULL); } else j.put("v", x instanceof Number || x instanceof Boolean ? x : String.valueOf(x)); r = j.toString();
        } catch (InvocationTargetException e) { Log.w("droid", "метод для страницы", e.getCause()); r = "{\"e\":\"Java exception was raised during method invocation\"}"; } catch (JSONException | ReflectiveOperationException e) { r = "{\"e\":\"Method not found\"}"; }
        reply(k, "ok", true, "text", r);
    }
    private static Object arg(Object v, Class<?> t) throws JSONException {
        boolean z = v == null || v == JSONObject.NULL; Number n = v instanceof Number ? (Number) v : 0;
        if (t == String.class) return z ? null : v instanceof Double && (Double) v == Math.rint((Double) v) && Math.abs((Double) v) < 1e15 ? String.valueOf(((Double) v).longValue()) : v.toString(); if (t == boolean.class) return v instanceof Boolean && (Boolean) v; if (t == int.class) return n.intValue(); if (t == long.class) return n.longValue(); if (t == float.class) return n.floatValue(); if (t == double.class) return n.doubleValue(); if (t == short.class) return n.shortValue(); if (t == byte.class) return n.byteValue(); if (t == char.class) return (char) n.intValue();
        if (t.isArray() && v instanceof JSONArray) { JSONArray a = (JSONArray) v; Object r = Array.newInstance(t.getComponentType(), a.length()); for (int i = 0; i < a.length(); i++) Array.set(r, i, arg(a.opt(i), t.getComponentType())); return r; } return null;
    }

    // ---- `WebViewProvider` ----
    public void init(Map<String, Object> f, boolean priv) { view.setFocusable(true); view.setFocusableInTouchMode(true); view.setWillNotDraw(false); view.setClickable(true); }
    void agent(String s) { op("ua", "ua", s); }
    public WebSettings getSettings() { return conf; }
    public void setWebViewClient(WebViewClient c) { client = c; boolean e = false; if (c != null) for (Class<?> x = c.getClass(); x != WebViewClient.class && x != null && !e; x = x.getSuperclass()) for (Method m : x.getDeclaredMethods()) if (m.getName().equals("shouldInterceptRequest")) e = true; if (e != every) { every = e; op("every", "on", e); } }
    public WebViewClient getWebViewClient() { return client == null ? new WebViewClient() : client; }
    public void setWebChromeClient(WebChromeClient c) { chrome = c; }
    public WebChromeClient getWebChromeClient() { return chrome; }
    public void setDownloadListener(DownloadListener l) { loads = l; }
    public void setFindListener(WebView.FindListener l) { finds = l; }
    public void setWebViewRenderProcessClient(Executor e, WebViewRenderProcessClient c) { proc = c; }
    public WebViewRenderProcessClient getWebViewRenderProcessClient() { return proc; }
    public void loadUrl(String u) { loadUrl(u, null); }
    public void loadUrl(String u, Map<String, String> hd) {
        if (u == null) return; if (u.regionMatches(true, 0, "javascript:", 0, 11)) { op("js", "code", Uri.decode(u.substring(11)), "k", null); return; } mine = true; wanted = u; progress(0);
        if (u.startsWith("file:///android_asset/") || u.startsWith("file:///android_res/") || u.startsWith("file:")) { local(u); return; } if (u.startsWith("data:")) { int c = u.indexOf(','); if (c > 0) { String t = u.substring(c + 1); op("html", "data", u.substring(0, c).contains("base64") ? new String(Base64.decode(Uri.decode(t), 0)) : Uri.decode(t), "base", ""); } return; }
        if (!u.contains(":")) u = "http://" + u; op("url", "url", u, "headers", hd == null ? new JSONObject() : new JSONObject(hd));
    }
    /** Страница из самого приложения: файлы рядом с ней (картинки, стили) вкладываем в неё. */
    private void local(String u) { try (InputStream s = open(u)) { op("html", "data", inline(text(s), u.substring(0, u.lastIndexOf('/') + 1)), "base", ""); } catch (IOException e) { if (client != null) client.onReceivedError(view, new Req(u, "GET", new HashMap<>(), true, false), new Err(WebViewClient.ERROR_FILE_NOT_FOUND, "net::ERR_FILE_NOT_FOUND")); } }
    private InputStream open(String u) throws IOException { Uri x = Uri.parse(u.split("[?#]")[0]); String p = x.getPath(); if (p.startsWith("/android_asset/")) return view.getContext().getAssets().open(p.substring(15)); if (!conf.getAllowFileAccess()) throw new IOException(); return new FileInputStream(p); }
    /** Файл, на который ссылается страница: только из ресурсов приложения или из папки самой страницы. */
    private InputStream near(String u, String base) throws IOException {
        String x = u.startsWith("file:") ? u : base + u, p = new File(Uri.parse(x.split("[?#]")[0]).getPath()).toPath().normalize().toString(); if (p.startsWith("/android_asset/")) return view.getContext().getAssets().open(p.substring(15));
        if (base.startsWith("file:///android_") || !conf.getAllowFileAccess()) throw new IOException(); String d = new File(Uri.parse(base).getPath()).getCanonicalPath(), f = new File(p).getCanonicalPath(); if (!f.startsWith(d + "/") && !conf.getAllowFileAccessFromFileURLs()) throw new IOException();
        // вклеенное скрипт страницы прочитает: без разрешения приложения — только то, что и так видно на экране, а не данные
        String t = String.valueOf(mime(p)); if (!conf.getAllowFileAccessFromFileURLs() && !t.startsWith("image/") && !t.startsWith("font/") && !t.equals("text/css") && !t.endsWith("javascript")) throw new IOException(); return new FileInputStream(f);
    }
    private static String mime(String u) { String x = MimeTypeMap.getSingleton().getMimeTypeFromExtension(MimeTypeMap.getFileExtensionFromUrl(u)); return x == null && u.endsWith(".js") ? "text/javascript" : x; }
    private static String text(InputStream s) throws IOException { ByteArrayOutputStream b = new ByteArrayOutputStream(); byte[] z = new byte[1 << 15]; for (int n; (n = s.read(z)) > 0; ) b.write(z, 0, n); return b.toString("UTF-8"); }
    private String inline(String t, String base) {
        java.util.regex.Matcher m = java.util.regex.Pattern.compile("(?i)\\b(src|href)=(\"|')((?!https?:|data:|#|javascript:|mailto:|tel:|//)[^\"']+)\\2").matcher(t); StringBuffer b = new StringBuffer();
        while (m.find()) { String u = m.group(3), r = m.group(); try (InputStream s = near(u, base)) { ByteArrayOutputStream o = new ByteArrayOutputStream(); byte[] z = new byte[1 << 15]; for (int n; (n = s.read(z)) > 0; ) o.write(z, 0, n); String x = mime(u); if (!"text/html".equals(x)) r = m.group(1) + "=\"data:" + (x == null ? "application/octet-stream" : x) + ";base64," + Base64.encodeToString(o.toByteArray(), Base64.NO_WRAP) + "\""; } catch (IOException e) { /* нет файла — как есть */ } m.appendReplacement(b, java.util.regex.Matcher.quoteReplacement(r)); } return m.appendTail(b).toString();
    }
    public void postUrl(String u, byte[] b) { mine = true; wanted = u; op("post", "url", u, "body", Base64.encodeToString(b == null ? new byte[0] : b, Base64.NO_WRAP), "headers", new JSONObject(Collections.singletonMap("Content-Type", "application/x-www-form-urlencoded"))); }
    public void loadData(String d, String m, String e) { loadDataWithBaseURL(null, "base64".equals(e) ? new String(Base64.decode(d, 0)) : d.indexOf('%') >= 0 ? Uri.decode(d) : d, m, e, null); }
    public void loadDataWithBaseURL(String b, String d, String m, String e, String hu) { mine = true; wanted = b == null || b.isEmpty() ? "about:blank" : b; if (d == null) d = ""; if (m != null && m.startsWith("text/plain")) d = "<pre style='white-space:pre-wrap'>" + d.replace("&", "&amp;").replace("<", "&lt;") + "</pre>"; if (b != null && b.startsWith("file:")) d = inline(d, b.substring(0, b.lastIndexOf('/') + 1)); op("html", "data", d, "base", b == null ? "" : b); }
    public void evaluateJavaScript(String s, ValueCallback<String> c) { if (none || dead) { if (c != null) ui.post(() -> c.onReceiveValue("null")); return; } if (c == null) { op("js", "code", s, "k", null); return; } int k = num(); js.put(k, c); op("js", "code", s, "k", k); }
    public void reload() { mine = true; op("reload"); }
    public void stopLoading() { op("stop"); }
    public String getUrl() { return url == null ? wanted : url; }
    public String getOriginalUrl() { return wanted == null ? url : wanted; }
    public String getTitle() { return title == null || title.isEmpty() ? url : title; }
    public int getProgress() { return progress; }
    public float getScale() { return scale; }
    public int getContentHeight() { return (int) (contentH / scale); }
    public int getContentWidth() { return (int) (contentW / scale); }
    private boolean can(int n) { return at >= 0 && at + n >= 0 && at + n < hist.length() && !(n < 0 && "about:blank".equals(hist.optJSONArray(at + n).optString(0)) && at + n == 0); }
    public boolean canGoBack() { return can(-1); } public boolean canGoForward() { return can(1); } public boolean canGoBackOrForward(int n) { return can(n); }
    public void goBack() { goBackOrForward(-1); } public void goForward() { goBackOrForward(1); }
    public void goBackOrForward(int n) { if (can(n)) { mine = true; op("back", "entry", hist.optJSONArray(at + n).optInt(2)); } }
    public void clearHistory() { op("clear"); JSONArray n = new JSONArray(); if (at >= 0) n.put(hist.opt(at)); hist = n; at = n.length() - 1; }
    public WebBackForwardList copyBackForwardList() { return new Hist(hist, at); }
    public WebBackForwardList saveState(Bundle b) { if (getUrl() != null) b.putString("droid.url", getUrl()); return copyBackForwardList(); }
    public WebBackForwardList restoreState(Bundle b) { String u = b.getString("droid.url"); if (u != null) loadUrl(u); return copyBackForwardList(); }
    public void clearCache(boolean disk) { op("cache"); }
    public void onPause() { paused = true; show(); } public void onResume() { paused = false; show(); }
    public boolean isPaused() { return paused; }
    public WebView.HitTestResult getHitTestResult() { return new WebView.HitTestResult(); }
    public void insertVisualStateCallback(long n, WebView.VisualStateCallback c) { view.postDelayed(() -> c.onComplete(n), 60); }
    public void documentHasImages(Message m) { m.arg1 = 1; m.sendToTarget(); }
    public void postMessageToMainFrame(WebMessage m, Uri to) { op("js", "code", "window.postMessage(" + JSONObject.quote(m.getData()) + "," + JSONObject.quote(to == null || to.toString().isEmpty() ? "*" : to.toString()) + ")", "k", null); }
    public WebMessagePort[] createWebMessageChannel() { throw new UnsupportedOperationException("каналы сообщений не поддерживаются"); }
    public boolean pageDown(boolean end) { op("js", "code", end ? "scrollTo(0,document.scrollingElement.scrollHeight)" : "scrollBy(0,innerHeight*.9)", "k", null); return true; }
    public boolean pageUp(boolean top) { op("js", "code", top ? "scrollTo(0,0)" : "scrollBy(0,-innerHeight*.9)", "k", null); return true; }
    public void flingScroll(int x, int y) {}
    public void findAllAsync(String s) { if (finds != null) finds.onFindResultReceived(0, 0, true); }
    public Object getViewDelegate() { return Fake.face(WebViewProvider.ViewDelegate.class, this); }
    public Object getScrollDelegate() { return Fake.face(WebViewProvider.ScrollDelegate.class, this); }
    public void destroy() { op("close"); dead = true; ALL.remove(id); drop(id); }

    // ---- вид ----
    private void show() { if (view != null) op("show", "on", !paused && view.isAttachedToWindow() && view.getWindowVisibility() == View.VISIBLE && view.isShown()); }
    public void onDraw(Canvas c) {
        int x = view.getScrollX(), y = view.getScrollY(); c.save(); c.translate(x, y);
        if (none) { c.drawColor(0xffffffff); android.text.TextPaint p = new android.text.TextPaint(1); p.setTextSize(15 * scale); p.setColor(0xff555555); int m = (int) (24 * scale); new android.text.StaticLayout("Страницы здесь не открываются: нет компонента Microsoft Edge WebView2.\n\nНажмите, чтобы открыть в браузере.", p, Math.max(10, view.getWidth() - 2 * m), android.text.Layout.Alignment.ALIGN_CENTER, 1.2f, 0, false).draw(shift(c, m, view.getHeight() / 3f)); c.restore(); return; }
        if (bg >>> 24 != 0) { android.graphics.Paint p = new android.graphics.Paint(); p.setColor(bg); c.drawRect(0, 0, view.getWidth(), view.getHeight(), p); }
        if (c.isHardwareAccelerated()) draw(c.getNativeCanvasWrapper(), id, view.getWidth(), view.getHeight()); else draw(c.getNativeCanvasWrapper(), id, view.getWidth(), view.getHeight()); c.restore();
    }
    private static Canvas shift(Canvas c, float x, float y) { c.translate(x, y); return c; }
    public void onMeasure(int ws, int hs) { int hm = View.MeasureSpec.getMode(hs), hz = View.MeasureSpec.getSize(hs), wz = View.MeasureSpec.getMode(ws) == View.MeasureSpec.UNSPECIFIED ? Math.max(contentW, 1) : View.MeasureSpec.getSize(ws); up.setMeasuredDimension(wz, hm == View.MeasureSpec.EXACTLY ? hz : hm == View.MeasureSpec.AT_MOST ? Math.min(hz, contentH) : contentH); }
    public void onSizeChanged(int a, int b, int c, int d) { if (a <= 0 || b <= 0 || a == w && b == h) return; w = a; h = b; op("size", "w", w, "h", h, "scale", scale); }
    public void onAttachedToWindow() { show(); } public void onDetachedFromWindow() { op("show", "on", false); } public void onVisibilityChanged(View v, int x) { show(); } public void onWindowVisibilityChanged(int x) { if (x == View.VISIBLE) show(); else op("show", "on", false); }
    public boolean setFrame(int l, int t, int r, int b) { return up.super_setFrame(l, t, r, b); }
    public void setLayoutParams(ViewGroup.LayoutParams p) { up.super_setLayoutParams(p); }
    public void setBackgroundColor(int c) { bg = c; op("bg", "color", c); view.invalidate(); }
    public boolean requestFocus(int d, Rect r) { return up.super_requestFocus(d, r); }
    public void onFocusChanged(boolean on, int d, Rect r) { if (on) op("focus"); }
    public boolean performLongClick() { return up.super_performLongClick(); }
    public boolean onHoverEvent(MotionEvent e) { return up.super_onHoverEvent(e); }
    public void onScrollChanged(int l, int t, int ol, int ot) { if (l != sx || t != sy) { sx = l; sy = t; op("js", "code", "scrollTo(" + l / scale + "," + t / scale + ")", "k", null); } }
    public void onOverScrolled(int x, int y, boolean a, boolean b) { up.super_scrollTo(x, y); }
    public int computeHorizontalScrollOffset() { return sx; } public int computeHorizontalScrollRange() { return Math.max(contentW, view.getWidth()); } public int computeVerticalScrollExtent() { return view.getHeight(); } public int computeVerticalScrollOffset() { return sy; } public int computeVerticalScrollRange() { return Math.max(contentH, view.getHeight()); }
    public void computeScroll() { up.super_computeScroll(); }
    public Handler getHandler(Handler h) { return h; }
    public View findFocus(View v) { return v; }
    public boolean onTouchEvent(MotionEvent e) {
        int a = e.getActionMasked(); if (none) { if (a == MotionEvent.ACTION_UP && getUrl() != null && getUrl().startsWith("http")) out(getUrl()); return true; } if (a == MotionEvent.ACTION_DOWN && !view.hasFocus()) view.requestFocus();
        JSONArray p = new JSONArray(); int gone = a == MotionEvent.ACTION_UP || a == MotionEvent.ACTION_POINTER_UP ? e.getActionIndex() : -1; try { if (a != MotionEvent.ACTION_CANCEL) for (int i = 0; i < e.getPointerCount(); i++) if (i != gone) p.put(new JSONObject().put("x", e.getX(i) / scale).put("y", e.getY(i) / scale).put("id", e.getPointerId(i))); } catch (JSONException x) { return true; }
        op("touch", "type", a == MotionEvent.ACTION_CANCEL ? "touchCancel" : a == MotionEvent.ACTION_DOWN || a == MotionEvent.ACTION_POINTER_DOWN ? "touchStart" : gone >= 0 ? "touchEnd" : "touchMove", "pts", p); return true;
    }
    public boolean onGenericMotionEvent(MotionEvent e) { if (e.getActionMasked() != MotionEvent.ACTION_SCROLL) return up.super_onGenericMotionEvent(e); op("wheel", "x", e.getX() / scale, "y", e.getY() / scale, "dx", -e.getAxisValue(MotionEvent.AXIS_HSCROLL) * 100, "dy", -e.getAxisValue(MotionEvent.AXIS_VSCROLL) * 100); return true; }

    // ---- клавиатура ----
    public boolean onCheckIsTextEditor() { return typing; }
    public boolean dispatchKeyEvent(KeyEvent e) { return up.super_dispatchKeyEvent(e); }
    private static final Object[][] KEYS = {{KeyEvent.KEYCODE_DEL, "Backspace", 8, null}, {KeyEvent.KEYCODE_FORWARD_DEL, "Delete", 46, null}, {KeyEvent.KEYCODE_ENTER, "Enter", 13, "\r"}, {KeyEvent.KEYCODE_NUMPAD_ENTER, "Enter", 13, "\r"}, {KeyEvent.KEYCODE_TAB, "Tab", 9, null}, {KeyEvent.KEYCODE_DPAD_LEFT, "ArrowLeft", 37, null}, {KeyEvent.KEYCODE_DPAD_UP, "ArrowUp", 38, null}, {KeyEvent.KEYCODE_DPAD_RIGHT, "ArrowRight", 39, null}, {KeyEvent.KEYCODE_DPAD_DOWN, "ArrowDown", 40, null}, {KeyEvent.KEYCODE_MOVE_HOME, "Home", 36, null}, {KeyEvent.KEYCODE_MOVE_END, "End", 35, null}, {KeyEvent.KEYCODE_PAGE_UP, "PageUp", 33, null}, {KeyEvent.KEYCODE_PAGE_DOWN, "PageDown", 34, null}};
    private boolean key(KeyEvent e) {
        int m = (e.isAltPressed() ? 1 : 0) | (e.isCtrlPressed() ? 2 : 0) | (e.isShiftPressed() ? 8 : 0); for (Object[] k : KEYS) if ((int) k[0] == e.getKeyCode()) { op("key", "key", k[1], "vk", k[2], "text", k[3], "mod", m); return true; }
        if (e.isCtrlPressed()) { String c = e.getKeyCode() == KeyEvent.KEYCODE_A ? "selectAll" : e.getKeyCode() == KeyEvent.KEYCODE_C ? "copy" : e.getKeyCode() == KeyEvent.KEYCODE_X ? "cut" : null; android.content.ClipboardManager b = view.getContext().getSystemService(android.content.ClipboardManager.class); if (e.getKeyCode() == KeyEvent.KEYCODE_V) { android.content.ClipData d = b.getPrimaryClip(); if (d != null && d.getItemCount() > 0) op("text", "text", String.valueOf(d.getItemAt(0).coerceToText(view.getContext()))); return true; } if (c != null) { if (!c.equals("selectAll")) evaluateJavaScript("(()=>{const e=document.activeElement;return e&&e.selectionStart!=null?e.value.substring(e.selectionStart,e.selectionEnd):String(getSelection())})()", s -> { try { String t = (String) new JSONTokener(s).nextValue(); if (!t.isEmpty()) b.setPrimaryClip(android.content.ClipData.newPlainText("", t)); } catch (JSONException | ClassCastException x) { /* выделения нет */ } }); if (!c.equals("copy")) op("js", "code", c.equals("cut") ? "document.execCommand('delete')" : "document.execCommand('selectAll')", "k", null); return true; } return false; }
        int c = e.getUnicodeChar(); if (c > 0 && !Character.isISOControl(c)) { op("text", "text", new String(Character.toChars(c))); return true; } return false;
    }
    public boolean onKeyDown(int c, KeyEvent e) { return key(e); }
    public boolean onKeyUp(int c, KeyEvent e) { for (Object[] k : KEYS) if ((int) k[0] == c) return true; return false; }
    public boolean onKeyMultiple(int c, int n, KeyEvent e) { if (e.getCharacters() == null) return false; op("text", "text", e.getCharacters()); return true; }
    public android.view.inputmethod.InputConnection onCreateInputConnection(android.view.inputmethod.EditorInfo i) {
        if (!typing) return null; i.inputType = field.equals("number") || field.equals("tel") ? 2 : field.equals("password") ? 0x81 : 1; i.imeOptions = android.view.inputmethod.EditorInfo.IME_ACTION_GO;
        return new android.view.inputmethod.BaseInputConnection(view, false) {
            @Override public boolean commitText(CharSequence t, int n) { String s = String.valueOf(t); if (s.equals("\n")) op("key", "key", "Enter", "vk", 13, "text", "\r", "mod", 0); else op("text", "text", s); return true; }
            @Override public boolean setComposingText(CharSequence t, int n) { return commitText(t, n); }
            @Override public boolean deleteSurroundingText(int b, int a) { for (; b > 0; b--) op("key", "key", "Backspace", "vk", 8, "text", null, "mod", 0); return true; }
            @Override public boolean sendKeyEvent(KeyEvent e) { return e.getAction() != KeyEvent.ACTION_DOWN || key(e); }
            @Override public boolean performEditorAction(int a) { op("key", "key", "Enter", "vk", 13, "text", "\r", "mod", 0); return true; }
        };
    }

    // ---- мелочи ----
    static final class Req implements WebResourceRequest {
        final String u, m; final Map<String, String> h; final boolean top, again; Req(String u, String m, Map<String, String> h, boolean t, boolean a) { this.u = u; this.m = m; this.h = h; top = t; again = a; }
        @Override public Uri getUrl() { return Uri.parse(u); } @Override public boolean isForMainFrame() { return top; } @Override public boolean isRedirect() { return again; } @Override public boolean hasGesture() { return top && !again; } @Override public String getMethod() { return m; } @Override public Map<String, String> getRequestHeaders() { return h; }
    }
    static final class Err extends WebResourceError { final int c; final String t; Err(int c, String t) { this.c = c; this.t = t; } @Override public int getErrorCode() { return c; } @Override public CharSequence getDescription() { return t; } }
    static final class Item extends WebHistoryItem { final JSONArray a; Item(JSONArray a) { this.a = a; } @Override public String getUrl() { return a.optString(0); } @Override public String getOriginalUrl() { return a.optString(0); } @Override public String getTitle() { return a.optString(1); } @Override public int getId() { return a.optInt(2); } @Override public android.graphics.Bitmap getFavicon() { return null; } @Override protected WebHistoryItem clone() { return new Item(a); } }
    static final class Hist extends WebBackForwardList {
        final List<Item> l = new ArrayList<>(); final int at; private final JSONArray a; private final int i; Hist(JSONArray a, int i) { this.a = a; this.i = i; int skip = a.length() > 1 && "about:blank".equals(a.optJSONArray(0).optString(0)) ? 1 : 0; for (int k = skip; k < a.length(); k++) l.add(new Item(a.optJSONArray(k))); at = i - skip; }
        @Override public WebHistoryItem getCurrentItem() { return getItemAtIndex(at); } @Override public int getCurrentIndex() { return at; } @Override public WebHistoryItem getItemAtIndex(int k) { return k < 0 || k >= l.size() ? null : l.get(k); } @Override public int getSize() { return l.size(); } @Override protected WebBackForwardList clone() { return new Hist(a, i); }
    }
}
