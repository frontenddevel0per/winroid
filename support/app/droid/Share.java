package droid;

import android.app.*;
import android.content.Context;
import android.content.res.Resources;
import android.graphics.Typeface;
import android.graphics.drawable.*;
import android.net.Uri;
import android.view.*;
import android.widget.*;
import java.util.List;

/**
 * «Поделиться». В телефоне список приложений показывает система; у нас других приложений нет — предлагаем то, что можно на компьютере.
 * Цвета и размеры свои: из темы приложения могло бы прийти что угодно, вплоть до белых кнопок на белом.
 */
final class Share {
    private static final int ACCENT = 0xff21a038;
    private static Dialog last;

    static void show(Atm.Rec from, CharSequence text, List<Uri> files) {
        Am.MAIN.post(() -> {
            Activity a = Atm.get().shown(from);
            if (a == null || a.isFinishing()) { if (files.isEmpty()) copy(text); else save(files); return; }
            if (last != null) last.dismiss();
            boolean words = text != null && text.length() > 0;
            StringBuilder s = new StringBuilder(); for (Uri u : files) s.append(s.length() == 0 ? "" : "\n").append(Files.name(u));
            if (words) s.append(s.length() == 0 ? "" : "\n\n").append(text);

            Resources.Theme clean = a.getResources().newTheme(); clean.applyStyle(android.R.style.Theme_Material, true);
            Sheet v = new Sheet(new ContextThemeWrapper(a, clean), s);
            if (files.isEmpty()) { v.button("Скопировать", true, () -> copy(text)); v.button("Сохранить файлом", false, () -> new Thread(() -> Files.give("Из приложения.txt", text.toString())).start()); }
            else { v.button("Сохранить в «Загрузки»", true, () -> save(files)); if (words) v.button("Скопировать текст", false, () -> copy(text)); }
            v.button("Отмена", false, () -> {});
            v.open();
        });
    }
    private static void copy(CharSequence t) { Host.copied(t.toString()); Toasts.say("Скопировано — вставьте куда нужно: Ctrl+V"); }
    private static void save(List<Uri> l) { new Thread(() -> { for (Uri u : l) if (Files.ours(String.valueOf(u.getAuthority()))) Toasts.say("Файл уже в «Загрузках» на компьютере"); else Files.give(u); }).start(); }

    /** Шторка снизу: заголовок, что отправляют (длинное прокручивается), кнопки. */
    private static final class Sheet extends LinearLayout {
        private final boolean dark = dark(Screen.W, Screen.H);
        private final Dialog d;
        Sheet(Context c, CharSequence s) {
            super(c); setOrientation(VERTICAL); setPadding(dp(16), dp(20), dp(16), dp(12));
            GradientDrawable g = new GradientDrawable(); g.setColor(dark ? 0xff1f1f1f : 0xffffffff); float r = dp(20); g.setCornerRadii(new float[] {r, r, r, r, 0, 0, 0, 0}); setBackground(g);
            addView(label("Поделиться", 20, true));
            TextView t = label(s, 15, false); t.setTextColor(dark ? 0xffb8b8b8 : 0xff555555); t.setPadding(0, dp(8), 0, dp(12));
            ScrollView box = new ScrollView(c) { @Override protected void onMeasure(int w, int h) { super.onMeasure(w, MeasureSpec.makeMeasureSpec(Screen.H * 2 / 5, MeasureSpec.AT_MOST)); } };
            box.addView(t); addView(box, -1, -2);
            d = new Dialog(c); d.requestWindowFeature(Window.FEATURE_NO_TITLE); d.setContentView(this);
            Window w = d.getWindow(); w.setBackgroundDrawable(new ColorDrawable(0)); w.setGravity(Gravity.BOTTOM); w.setLayout(-1, -2); w.addFlags(WindowManager.LayoutParams.FLAG_DIM_BEHIND); w.setDimAmount(0.5f);
            d.setCanceledOnTouchOutside(true); d.setOnDismissListener(x -> { if (last == d) last = null; });
        }
        void open() { Toasts.clear(); last = d; d.show(); }
        void button(String s, boolean main, Runnable go) {
            TextView b = label(s, 16, true); b.setGravity(Gravity.CENTER); b.setTextColor(main ? 0xffffffff : dark ? 0xffeeeeee : 0xff222222);
            GradientDrawable g = new GradientDrawable(); g.setCornerRadius(dp(12)); g.setColor(main ? ACCENT : dark ? 0xff333333 : 0xfff0f0f0); b.setBackground(g);
            b.setOnClickListener(v -> { d.dismiss(); go.run(); });
            LayoutParams p = new LayoutParams(-1, dp(48)); p.topMargin = dp(8); addView(b, p);
        }
        private TextView label(CharSequence s, int size, boolean bold) { TextView t = new TextView(getContext()); t.setText(s); t.setTextSize(size); t.setTextColor(dark ? 0xffffffff : 0xff111111); if (bold) t.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL)); return t; }
        private int dp(int x) { return Math.round(x * getResources().getDisplayMetrics().density); }
    }
    /** Тёмная ли картинка на экране. Настройке темы верить нельзя: приложения красят себя сами. */
    static native boolean dark(int w, int h);
}
