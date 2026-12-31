package droid.libcore.icu;

import android.icu.text.TimeZoneNames.NameType;
import android.icu.util.*;

public final class TimeZoneNames {
    public static void fillZoneStrings(String tag, String[][] rows) {
        ULocale l = ULocale.forLanguageTag(tag);
        android.icu.text.TimeZoneNames n = android.icu.text.TimeZoneNames.getInstance(l);
        long now = System.currentTimeMillis();
        for (String[] r : rows) {
            String id = TimeZone.getCanonicalID(r[0]);
            if (id == null) id = r[0];
            String std, shortStd, dst, shortDst;
            if (id.equals("Etc/UTC") || id.equals("Etc/GMT")) {
                std = dst = n.getDisplayName("Etc/UTC", NameType.LONG_STANDARD, now);
                shortStd = shortDst = "UTC";
                if (id.equals("Etc/GMT")) { std = dst = n.getDisplayName("Etc/GMT", NameType.LONG_STANDARD, now); shortStd = shortDst = "GMT"; }
            } else {
                std = n.getDisplayName(id, NameType.LONG_STANDARD, now);
                shortStd = n.getDisplayName(id, NameType.SHORT_STANDARD, now);
                dst = n.getDisplayName(id, NameType.LONG_DAYLIGHT, now);
                shortDst = n.getDisplayName(id, NameType.SHORT_DAYLIGHT, now);
            }
            if (std != null) r[1] = std;
            if (shortStd != null) r[2] = shortStd;
            if (dst != null) r[3] = dst;
            if (shortDst != null) r[4] = shortDst;
        }
    }
}
