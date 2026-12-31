//! `SurfaceTexture` и `TextureView`. И чего у телефона нет: RenderScript и старых GIF (`Movie`). Отвечаем так же, как телефон
//! без этой поддержки, — приложения такой ответ разбирают; исключение «нет нативного метода» роняло бы их.
use super::{geom::*, node::{arc, give}, *};
use crate::{gfx::{sampling, Cv, Layer}, heap, joff};
use skia_safe as sk;
use std::sync::{atomic::{AtomicU32, Ordering::*}, Arc, Mutex};

pub static SOFT: Table = &[
    // наблюдатель за плавностью кадров: заведён, но кадров мы ему не сообщаем
    ("Landroid/graphics/HardwareRendererObserver;->nCreateObserver()J", |_, _| Ok(1)), ("Landroid/graphics/HardwareRendererObserver;->nGetNextBuffer(J[J)I", |_, _| Ok(-1i32 as u32 as u64)),
    // TextureView: картинка из SurfaceTexture рисуется вместе с окном
    ("Landroid/graphics/HardwareRenderer;->nCreateTextureLayer(J)J", |_, _| give(Arc::new(View::default()))), ("Landroid/graphics/HardwareRenderer;->nBuildLayer(JJ)V", nop_g), ("Landroid/graphics/HardwareRenderer;->nPushLayerUpdate(JJ)V", nop_g), ("Landroid/graphics/HardwareRenderer;->nCancelLayerUpdate(JJ)V", nop_g), ("Landroid/graphics/HardwareRenderer;->nDetachSurfaceTexture(JJ)V", nop_g),
    ("Landroid/graphics/HardwareRenderer;->nCopyLayerInto(JJJ)Z", |_, a| { let (v, b) = (arc::<View>(a, 2), super::bitmap::bm(a, 4)); let (w, h) = (b.info.width() as f32, b.info.height() as f32); let Some(i) = v.layer().and_then(|l| l.image()) else { return Ok(0) }; Cv::bitmap(Some(b)).op(move |c| { c.draw_image_rect_with_sampling_options(&i, None, sk::Rect::from_wh(w, h), sampling(true), &sk::Paint::default()); }); Ok(1) }),
    ("Landroid/view/TextureLayer;->nPrepare(JIIZ)Z", |_, a| { arc::<View>(a, 0).0.lock().unwrap().size = (a.i(2), a.i(3)); Ok(1) }), ("Landroid/view/TextureLayer;->nSetLayerPaint(JJ)V", |_, a| { arc::<View>(a, 0).0.lock().unwrap().paint = opt::<sk::Paint>(a, 2).map(|p| p.clone()); Ok(0) }),
    ("Landroid/view/TextureLayer;->nSetSurfaceTexture(JLandroid/graphics/SurfaceTexture;)V", |t, a| { let l = tex(t, a.r(2))?.map(|x| x.layer.clone()); arc::<View>(a, 0).0.lock().unwrap().layer = l; Ok(0) }), ("Landroid/view/TextureLayer;->nSetTransform(JJ)V", |_, a| { arc::<View>(a, 0).0.lock().unwrap().m = opt::<sk::Matrix>(a, 2).copied(); Ok(0) }), ("Landroid/view/TextureLayer;->nUpdateSurfaceTexture(J)V", nop_g),
    ("Landroid/view/TextureView;->nCreateNativeWindow(Landroid/graphics/SurfaceTexture;)V", |t, a| { let l = tex(t, a.r(1))?.map_or(0, |x| Arc::into_raw(x.layer.clone()) as i64); heap::put(a.r(0), joff!(t, "Landroid/view/TextureView;", "mNativeWindow", "J"), l); Ok(0) }),
    ("Landroid/view/TextureView;->nDestroyNativeWindow()V", |t, a| { let o = joff!(t, "Landroid/view/TextureView;", "mNativeWindow", "J"); super::node::drop_arc::<Layer>(heap::get::<i64>(a.r(0), o) as usize); heap::put(a.r(0), o, 0i64); Ok(0) }),
    ("Landroid/view/TextureView;->nLockCanvas(JLandroid/graphics/Canvas;Landroid/graphics/Rect;)Z", |t, a| { if a.j(0) == 0 { return Ok(0) } super::view::lock(t, a)?; Ok(1) }), ("Landroid/view/TextureView;->nUnlockCanvasAndPost(JLandroid/graphics/Canvas;)V", super::view::unlock),
    ("Landroid/view/Surface;->nativeCreateFromSurfaceTexture(Landroid/graphics/SurfaceTexture;)J", |t, a| match tex(t, a.r(0))? { Some(x) => give(x.layer.clone()), None => Err(t.throw("Ljava/lang/IllegalArgumentException;", "SurfaceTexture has already been released")) }),
    ("Landroid/graphics/SurfaceTexture;->nativeInit(ZIZLjava/lang/ref/WeakReference;)V", |t, a| { static ID: AtomicU32 = AtomicU32::new(1); let id = ID.fetch_add(1, Relaxed); let l = Layer::new("SurfaceTexture".into(), 1, 1); l.tex.store(id, Relaxed); LIVE.lock().unwrap().push((id, crate::gc::global(a.r(4)))); let p = Box::into_raw(Box::new(Tex { layer: l, id })) as i64; heap::put(a.r(0), joff!(t, "Landroid/graphics/SurfaceTexture;", "mSurfaceTexture", "J"), p); Ok(0) }),
    ("Landroid/graphics/SurfaceTexture;->nativeSetDefaultBufferSize(II)V", |t, a| { if let Some(x) = tex(t, a.r(0))? { let mut s = x.layer.s.lock().unwrap(); s.w = a.i(1).max(1); s.h = a.i(2).max(1); } Ok(0) }),
    ("Landroid/graphics/SurfaceTexture;->nativeRelease()V", gone), ("Landroid/graphics/SurfaceTexture;->nativeFinalize()V", gone), ("Landroid/graphics/SurfaceTexture;->nativeIsReleased()Z", |t, a| yes(tex(t, a.r(0))?.is_none())),
    ("Landroid/graphics/SurfaceTexture;->nativeAttachToGLContext(I)I", nop_g), ("Landroid/graphics/SurfaceTexture;->nativeDetachFromGLContext()I", nop_g), ("Landroid/graphics/SurfaceTexture;->nativeGetTimestamp()J", |_, _| Ok(super::os::now_nanos() as u64)), ("Landroid/graphics/SurfaceTexture;->nativeUpdateTexImage()V", nop_g), ("Landroid/graphics/SurfaceTexture;->nativeReleaseTexImage()V", nop_g),
    ("Landroid/graphics/SurfaceTexture;->nativeGetTransformMatrix([F)V", |_, a| { let m = crate::thread::array_mut::<f32>(a.r(1)); for (i, x) in m.iter_mut().enumerate().take(16) { *x = if i % 5 == 0 { 1. } else { 0. } } Ok(0) }),
    // не получилось открыть — обычный ответ этих функций
    ("Landroid/graphics/Movie;->nativeDecodeAsset(J)Landroid/graphics/Movie;", nop_g), ("Landroid/graphics/Movie;->nativeDecodeStream(Ljava/io/InputStream;)Landroid/graphics/Movie;", nop_g), ("Landroid/graphics/Movie;->decodeByteArray([BII)Landroid/graphics/Movie;", nop_g),
    ("Landroid/graphics/YuvImage;->nativeCompressToJpeg([BIII[I[IILjava/io/OutputStream;[B)Z", nop_g),
    ("Landroid/net/LocalSocketImpl;->connectLocal(Ljava/io/FileDescriptor;Ljava/lang/String;I)V", |t, _| Err(t.throw("Ljava/io/IOException;", "Connection refused"))), ("Landroid/net/LocalSocketImpl;->bindLocal(Ljava/io/FileDescriptor;Ljava/lang/String;I)V", |t, _| Err(t.throw("Ljava/io/IOException;", "Permission denied"))),
    ("Ldalvik/system/VMDebug;->startMethodTracingFilename(Ljava/lang/String;IIZI)V", nop_g), ("Ldalvik/system/VMDebug;->stopMethodTracing()V", nop_g), ("Ldalvik/system/VMDebug;->dumpHprofData(Ljava/lang/String;I)V", |t, _| Err(t.throw("Ljava/io/IOException;", "not supported"))),
    ("Landroid/opengl/Matrix;->multiplyMM([FI[FI[FI)V", |t, a| mul(t, a, 4)), ("Landroid/opengl/Matrix;->multiplyMV([FI[FI[FI)V", |t, a| mul(t, a, 1)),
];
/// Куда приложение отдаёт кадры, чтобы забрать их картинкой.
struct Tex { layer: Arc<Layer>, id: u32 }
static LIVE: Mutex<Vec<(u32, u32)>> = Mutex::new(vec![]);
fn tex(t: &mut Thread, o: Ref) -> R<Option<&'static Tex>> { if o == 0 { return Ok(None) } let p: i64 = heap::get(o, joff!(t, "Landroid/graphics/SurfaceTexture;", "mSurfaceTexture", "J")); Ok(unsafe { (p as usize as *const Tex).as_ref() }) }
fn gone(t: &mut Thread, a: A) -> R<u64> {
    let o = joff!(t, "Landroid/graphics/SurfaceTexture;", "mSurfaceTexture", "J"); let p: i64 = heap::get(a.r(0), o); if p == 0 { return Ok(0) } heap::put(a.r(0), o, 0i64);
    let x = unsafe { Box::from_raw(p as usize as *mut Tex) }; x.layer.s.lock().unwrap().dead = true; let mut g = LIVE.lock().unwrap(); if let Some(i) = g.iter().position(|y| y.0 == x.id) { crate::gc::global_free(g.remove(i).1); } Ok(0)
}
/// Пришёл кадр: сказать владельцу (на главном потоке приложения, дальше Java сама выберет поток слушателя).
pub fn arrived(id: u32) {
    crate::screen::on_main(move |t| {
        let o = { let g = LIVE.lock().unwrap(); let Some(x) = g.iter().find(|x| x.0 == id) else { return Ok(()) }; crate::gc::global_get(x.1) };
        let m = crate::jmethod!(t, "Landroid/graphics/SurfaceTexture;", "postEventFromNative", "(Ljava/lang/ref/WeakReference;)V"); t.call(m, &[o])?; Ok(())
    });
}
#[derive(Default)]
struct Shown { layer: Option<Arc<Layer>>, size: (i32, i32), m: Option<sk::Matrix>, paint: Option<sk::Paint> }
/// То, что `TextureView` вставляет в рисунок окна.
#[derive(Default)]
pub struct View(Mutex<Shown>);
unsafe impl Send for View {}
unsafe impl Sync for View {}
impl View {
    fn layer(&self) -> Option<Arc<Layer>> { self.0.lock().unwrap().layer.clone() }
    pub fn draw(&self, c: &sk::Canvas) {
        let Some(i) = self.layer().and_then(|l| l.image()) else { return }; let s = self.0.lock().unwrap(); let r = sk::Rect::from_wh(s.size.0 as f32, s.size.1 as f32);
        c.save(); c.clip_rect(r, None, false); if let Some(m) = &s.m { c.concat(m); } c.draw_image_rect_with_sampling_options(&i, None, r, sampling(true), s.paint.as_ref().unwrap_or(&sk::Paint::default())); c.restore();
    }
}
/// Матрица 4×4 на `n` столбцов.
fn mul(t: &mut Thread, a: A, n: usize) -> R<u64> {
    if a.r(0) == 0 || a.r(2) == 0 || a.r(4) == 0 { return Err(t.throw("Ljava/lang/IllegalArgumentException;", "null array")) }
    let get = |r: Ref, at: i32, n: usize| crate::natives::array::<f32>(r).get(at.max(0) as usize..).filter(|s| at >= 0 && s.len() >= n).map(|s| s[..n].to_vec());
    let (Some(l), Some(r), Some(_)) = (get(a.r(2), a.i(3), 16), get(a.r(4), a.i(5), n * 4), get(a.r(0), a.i(1), n * 4)) else { return Err(t.throw("Ljava/lang/IllegalArgumentException;", "length - offset < n")) };
    let o = &mut crate::thread::array_mut::<f32>(a.r(0))[a.u(1)..]; for c in 0..n { for k in 0..4 { o[c * 4 + k] = (0..4).map(|i| l[i * 4 + k] * r[c * 4 + i]).sum(); } } Ok(0)
}
