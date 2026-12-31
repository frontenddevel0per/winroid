package droid;

import android.content.Context;
import android.net.Uri;
import android.webkit.*;
import java.util.*;
import org.json.*;

/** `WebViewFactoryProvider`: сами страницы, cookie, хранилище. Методы зовутся по именам через {@link Fake}. */
public final class WebKit {
    public Object createWebView(WebView v, WebView.PrivateAccess p) { return Fake.face(WebViewProvider.class, new Web(v, p)); }
    public Object getStatics() { return Fake.face(WebViewFactoryProvider.Statics.class, this); }
    public String getDefaultUserAgent(Context c) { return Web.agent(); }
    public void initSafeBrowsing(Context c, ValueCallback<Boolean> b) { if (b != null) b.onReceiveValue(true); }
    public void setSafeBrowsingWhitelist(List<String> l, ValueCallback<Boolean> b) { if (b != null) b.onReceiveValue(true); }
    public void clearClientCertPreferences(Runnable r) { if (r != null) r.run(); }
    public Uri getSafeBrowsingPrivacyPolicyUrl() { return Uri.parse("https://policies.google.com/privacy"); }
    public Uri[] parseFileChooserResult(int r, android.content.Intent i) { 
        if (r != -1 || i == null) return null; android.content.ClipData c = i.getClipData();
        if (c != null && c.getItemCount() > 0) { Uri[] u = new Uri[c.getItemCount()]; for (int k = 0; k < u.length; k++) u[k] = c.getItemAt(k).getUri(); return u; }
        return i.getData() == null ? null : new Uri[] {i.getData()};
    }
    public ClassLoader getWebViewClassLoader() { return WebKit.class.getClassLoader(); }
    private final Cook cook = new Cook(); private final Store store = new Store(); private final Base base = new Base(); private final Geo geo = new Geo();
    public CookieManager getCookieManager() { return cook; } public WebStorage getWebStorage() { return store; } public WebViewDatabase getWebViewDatabase(Context c) { return base; } public GeolocationPermissions getGeolocationPermissions() { return geo; }
    public TracingController getTracingController() { return new TracingController() { @Override public void start(TracingConfig c) {} @Override public boolean stop(java.io.OutputStream o, java.util.concurrent.Executor e) { return false; } @Override public boolean isTracing() { return false; } }; }
    public ServiceWorkerController getServiceWorkerController() {
        ServiceWorkerWebSettings s = new ServiceWorkerWebSettings() { int m = -1; boolean c = true, f = true, n; @Override public void setCacheMode(int x) { m = x; } @Override public int getCacheMode() { return m; } @Override public void setAllowContentAccess(boolean x) { c = x; } @Override public boolean getAllowContentAccess() { return c; } @Override public void setAllowFileAccess(boolean x) { f = x; } @Override public boolean getAllowFileAccess() { return f; } @Override public void setBlockNetworkLoads(boolean x) { n = x; } @Override public boolean getBlockNetworkLoads() { return n; } };
        return new ServiceWorkerController() { @Override public ServiceWorkerWebSettings getServiceWorkerWebSettings() { return s; } @Override public void setServiceWorkerClient(ServiceWorkerClient c) {} };
    }

