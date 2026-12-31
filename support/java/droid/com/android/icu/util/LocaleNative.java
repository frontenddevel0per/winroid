package droid.com.android.icu.util;

import android.icu.util.ULocale;

public final class LocaleNative {
    public static String getDisplayCountryNative(String of, String in) { return ULocale.forLanguageTag(of).getDisplayCountry(ULocale.forLanguageTag(in)); }
    public static String getDisplayLanguageNative(String of, String in) { return ULocale.forLanguageTag(of).getDisplayLanguage(ULocale.forLanguageTag(in)); }
    public static String getDisplayScriptNative(String of, String in) { return ULocale.forLanguageTag(of).getDisplayScript(ULocale.forLanguageTag(in)); }
    public static String getDisplayVariantNative(String of, String in) { return ULocale.forLanguageTag(of).getDisplayVariant(ULocale.forLanguageTag(in)); }
}
