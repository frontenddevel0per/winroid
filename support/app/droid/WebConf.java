package droid;

/** Настройки `WebView`: хранятся здесь, страница берёт из них то, на что влияет. */
final class WebConf extends android.webkit.WebSettings {
    final Web page;
    WebConf(Web w) { page = w; }
    boolean smooth;
    boolean acceptThirdPartyCookies;
    boolean allowContentAccess = true;
    boolean allowFileAccess = true;
    boolean allowFileAccessFromFileURLs;
    boolean allowUniversalAccessFromFileURLs;
    boolean blockNetworkImage;
    boolean blockNetworkLoads;
    boolean builtInZoomControls;
    int cacheMode = -1;
    String cursiveFontFamily = "cursive";
    boolean databaseEnabled;
    String databasePath = "";
    int defaultFixedFontSize = 13;
    int defaultFontSize = 16;
    String defaultTextEncodingName = "UTF-8";
    ZoomDensity defaultZoom = ZoomDensity.MEDIUM;
    int disabledActionModeMenuItems;
    boolean displayZoomControls = true;
    boolean domStorageEnabled;
    String fantasyFontFamily = "fantasy";
    String fixedFontFamily = "monospace";
    boolean javaScriptCanOpenWindowsAutomatically;
    boolean javaScriptEnabled = false;
    LayoutAlgorithm layoutAlgorithm = LayoutAlgorithm.NARROW_COLUMNS;
    boolean lightTouchEnabled;
    boolean loadWithOverviewMode;
    boolean loadsImagesAutomatically = true;
    boolean mediaPlaybackRequiresUserGesture = true;
    int minimumFontSize = 8;
    int minimumLogicalFontSize = 8;
    int mixedContentMode = 1;
    boolean navDump;
    boolean offscreenPreRaster;
    PluginState pluginState = PluginState.OFF;
    boolean pluginsEnabled;
    boolean safeBrowsingEnabled = true;
    String sansSerifFontFamily = "sans-serif";
    boolean saveFormData = true;
    boolean savePassword;
    String serifFontFamily = "serif";
    String standardFontFamily = "sans-serif";
    int textZoom = 100;
    boolean useWebViewBackgroundForOverscrollBackground;
    boolean useWideViewPort;
    int userAgent;
    String userAgentString = Web.agent();
    boolean videoOverlayForEmbeddedEncryptedVideoEnabled;
    boolean appCacheEnabled;
    long appCacheMaxSize;
    String appCachePath;
    String geolocationDatabasePath;
    boolean geolocationEnabled;
    boolean needInitialFocus;
    RenderPriority renderPriority;
    boolean windows;
    boolean zoom = true;
    @Override public boolean enableSmoothTransition() { return smooth; }
    @Override public boolean getAcceptThirdPartyCookies() { return acceptThirdPartyCookies; }
    @Override public boolean getAllowContentAccess() { return allowContentAccess; }
    @Override public boolean getAllowFileAccess() { return allowFileAccess; }
    @Override public boolean getAllowFileAccessFromFileURLs() { return allowFileAccessFromFileURLs; }
    @Override public boolean getAllowUniversalAccessFromFileURLs() { return allowUniversalAccessFromFileURLs; }
    @Override public boolean getBlockNetworkImage() { return blockNetworkImage; }
    @Override public boolean getBlockNetworkLoads() { return blockNetworkLoads; }
    @Override public boolean getBuiltInZoomControls() { return builtInZoomControls; }
    @Override public int getCacheMode() { return cacheMode; }
    @Override public String getCursiveFontFamily() { return cursiveFontFamily; }
    @Override public boolean getDatabaseEnabled() { return databaseEnabled; }
    @Override public String getDatabasePath() { return databasePath; }
    @Override public int getDefaultFixedFontSize() { return defaultFixedFontSize; }
    @Override public int getDefaultFontSize() { return defaultFontSize; }
    @Override public String getDefaultTextEncodingName() { return defaultTextEncodingName; }
    @Override public ZoomDensity getDefaultZoom() { return defaultZoom; }
    @Override public int getDisabledActionModeMenuItems() { return disabledActionModeMenuItems; }
    @Override public boolean getDisplayZoomControls() { return displayZoomControls; }
    @Override public boolean getDomStorageEnabled() { return domStorageEnabled; }
    @Override public String getFantasyFontFamily() { return fantasyFontFamily; }
    @Override public String getFixedFontFamily() { return fixedFontFamily; }
    @Override public boolean getJavaScriptCanOpenWindowsAutomatically() { return javaScriptCanOpenWindowsAutomatically; }
    @Override public boolean getJavaScriptEnabled() { return javaScriptEnabled; }
    @Override public LayoutAlgorithm getLayoutAlgorithm() { return layoutAlgorithm; }
    @Override public boolean getLightTouchEnabled() { return lightTouchEnabled; }
    @Override public boolean getLoadWithOverviewMode() { return loadWithOverviewMode; }
    @Override public boolean getLoadsImagesAutomatically() { return loadsImagesAutomatically; }
    @Override public boolean getMediaPlaybackRequiresUserGesture() { return mediaPlaybackRequiresUserGesture; }
    @Override public int getMinimumFontSize() { return minimumFontSize; }
    @Override public int getMinimumLogicalFontSize() { return minimumLogicalFontSize; }
    @Override public int getMixedContentMode() { return mixedContentMode; }
    @Override public boolean getNavDump() { return navDump; }
    @Override public boolean getOffscreenPreRaster() { return offscreenPreRaster; }
    @Override public PluginState getPluginState() { return pluginState; }
    @Override public boolean getPluginsEnabled() { return pluginsEnabled; }
    @Override public boolean getSafeBrowsingEnabled() { return safeBrowsingEnabled; }
    @Override public String getSansSerifFontFamily() { return sansSerifFontFamily; }
    @Override public boolean getSaveFormData() { return saveFormData; }
    @Override public boolean getSavePassword() { return savePassword; }
    @Override public String getSerifFontFamily() { return serifFontFamily; }
    @Override public String getStandardFontFamily() { return standardFontFamily; }
    @Override public int getTextZoom() { return textZoom; }
    @Override public boolean getUseWebViewBackgroundForOverscrollBackground() { return useWebViewBackgroundForOverscrollBackground; }
    @Override public boolean getUseWideViewPort() { return useWideViewPort; }
    @Override public int getUserAgent() { return userAgent; }
    @Override public String getUserAgentString() { return userAgentString; }
    @Override public boolean getVideoOverlayForEmbeddedEncryptedVideoEnabled() { return videoOverlayForEmbeddedEncryptedVideoEnabled; }
    @Override public void setAcceptThirdPartyCookies(boolean v) { acceptThirdPartyCookies = v; }
    @Override public void setAllowContentAccess(boolean v) { allowContentAccess = v; }
    @Override public void setAllowFileAccess(boolean v) { allowFileAccess = v; }
    @Override public void setAllowFileAccessFromFileURLs(boolean v) { allowFileAccessFromFileURLs = v; }
    @Override public void setAllowUniversalAccessFromFileURLs(boolean v) { allowUniversalAccessFromFileURLs = v; }
    @Override public void setAppCacheEnabled(boolean v) { appCacheEnabled = v; }
    @Override public void setAppCacheMaxSize(long v) { appCacheMaxSize = v; }
    @Override public void setAppCachePath(String v) { appCachePath = v; }
    @Override public void setBlockNetworkImage(boolean v) { blockNetworkImage = v; }
    @Override public void setBlockNetworkLoads(boolean v) { blockNetworkLoads = v; }
    @Override public void setBuiltInZoomControls(boolean v) { builtInZoomControls = v; }
    @Override public void setCacheMode(int v) { cacheMode = v; }
    @Override public void setCursiveFontFamily(String v) { cursiveFontFamily = v; }
    @Override public void setDatabaseEnabled(boolean v) { databaseEnabled = v; }
    @Override public void setDatabasePath(String v) { databasePath = v; }
    @Override public void setDefaultFixedFontSize(int v) { defaultFixedFontSize = v; }
    @Override public void setDefaultFontSize(int v) { defaultFontSize = v; }
    @Override public void setDefaultTextEncodingName(String v) { defaultTextEncodingName = v; }
    @Override public void setDefaultZoom(ZoomDensity v) { defaultZoom = v; }
    @Override public void setDisabledActionModeMenuItems(int v) { disabledActionModeMenuItems = v; }
    @Override public void setDisplayZoomControls(boolean v) { displayZoomControls = v; }
    @Override public void setDomStorageEnabled(boolean v) { domStorageEnabled = v; }
    @Override public void setEnableSmoothTransition(boolean v) { smooth = v; }
    @Override public void setFantasyFontFamily(String v) { fantasyFontFamily = v; }
    @Override public void setFixedFontFamily(String v) { fixedFontFamily = v; }
    @Override public void setGeolocationDatabasePath(String v) { geolocationDatabasePath = v; }
    @Override public void setGeolocationEnabled(boolean v) { geolocationEnabled = v; }
    @Override public void setJavaScriptCanOpenWindowsAutomatically(boolean v) { javaScriptCanOpenWindowsAutomatically = v; }
    @Override public void setJavaScriptEnabled(boolean v) { if (javaScriptEnabled != v) page.op("scripts", "on", v); javaScriptEnabled = v; }
    @Override public void setLayoutAlgorithm(LayoutAlgorithm v) { layoutAlgorithm = v; }
    @Override public void setLightTouchEnabled(boolean v) { lightTouchEnabled = v; }
    @Override public void setLoadWithOverviewMode(boolean v) { loadWithOverviewMode = v; }
    @Override public void setLoadsImagesAutomatically(boolean v) { loadsImagesAutomatically = v; }
    @Override public void setMediaPlaybackRequiresUserGesture(boolean v) { mediaPlaybackRequiresUserGesture = v; }
    @Override public void setMinimumFontSize(int v) { minimumFontSize = v; }
    @Override public void setMinimumLogicalFontSize(int v) { minimumLogicalFontSize = v; }
    @Override public void setMixedContentMode(int v) { mixedContentMode = v; }
    @Override public void setNavDump(boolean v) { navDump = v; }
    @Override public void setNeedInitialFocus(boolean v) { needInitialFocus = v; }
    @Override public void setOffscreenPreRaster(boolean v) { offscreenPreRaster = v; }
    @Override public void setPluginState(PluginState v) { pluginState = v; }
    @Override public void setPluginsEnabled(boolean v) { pluginsEnabled = v; }
    @Override public void setRenderPriority(RenderPriority v) { renderPriority = v; }
    @Override public void setSafeBrowsingEnabled(boolean v) { safeBrowsingEnabled = v; }
    @Override public void setSansSerifFontFamily(String v) { sansSerifFontFamily = v; }
    @Override public void setSaveFormData(boolean v) { saveFormData = v; }
    @Override public void setSavePassword(boolean v) { savePassword = v; }
    @Override public void setSerifFontFamily(String v) { serifFontFamily = v; }
    @Override public void setStandardFontFamily(String v) { standardFontFamily = v; }
    @Override public void setSupportMultipleWindows(boolean v) { windows = v; }
    @Override public void setSupportZoom(boolean v) { zoom = v; }
    @Override public void setTextZoom(int v) { textZoom = v; }
    @Override public void setUseWebViewBackgroundForOverscrollBackground(boolean v) { useWebViewBackgroundForOverscrollBackground = v; }
    @Override public void setUseWideViewPort(boolean v) { if (useWideViewPort != v) page.op("wide", "on", v); useWideViewPort = v; }
    @Override public void setUserAgent(int v) { userAgent = v; }
    @Override public void setUserAgentString(String v) { userAgentString = v == null || v.isEmpty() ? Web.agent() : v; if (page != null) page.agent(userAgentString); }
    @Override public void setVideoOverlayForEmbeddedEncryptedVideoEnabled(boolean v) { videoOverlayForEmbeddedEncryptedVideoEnabled = v; }
    @Override public boolean supportMultipleWindows() { return windows; }
    @Override public boolean supportZoom() { return zoom; }
}
