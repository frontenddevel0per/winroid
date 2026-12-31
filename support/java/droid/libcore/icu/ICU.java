package droid.libcore.icu;

import android.icu.text.*;
import android.icu.util.*;
import libcore.icu.LocaleData;

/** Нативные методы libcore.icu.ICU поверх ICU для Java: данные те же, код чужой не нужен. */
public final class ICU {
    static ULocale locale(String tag) { return ULocale.forLanguageTag(tag); }

    public static String[] getAvailableLocalesNative() {
        ULocale[] all = ULocale.getAvailableLocales();
        String[] r = new String[all.length];
        for (int i = 0; i < r.length; i++) r[i] = all[i].getName();
        return r;
    }
    public static String getBestDateTimePatternNative(String skeleton, String tag) { return DateTimePatternGenerator.getInstance(locale(tag)).getBestPattern(skeleton, DateTimePatternGenerator.MATCH_HOUR_FIELD_LENGTH); }
    public static String getCurrencyCode(String country) {
        try { Currency c = Currency.getInstance(new ULocale("", country)); return c == null ? null : c.getCurrencyCode(); } catch (RuntimeException e) { return null; }
    }
    public static String getISO3Country(String tag) { try { return locale(tag).getISO3Country(); } catch (java.util.MissingResourceException e) { return ""; } }
    public static String getISO3Language(String tag) { try { return locale(tag).getISO3Language(); } catch (java.util.MissingResourceException e) { return ""; } }
    public static String[] getISOCountriesNative() { return ULocale.getISOCountries(); }
    public static String[] getISOLanguagesNative() { return ULocale.getISOLanguages(); }
    public static String getScript(String tag) { return locale(tag).getScript(); }

    static String pattern(DateFormat f) { return ((SimpleDateFormat) f).toPattern(); }
    static String title(String s) { return s; }

    public static boolean initLocaleDataNative(String tag, LocaleData d) {
        ULocale l = locale(tag);
        Calendar cal = Calendar.getInstance(l);
        d.firstDayOfWeek = cal.getFirstDayOfWeek();
        d.minimalDaysInFirstWeek = cal.getMinimalDaysInFirstWeek();

        DateFormatSymbols s = new DateFormatSymbols(GregorianCalendar.class, l);
        d.amPm = s.getAmPmStrings();
        String[] narrow = narrowAmPm(l, d.amPm);
        d.narrowAm = narrow[0];
        d.narrowPm = narrow[1];
        d.eras = s.getEras();
        d.longMonthNames = s.getMonths(0, 1);
        d.shortMonthNames = s.getMonths(0, 0);
        d.tinyMonthNames = s.getMonths(0, 2);
        d.longWeekdayNames = s.getWeekdays(0, 1);
        d.shortWeekdayNames = s.getWeekdays(0, 0);
        d.tinyWeekdayNames = s.getWeekdays(0, 2);
        d.longStandAloneMonthNames = s.getMonths(1, 1);
        d.shortStandAloneMonthNames = s.getMonths(1, 0);
        d.tinyStandAloneMonthNames = s.getMonths(1, 2);
        d.longStandAloneWeekdayNames = s.getWeekdays(1, 1);
        d.shortStandAloneWeekdayNames = s.getWeekdays(1, 0);
        d.tinyStandAloneWeekdayNames = s.getWeekdays(1, 2);

        d.fullTimeFormat = pattern(DateFormat.getTimeInstance(DateFormat.FULL, l));
        d.longTimeFormat = pattern(DateFormat.getTimeInstance(DateFormat.LONG, l));
        d.mediumTimeFormat = pattern(DateFormat.getTimeInstance(DateFormat.MEDIUM, l));
        d.shortTimeFormat = pattern(DateFormat.getTimeInstance(DateFormat.SHORT, l));
        d.fullDateFormat = pattern(DateFormat.getDateInstance(DateFormat.FULL, l));
        d.longDateFormat = pattern(DateFormat.getDateInstance(DateFormat.LONG, l));
        d.mediumDateFormat = pattern(DateFormat.getDateInstance(DateFormat.MEDIUM, l));
        d.shortDateFormat = pattern(DateFormat.getDateInstance(DateFormat.SHORT, l));

        RelativeDateTimeFormatter r = RelativeDateTimeFormatter.getInstance(l);
        d.yesterday = r.format(RelativeDateTimeFormatter.Direction.LAST, RelativeDateTimeFormatter.AbsoluteUnit.DAY);
        d.today = r.format(RelativeDateTimeFormatter.Direction.THIS, RelativeDateTimeFormatter.AbsoluteUnit.DAY);
        d.tomorrow = r.format(RelativeDateTimeFormatter.Direction.NEXT, RelativeDateTimeFormatter.AbsoluteUnit.DAY);

        d.numberPattern = NumberFormat.getPatternForStyle(l, NumberFormat.NUMBERSTYLE);
        d.currencyPattern = NumberFormat.getPatternForStyle(l, NumberFormat.CURRENCYSTYLE);
        d.percentPattern = NumberFormat.getPatternForStyle(l, NumberFormat.PERCENTSTYLE);

        DecimalFormatSymbols n = DecimalFormatSymbols.getInstance(l);
        d.decimalSeparator = n.getDecimalSeparator();
        d.groupingSeparator = n.getGroupingSeparator();
        d.patternSeparator = n.getPatternSeparator();
        d.percent = n.getPercentString();
        d.perMill = n.getPerMillString();
        d.monetarySeparator = n.getMonetaryDecimalSeparator();
        d.minusSign = n.getMinusSignString();
        d.exponentSeparator = n.getExponentSeparator();
        d.infinity = n.getInfinity();
        d.NaN = n.getNaN();
        d.zeroDigit = n.getZeroDigit();
        String code = getCurrencyCode(l.getCountry());
        d.internationalCurrencySymbol = code == null ? "XXX" : code;
        d.currencySymbol = code == null ? "\u00a4" : Currency.getInstance(code).getSymbol(l);
        return true;
    }
    /** Узкие «a»/«p» — через формат с одной буквой времени суток. */
    static String[] narrowAmPm(ULocale l, String[] wide) {
        SimpleDateFormat f = new SimpleDateFormat("aaaaa", l);
        f.setTimeZone(TimeZone.getTimeZone("UTC"));
        return new String[] { f.format(new java.util.Date(0)), f.format(new java.util.Date(13 * 3600000L)) };
    }
}
