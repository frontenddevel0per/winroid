package dev.winroid.demo;

import android.app.Activity;
import android.app.AlertDialog;
import android.graphics.*;
import android.graphics.drawable.*;
import android.opengl.GLES20;
import android.opengl.GLSurfaceView;
import android.opengl.Matrix;
import android.os.Bundle;
import android.view.*;
import android.widget.*;
import java.nio.*;
import javax.microedition.khronos.egl.EGLConfig;
import javax.microedition.khronos.opengles.GL10;

/** Plain framework views, OpenGL ES, a long list, a dialog, and a frame counter driven by Choreographer. */
public final class Main extends Activity {
    private static final int INK = 0xFF16202E, SOFT = 0xFF66748A;
    private static final int[] HUES = {0xFF257DE0, 0xFFF47230, 0xFF00A888, 0xFF6A4CE2, 0xFFE24D8B, 0xFF008A17};
    private static final String[] NAMES = {"Ada Lovelace", "Alan Turing", "Grace Hopper", "Edsger Dijkstra", "Barbara Liskov", "Ken Thompson", "Radia Perlman", "Donald Knuth"};
    private static final String[] LINES = {"The Analytical Engine weaves patterns", "Can machines think?", "Found an actual bug in the relay", "Goto considered harmful", "Substitute me for my base type", "Shipped it over the weekend", "I think that I shall never see a graph", "Beware of bugs in the above code"};
    private TextView rate;
    private long since; private int frames;