    private static final class Cook extends CookieManager {
        private boolean on = true;
        @Override public void setAcceptCookie(boolean x) { on = x; } @Override public boolean acceptCookie() { return on; } @Override public void setAcceptThirdPartyCookies(WebView v, boolean x) {} @Override public boolean acceptThirdPartyCookies(WebView v) { return true; } @Override protected boolean allowFileSchemeCookiesImpl() { return false; } @Override protected void setAcceptFileSchemeCookiesImpl(boolean x) {}
        private static String full(String u) { return u.contains("://") ? u : "https://" + u; }
        @Override public void setCookie(String u, String v) { put(u, v); }
        @Override public void setCookie(String u, String v, ValueCallback<Boolean> c) { boolean r = put(u, v); if (c != null) c.onReceiveValue(r); }
        private boolean put(String u, String v) {
            if (u == null || v == null) return false; String[] p = v.split(";"); int e = p[0].indexOf('='); String n = e < 0 ? "" : p[0].substring(0, e).trim(), x = (e < 0 ? p[0] : p[0].substring(e + 1)).trim();
            try {
                JSONObject o = new JSONObject().put("url", full(u)).put("name", n).put("value", x);
                for (int i = 1; i < p.length; i++) { int q = p[i].indexOf('='); String k = (q < 0 ? p[i] : p[i].substring(0, q)).trim().toLowerCase(Locale.ROOT), w = q < 0 ? "" : p[i].substring(q + 1).trim(); switch (k) { case "domain": o.put("domain", w); break; case "path": o.put("path", w); break; case "secure": o.put("secure", true); break; case "httponly": o.put("httpOnly", true); break; case "samesite": o.put("sameSite", w.equalsIgnoreCase("none") ? "None" : w.equalsIgnoreCase("strict") ? "Strict" : "Lax"); break; case "max-age": try { o.put("expires", System.currentTimeMillis() / 1000.0 + Long.parseLong(w)); } catch (NumberFormatException z) { /* без срока */ } break; case "expires": if (!o.has("expires")) { long t = time(w); if (t > 0) o.put("expires", t / 1000.0); } break; } }
                return Boolean.TRUE.equals(Web.any().askFor("cookie", "v", o));
            } catch (JSONException z) { return false; }
        }
        private static long time(String s) { for (String f : new String[] {"EEE, dd MMM yyyy HH:mm:ss zzz", "EEE, dd-MMM-yyyy HH:mm:ss zzz", "EEE, dd-MMM-yy HH:mm:ss zzz"}) try { return new java.text.SimpleDateFormat(f, Locale.US).parse(s).getTime(); } catch (java.text.ParseException e) { /* другой вид */ } return 0; }
        @Override public String getCookie(String u) { if (u == null) return null; Object r = Web.any().askFor("cookies", "url", full(u)); if (!(r instanceof JSONArray) || ((JSONArray) r).length() == 0) return null; StringBuilder b = new StringBuilder(); JSONArray a = (JSONArray) r; for (int i = 0; i < a.length(); i++) { JSONObject c = a.optJSONObject(i); if (b.length() > 0) b.append("; "); if (!c.optString("name").isEmpty()) b.append(c.optString("name")).append('='); b.append(c.optString("value")); } return b.toString(); }
        @Override public String getCookie(String u, boolean priv) { return getCookie(u); }
        @Override public boolean hasCookies() { return true; } @Override public boolean hasCookies(boolean p) { return true; }
        @Override public void removeAllCookie() { Web.any().askFor("uncookie"); } @Override public void removeAllCookies(ValueCallback<Boolean> c) { removeAllCookie(); if (c != null) c.onReceiveValue(true); } @Override public void removeSessionCookie() {} @Override public void removeSessionCookies(ValueCallback<Boolean> c) { if (c != null) c.onReceiveValue(false); } @Override public void removeExpiredCookie() {} @Override public void flush() {}
    }
    private static final class Store extends WebStorage { @Override public void deleteAllData() { Web.any().op("wipe", "origin", "*"); } @Override public void deleteOrigin(String o) { Web.any().op("wipe", "origin", o); } @Override public void getOrigins(ValueCallback<Map> c) { c.onReceiveValue(new HashMap<>()); } @Override public void getUsageForOrigin(String o, ValueCallback<Long> c) { c.onReceiveValue(0L); } @Override public void getQuotaForOrigin(String o, ValueCallback<Long> c) { c.onReceiveValue(0L); } @Override public void setQuotaForOrigin(String o, long q) {} }
    private static final class Base extends WebViewDatabase { @Override public boolean hasUsernamePassword() { return false; } @Override public void clearUsernamePassword() {} @Override public boolean hasHttpAuthUsernamePassword() { return false; } @Override public void clearHttpAuthUsernamePassword() {} @Override public void setHttpAuthUsernamePassword(String h, String r, String u, String p) {} @Override public String[] getHttpAuthUsernamePassword(String h, String r) { return null; } @Override public boolean hasFormData() { return false; } @Override public void clearFormData() {} }
    private static final class Geo extends GeolocationPermissions { @Override public void getOrigins(ValueCallback<Set<String>> c) { c.onReceiveValue(new HashSet<>()); } @Override public void getAllowed(String o, ValueCallback<Boolean> c) { c.onReceiveValue(false); } @Override public void clear(String o) {} @Override public void allow(String o) {} @Override public void clearAll() {} }
}