    private int dp(float v) { return Math.round(v * getResources().getDisplayMetrics().density); }
    private TextView text(String s, float size, int color, boolean bold) { TextView t = new TextView(this); t.setText(s); t.setTextSize(size); t.setTextColor(color); if (bold) t.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL)); return t; }
    private GradientDrawable box(int color, float r) { GradientDrawable d = new GradientDrawable(); d.setColor(color); d.setCornerRadius(dp(r)); return d; }

    @Override protected void onCreate(Bundle b) {
        super.onCreate(b);
        LinearLayout root = new LinearLayout(this); root.setOrientation(LinearLayout.VERTICAL); setContentView(root);

        LinearLayout top = new LinearLayout(this); top.setGravity(Gravity.CENTER_VERTICAL); top.setPadding(dp(20), dp(14), dp(20), dp(12));
        LinearLayout name = new LinearLayout(this); name.setOrientation(LinearLayout.VERTICAL); name.addView(text("Winroid", 22, INK, true)); name.addView(text("an Android app, no emulator", 13, SOFT, false));
        top.addView(name, new LinearLayout.LayoutParams(0, -2, 1));
        rate = text("– fps", 18, 0xFFFFFFFF, true); rate.setBackground(box(0xFF008A17, 20)); rate.setPadding(dp(14), dp(6), dp(14), dp(6)); top.addView(rate); root.addView(top);

        GLSurfaceView gl = new GLSurfaceView(this); gl.setEGLContextClientVersion(2); gl.setEGLConfigChooser(8, 8, 8, 8, 16, 0); gl.setRenderer(new Cube()); root.addView(gl, new LinearLayout.LayoutParams(-1, dp(200)));

        LinearLayout row = new LinearLayout(this); row.setPadding(dp(12), dp(12), dp(12), dp(4)); root.addView(row);
        ListView l = new ListView(this);
        chip(row, "Dialog", () -> new AlertDialog.Builder(this).setTitle("Hello from Android").setMessage("This dialog, its animation and its shadow are the real Android framework.").setPositiveButton("Nice", null).setNegativeButton("Close", null).show());
        chip(row, "Toast", () -> Toast.makeText(this, "No emulator was started", Toast.LENGTH_SHORT).show());
        chip(row, "To top", () -> l.smoothScrollToPositionFromTop(0, 0, 600));

        l.setDivider(null); l.setClipToPadding(false); l.setPadding(dp(12), dp(4), dp(12), dp(12)); l.setSelector(new ColorDrawable(0));
        l.setAdapter(new BaseAdapter() {
            @Override public int getCount() { return 1000; } @Override public Object getItem(int i) { return i; } @Override public long getItemId(int i) { return i; }
            @Override public View getView(int i, View v, ViewGroup p) { Card c = v == null ? new Card() : (Card) v.getTag(); c.show(i); return c.box; }
        });
        root.addView(l, new LinearLayout.LayoutParams(-1, 0, 1));
        Choreographer.getInstance().postFrameCallback(new Choreographer.FrameCallback() {
            @Override public void doFrame(long now) {
                if (since == 0) since = now; frames++;
                if (now - since >= 500_000_000L) { rate.setText(Math.round(frames * 1e9 / (now - since)) + " fps"); since = now; frames = 0; }
                Choreographer.getInstance().postFrameCallback(this);
            }
        });
    }
    private void chip(LinearLayout row, String s, Runnable go) {
        TextView t = text(s, 15, INK, true); t.setGravity(Gravity.CENTER); t.setPadding(0, dp(10), 0, dp(10)); t.setBackground(new RippleDrawable(android.content.res.ColorStateList.valueOf(0x22000000), box(0xFFFFFFFF, 12), null)); t.setElevation(dp(1)); t.setOnClickListener(v -> go.run());
        LinearLayout.LayoutParams p = new LinearLayout.LayoutParams(0, -2, 1); p.setMargins(dp(6), 0, dp(6), dp(6)); row.addView(t, p);
    }

    private final class Card {
        final FrameLayout box = new FrameLayout(Main.this); final TextView face, who, what, n;
        Card() {
            LinearLayout in = new LinearLayout(Main.this); in.setGravity(Gravity.CENTER_VERTICAL); in.setPadding(dp(14), dp(12), dp(14), dp(12)); in.setBackground(Main.this.box(0xFFFFFFFF, 14)); in.setElevation(dp(1.5f));
            face = text("", 16, 0xFFFFFFFF, true); face.setGravity(Gravity.CENTER); in.addView(face, new LinearLayout.LayoutParams(dp(44), dp(44)));
            LinearLayout t = new LinearLayout(Main.this); t.setOrientation(LinearLayout.VERTICAL); t.setPadding(dp(14), 0, 0, 0); who = text("", 16, INK, true); what = text("", 14, SOFT, false); what.setSingleLine(); what.setEllipsize(android.text.TextUtils.TruncateAt.END); t.addView(who); t.addView(what); in.addView(t, new LinearLayout.LayoutParams(0, -2, 1));
            n = text("", 13, SOFT, false); in.addView(n); FrameLayout.LayoutParams p = new FrameLayout.LayoutParams(-1, -2); p.setMargins(dp(6), dp(5), dp(6), dp(5)); box.addView(in, p); box.setTag(this);
        }
        void show(int i) { String s = NAMES[i % NAMES.length]; face.setText(s.substring(0, 1) + s.charAt(s.indexOf(' ') + 1)); face.setBackground(Main.this.box(HUES[i % HUES.length], 22)); who.setText(s); what.setText(LINES[i % LINES.length]); n.setText("#" + (i + 1)); }
    }

    /** A lit cube. */
    private static final class Cube implements GLSurfaceView.Renderer {
        private int prog, mvp, model; private final float[] proj = new float[16]; private long t0;
        private static int shader(int type, String s) { int h = GLES20.glCreateShader(type); GLES20.glShaderSource(h, s); GLES20.glCompileShader(h); return h; }
        @Override public void onSurfaceCreated(GL10 g, EGLConfig c) {
            float[] v = new float[6 * 6 * 9]; int n = 0;
            for (int f = 0; f < 6; f++) { int a = f / 2, b = (a + 1) % 3, d = (a + 2) % 3; float s = f % 2 == 0 ? 1 : -1; float[][] q = {{-1, -1}, {1, -1}, {1, 1}, {-1, -1}, {1, 1}, {-1, 1}};
                for (float[] k : q) { float[] p = new float[3], m = new float[3]; p[a] = s; p[b] = k[0]; p[d] = k[1]; m[a] = s; int h = HUES[f]; for (float x : p) v[n++] = x; for (float x : m) v[n++] = x; v[n++] = Color.red(h) / 255f; v[n++] = Color.green(h) / 255f; v[n++] = Color.blue(h) / 255f; } }
            FloatBuffer data = ByteBuffer.allocateDirect(v.length * 4).order(ByteOrder.nativeOrder()).asFloatBuffer(); data.put(v).position(0);
            prog = GLES20.glCreateProgram();
            GLES20.glAttachShader(prog, shader(GLES20.GL_VERTEX_SHADER, "attribute vec3 p,n,c; uniform mat4 mvp,model; varying vec3 v; void main(){ vec3 w=normalize((model*vec4(n,0.)).xyz); float l=.45+.65*max(dot(w,normalize(vec3(.4,.8,1.))),0.); v=c*l; gl_Position=mvp*vec4(p,1.); }"));
            GLES20.glAttachShader(prog, shader(GLES20.GL_FRAGMENT_SHADER, "precision mediump float; varying vec3 v; void main(){ gl_FragColor=vec4(v,1.); }"));
            GLES20.glBindAttribLocation(prog, 0, "p"); GLES20.glBindAttribLocation(prog, 1, "n"); GLES20.glBindAttribLocation(prog, 2, "c"); GLES20.glLinkProgram(prog);
            int[] id = new int[1]; GLES20.glGenBuffers(1, id, 0); GLES20.glBindBuffer(GLES20.GL_ARRAY_BUFFER, id[0]); GLES20.glBufferData(GLES20.GL_ARRAY_BUFFER, v.length * 4, data, GLES20.GL_STATIC_DRAW);
            mvp = GLES20.glGetUniformLocation(prog, "mvp"); model = GLES20.glGetUniformLocation(prog, "model"); GLES20.glEnable(GLES20.GL_DEPTH_TEST); t0 = System.nanoTime();
        }
        @Override public void onSurfaceChanged(GL10 g, int w, int h) { GLES20.glViewport(0, 0, w, h); Matrix.perspectiveM(proj, 0, 35, (float) w / h, 1, 20); }
        @Override public void onDrawFrame(GL10 g) {
            GLES20.glClearColor(.086f, .125f, .18f, 1); GLES20.glClear(GLES20.GL_COLOR_BUFFER_BIT | GLES20.GL_DEPTH_BUFFER_BIT); GLES20.glUseProgram(prog); float s = (System.nanoTime() - t0) / 1e9f;
            for (int k = 0; k < 3; k++) { GLES20.glVertexAttribPointer(k, 3, GLES20.GL_FLOAT, false, 36, k * 12); GLES20.glEnableVertexAttribArray(k); }
            for (int i = -1; i <= 1; i++) {
                float[] m = new float[16], r = new float[16]; Matrix.setIdentityM(m, 0); Matrix.translateM(m, 0, i * 3.1f, 0, -9); Matrix.rotateM(m, 0, s * 50 + i * 40, .3f, 1, .2f * i); Matrix.scaleM(m, 0, .95f, .95f, .95f);
                Matrix.multiplyMM(r, 0, proj, 0, m, 0); GLES20.glUniformMatrix4fv(mvp, 1, false, r, 0); GLES20.glUniformMatrix4fv(model, 1, false, m, 0); GLES20.glDrawArrays(GLES20.GL_TRIANGLES, 0, 36);
            }
        }
    }
}
