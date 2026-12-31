//! Мелочи графики и системы: Interpolator, Camera, Picture, ObjectAnimator, датчики, GraphicBuffer.
use super::{geom::*, *};
use crate::{class::{of_mirror, Method}, gfx::*, heap, joff};
use skia_safe::{self as sk, Matrix, M44, V3};
use std::sync::Arc;

// ---- старый Interpolator (полосы прокрутки, прокрутчики) ----
struct Keys { vals: usize, k: Vec<(i32, Vec<f32>, [f32; 4])>, repeat: f32, mirror: bool }
fn ks(a: A) -> &'static mut Keys { obj(a, 0) }
fn keys(v: i32, n: i32) -> Keys { Keys { vals: v.max(0) as usize, k: vec![(0, vec![], [0.; 4]); n.max(0) as usize], repeat: 1., mirror: false } }
fn bezier(c: &[f32; 4], x: f32) -> f32 {
    let f = |t: f32, a: f32, b: f32| { let u = 1. - t; 3. * u * u * t * a + 3. * u * t * t * b + t * t * t };
    let (mut l, mut h) = (0., 1.);
    for _ in 0..20 { let m = (l + h) / 2.; if f(m, c[0], c[2]) < x { l = m } else { h = m } }
    f((l + h) / 2., c[1], c[3])
}
fn time_values(k: &Keys, at: i32, out: &mut [f32]) -> u64 {
    let (Some(first), Some(last)) = (k.k.first(), k.k.last()) else { return 0 };
    let mut at = at;
    if k.repeat != 1. {
        let (start, len) = (first.0, last.0 - first.0);
        if len > 0 && at > start {
            let r = (at - start) as f32 / len as f32;
            let r = r.min(k.repeat);
            let (n, f) = (r.floor() as i32, r.fract());
            let (n, f) = if f == 0. && n > 0 { (n - 1, 1.) } else { (n, f) };
            at = start + ((if k.mirror && n & 1 == 1 { 1. - f } else { f }) * len as f32) as i32;
        }
    }
    let i = k.k.partition_point(|x| x.0 <= at);
    let put = |v: &[f32], out: &mut [f32]| for (o, v) in out.iter_mut().zip(v) { *o = *v; };
    if i == 0 { put(&first.1, out); return 1; }
    if i == k.k.len() { let end = last.0 == at; put(&last.1, out); return if end { 0 } else { 2 }; }
    let (p, n) = (&k.k[i - 1], &k.k[i]);
    let f = bezier(&p.2, (at - p.0) as f32 / (n.0 - p.0) as f32);
    for (o, (x, y)) in out.iter_mut().zip(p.1.iter().zip(&n.1)) { *o = x + (y - x) * f; }
    0
}
pub static INTERPOLATOR: Table = graphics!("Interpolator":
    "nativeConstructor(II)J" => |_, a| boxed(keys(a.i(0), a.i(1))), "nativeDestructor(J)V" => |_, a| { drop_box::<Keys>(a.j(0) as usize); Ok(0) }, "nativeReset(JII)V" => |_, a| { *ks(a) = keys(a.i(2), a.i(3)); Ok(0) }, "nativeSetRepeatMirror(JFZ)V" => |_, a| { ks(a).repeat = a.f(2); ks(a).mirror = a.b(3); Ok(0) },
    "nativeSetKeyFrame(JII[F[F)V" => |_, a| { let k = ks(a); let n = k.vals; if let Some(x) = k.k.get_mut(a.u(2)) { *x = (a.i(3), array::<f32>(a.r(4))[..n].to_vec(), if a.r(5) == 0 { [1. / 3., 0., 2. / 3., 1.] } else { array::<f32>(a.r(5))[..4].try_into().unwrap() }); } Ok(0) },
    "nativeTimeToValues(JI[F)I" => |_, a| { let mut none = []; let out: &mut [f32] = if a.r(3) == 0 { &mut none } else { array_mut(a.r(3)) }; Ok(time_values(ks(a), a.i(2), out)) },
);

// ---- Camera: повороты в объёме ----
struct Cam { st: Vec<M44>, loc: V3 }
fn cam(t: &mut Thread, a: A) -> R<&'static mut Cam> { let p: i64 = heap::get(a.r(0), joff!(t, "Landroid/graphics/Camera;", "native_instance", "J")); Ok(unsafe { &mut *(p as usize as *mut Cam) }) }
fn turn(c: &mut Cam, ax: V3, deg: f32) { if deg != 0. { c.st.last_mut().unwrap().pre_concat(&M44::rotate(ax, deg.to_radians())); } }
fn flat(c: &Cam) -> Matrix {
    let m = c.st.last().unwrap();
    let (u, v, o) = (m.map(1., 0., 0., 0.), m.map(0., -1., 0., 0.), m.map(0., 0., 0., 1.));
    let l = c.loc;
    let r = [V3::new(-l.z, 0., l.x), V3::new(0., l.z, l.y), V3::new(0., 0., 1.)];
    let d = V3::new(o.x - l.x, o.y - l.y, o.z - l.z);
    let dot = |a: V3, b: V3| a.x * b.x + a.y * b.y + a.z * b.z;
    let (u, v) = (V3::new(u.x, u.y, u.z), V3::new(v.x, v.y, v.z));
    let k = dot(d, r[2]);
    let mut x = Matrix::new_identity();
    x.set_9(&[dot(u, r[0]) / k, dot(v, r[0]) / k, dot(d, r[0]) / k, dot(u, r[1]) / k, dot(v, r[1]) / k, dot(d, r[1]) / k, dot(u, r[2]) / k, dot(v, r[2]) / k, 1.]);
    x
}
pub static CAMERA: Table = graphics!("Camera":
    "nativeConstructor()V" => |t, a| { let p = Box::into_raw(Box::new(Cam { st: vec![M44::new_identity()], loc: V3::new(0., 0., -576.) })) as i64; heap::put(a.r(0), joff!(t, "Landroid/graphics/Camera;", "native_instance", "J"), p); Ok(0) }, "nativeDestructor()V" => |t, a| { let c = cam(t, a)? as *mut Cam as usize; drop_box::<Cam>(c); heap::put(a.r(0), joff!(t, "Landroid/graphics/Camera;", "native_instance", "J"), 0i64); Ok(0) },
    "nativeApplyToCanvas(J)V" => |t, a| { let m = flat(cam(t, a)?); obj::<Cv>(a, 1).concat(m); Ok(0) }, "nativeGetMatrix(J)V" => |t, a| { let m = flat(cam(t, a)?); *mx(a, 1) = m; Ok(0) },
    "save()V" => |t, a| { let c = cam(t, a)?; let m = c.st.last().unwrap().clone(); c.st.push(m); Ok(0) }, "restore()V" => |t, a| { let c = cam(t, a)?; if c.st.len() > 1 { c.st.pop(); } Ok(0) }, "translate(FFF)V" => |t, a| { cam(t, a)?.st.last_mut().unwrap().pre_translate(a.f(1), a.f(2), a.f(3)); Ok(0) },
    "rotateX(F)V" => |t, a| { turn(cam(t, a)?, V3::new(1., 0., 0.), a.f(1)); Ok(0) }, "rotateY(F)V" => |t, a| { turn(cam(t, a)?, V3::new(0., -1., 0.), a.f(1)); Ok(0) }, "rotateZ(F)V" => |t, a| { turn(cam(t, a)?, V3::new(0., 0., 1.), a.f(1)); Ok(0) },
    "rotate(FFF)V" => |t, a| { let c = cam(t, a)?; turn(c, V3::new(1., 0., 0.), a.f(1)); turn(c, V3::new(0., -1., 0.), a.f(2)); turn(c, V3::new(0., 0., 1.), a.f(3)); Ok(0) },
    "setLocation(FFF)V" => |t, a| { cam(t, a)?.loc = V3::new(a.f(1) * 72., a.f(2) * 72., a.f(3) * 72.); Ok(0) }, "getLocationX()F" => |t, a| fl(cam(t, a)?.loc.x / 72.), "getLocationY()F" => |t, a| fl(cam(t, a)?.loc.y / 72.), "getLocationZ()F" => |t, a| fl(cam(t, a)?.loc.z / 72.),
    "dotWithNormal(FFF)F" => |t, a| { let n = cam(t, a)?.st.last().unwrap().map(0., 0., -1., 0.); fl(n.x * a.f(1) + n.y * a.f(2) + n.z * a.f(3)) },
);

// ---- Picture ----
struct Pic { w: i32, h: i32, list: Arc<List>, rec: usize }
fn pic(a: A, i: usize) -> &'static mut Pic { obj(a, i) }
pub static PICTURE: Table = graphics!("Picture":
    "nativeConstructor(J)J" => |_, a| boxed(opt::<Pic>(a, 0).map_or(Pic { w: 0, h: 0, list: Arc::default(), rec: 0 }, |p| Pic { w: p.w, h: p.h, list: p.list.clone(), rec: 0 })), "nativeDestructor(J)V" => |_, a| { drop_box::<Pic>(a.j(0) as usize); Ok(0) },
    "nativeBeginRecording(JII)J" => |_, a| { let p = pic(a, 0); p.w = a.i(2); p.h = a.i(3); let c = boxed(Cv::record(p.w, p.h))?; p.rec = c as usize; Ok(c) }, "nativeEndRecording(J)V" => |_, a| { let p = pic(a, 0); if p.rec != 0 { p.list = Arc::new(unsafe { &mut *(p.rec as *mut Cv) }.finish()); p.rec = 0; } Ok(0) },
    "nativeGetWidth(J)I" => |_, a| Ok(pic(a, 0).w as u64), "nativeGetHeight(J)I" => |_, a| Ok(pic(a, 0).h as u64), "nativeDraw(JJ)V" => |_, a| { let l = pic(a, 2).list.clone(); obj::<Cv>(a, 0).op(move |c| draw_list(c, &l, &Light::default())); Ok(0) },
);

// ---- ObjectAnimator зовёт сеттеры напрямую ----
/// `prefix(F)V` у класса или предка.
fn setter(t: &mut Thread, a: A, sig: &str) -> R<u64> {
    let (mut c, n, want) = (Some(of_mirror(a.r(0))), text(a.r(1)), crate::class::sym(sig.as_bytes()));
    while let Some(k) = c { if let Some(m) = k.methods.iter().find(|m| m.name_str() == n && m.sig == want && !m.is_static()) { return Ok(m as *const Method as u64); } c = k.sup; }
    let _ = t;
    Ok(0)
}
fn send(t: &mut Thread, a: A, v: &[u32]) -> R<u64> { let m = unsafe { &*(a.j(1) as usize as *const Method) }; let mut x = vec![a.r(0)]; x.extend_from_slice(v); t.call_virtual(m, &x)?; Ok(0) }
fn many(t: &mut Thread, a: A, c: &str) -> R<u64> { let s = format!("({})V", c.repeat(a.u(2))); setter(t, a, &s) }
pub static ANIMATED: Table = &[
    ("Landroid/animation/PropertyValuesHolder;->nGetIntMethod(Ljava/lang/Class;Ljava/lang/String;)J", |t, a| setter(t, a, "(I)V")), ("Landroid/animation/PropertyValuesHolder;->nGetFloatMethod(Ljava/lang/Class;Ljava/lang/String;)J", |t, a| setter(t, a, "(F)V")), ("Landroid/animation/PropertyValuesHolder;->nGetMultipleIntMethod(Ljava/lang/Class;Ljava/lang/String;I)J", |t, a| many(t, a, "I")), ("Landroid/animation/PropertyValuesHolder;->nGetMultipleFloatMethod(Ljava/lang/Class;Ljava/lang/String;I)J", |t, a| many(t, a, "F")),
    ("Landroid/animation/PropertyValuesHolder;->nCallIntMethod(Ljava/lang/Object;JI)V", |t, a| send(t, a, &[a.r(3)])), ("Landroid/animation/PropertyValuesHolder;->nCallFloatMethod(Ljava/lang/Object;JF)V", |t, a| send(t, a, &[a.r(3)])), ("Landroid/animation/PropertyValuesHolder;->nCallTwoIntMethod(Ljava/lang/Object;JII)V", |t, a| send(t, a, &[a.r(3), a.r(4)])), ("Landroid/animation/PropertyValuesHolder;->nCallTwoFloatMethod(Ljava/lang/Object;JFF)V", |t, a| send(t, a, &[a.r(3), a.r(4)])),
    ("Landroid/animation/PropertyValuesHolder;->nCallFourIntMethod(Ljava/lang/Object;JIIII)V", |t, a| send(t, a, &[a.r(3), a.r(4), a.r(5), a.r(6)])), ("Landroid/animation/PropertyValuesHolder;->nCallFourFloatMethod(Ljava/lang/Object;JFFFF)V", |t, a| send(t, a, &[a.r(3), a.r(4), a.r(5), a.r(6)])), ("Landroid/animation/PropertyValuesHolder;->nCallMultipleIntMethod(Ljava/lang/Object;J[I)V", |t, a| { let v = array::<u32>(a.r(3)).to_vec(); send(t, a, &v) }), ("Landroid/animation/PropertyValuesHolder;->nCallMultipleFloatMethod(Ljava/lang/Object;J[F)V", |t, a| { let v = array::<u32>(a.r(3)).to_vec(); send(t, a, &v) }),
    // датчиков на компьютере нет: список пуст
    ("Landroid/hardware/SystemSensorManager;->nativeClassInit()V", nop_g), ("Landroid/hardware/SystemSensorManager;->nativeCreate(Ljava/lang/String;)J", |_, _| Ok(1)), ("Landroid/hardware/SystemSensorManager;->nativeGetSensorAtIndex(JLandroid/hardware/Sensor;I)Z", nop_g), ("Landroid/hardware/SystemSensorManager;->nativeGetDynamicSensors(JLjava/util/List;)V", nop_g), ("Landroid/hardware/SystemSensorManager;->nativeIsDataInjectionEnabled(J)Z", nop_g),
    ("Landroid/hardware/HardwareBuffer;->nIsSupported(IIIIJ)Z", nop_g), ("Landroid/app/Activity;->getDlWarning()Ljava/lang/String;", nop_g), ("Landroid/net/NetworkUtils;->getDnsNetwork()Landroid/net/Network;", nop_g),
    // статистика системе не нужна
    ("Landroid/util/StatsLog;->writeImpl([BII)V", nop_g),
    ("Landroid/os/MemoryFile;->native_pin(Ljava/io/FileDescriptor;Z)Z", nop_g),
    ("Landroid/text/AndroidCharacter;->getEastAsianWidth(C)I", |_, a| Ok(if matches!(a.r(0), 0x1100..=0x115f | 0x2e80..=0x9fff | 0xac00..=0xd7a3 | 0xf900..=0xfaff | 0xff00..=0xff60) { 5 } else { 0 })),
];

// ---- кусок большой картинки ----
fn big(b: Vec<u8>, t: &mut Thread) -> R<u64> { let Some(p) = super::bitmap::Pic::open(&b) else { return Err(t.throw("Ljava/io/IOException;", "Image format not supported")) }; let q = two(boxed(p)? as i64); Ok(new_with(t, "Landroid/graphics/BitmapRegionDecoder;", "(J)V", &q)? as u64) }
pub static REGIONS: Table = graphics!("BitmapRegionDecoder":
    "nativeNewInstance([BIIZ)Landroid/graphics/BitmapRegionDecoder;" => |t, a| { let b = array::<u8>(a.r(0))[a.u(1)..a.u(1) + a.u(2)].to_vec(); big(b, t) }, "nativeNewInstance(Ljava/io/InputStream;[BZ)Landroid/graphics/BitmapRegionDecoder;" => |t, a| { let b = super::bitmap::drain(t, a.r(0), a.r(1))?; big(b, t) }, "nativeNewInstance(JZ)Landroid/graphics/BitmapRegionDecoder;" => |t, a| big(res::asset_bytes(a, 0).to_vec(), t),
    "nativeGetWidth(J)I" => |_, a| Ok(obj::<super::bitmap::Pic>(a, 0).w as u64), "nativeGetHeight(J)I" => |_, a| Ok(obj::<super::bitmap::Pic>(a, 0).h as u64), "nativeClean(J)V" => |_, a| { drop_box::<super::bitmap::Pic>(a.j(0) as usize); Ok(0) },
    "nativeDecodeRegion(JIIIILandroid/graphics/BitmapFactory$Options;JJ)Landroid/graphics/Bitmap;" => |t, a| {
        let p = obj::<super::bitmap::Pic>(a, 0);
        let k = if a.r(6) == 0 { 1 } else { heap::get::<i32>(a.r(6), joff!(t, "Landroid/graphics/BitmapFactory$Options;", "inSampleSize", "I")).max(1) };
        let (w, h) = (p.w, p.h);
        let Some(mut full) = p.decode(w, h, 5, true) else { return Ok(0) };
        let r = sk::Rect::from_xywh(a.i(2) as f32, a.i(3) as f32, a.i(4) as f32, a.i(5) as f32);
        let mut o = Bm::new((a.i(4) / k).max(1), (a.i(5) / k).max(1), 5, None, true);
        let (i, d) = (full.image(), sk::Rect::from_iwh(a.i(4) / k, a.i(5) / k));
        Cv::bitmap(Some(&mut o)).op(move |c| { c.draw_image_rect_with_sampling_options(&i, Some((&r, sk::canvas::SrcRectConstraint::Strict)), d, sampling(true), &sk::Paint::default()); });
        let d = super::bitmap::density(t)?;
        super::bitmap::java(t, o, d, 0)
    },
);

// ---- звук: сведения о системе. Кодеки и проигрывание — `media` ----
fn next_id(_: &mut Thread, _: A) -> R<u64> { static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1); Ok(N.fetch_add(8, std::sync::atomic::Ordering::Relaxed) as u64) }
pub static MEDIA: Table = &[
    ("Landroid/media/AudioSystem;->native_get_FCC_8()I", |_, _| Ok(8)), ("Landroid/media/AudioSystem;->newAudioSessionId()I", next_id), ("Landroid/media/AudioSystem;->newAudioPlayerId()I", next_id), ("Landroid/media/AudioSystem;->newAudioRecorderId()I", next_id),
    ("Landroid/media/AudioSystem;->getPrimaryOutputSamplingRate()I", |_, _| Ok(48000)), ("Landroid/media/AudioSystem;->getPrimaryOutputFrameCount()I", |_, _| Ok(1024)), ("Landroid/media/AudioSystem;->getMasterVolume()F", |_, _| fl(1.0)),
    ("Landroid/media/AudioSystem;->getParameters(Ljava/lang/String;)Ljava/lang/String;", |t, _| Ok(t.string("")? as u64)),
    ("Landroid/media/AudioRecord;->native_setup(Ljava/lang/Object;Ljava/lang/Object;[IIIII[ILjava/lang/String;J)I", |_, _| Ok(-20i32 as u32 as u64)), ("Landroid/media/AudioRecord;->native_get_min_buff_size(III)I", |_, _| Ok(-1i32 as u32 as u64)),
    // микрофона и камеры у приложений нет: запись честно не начинается
    ("Landroid/media/MediaRecorder;->_prepare()V", |t, _| Err(t.throw("Ljava/io/IOException;", "prepare failed."))), ("Landroid/media/MediaRecorder;->start()V", |t, _| Err(t.throw("Ljava/lang/IllegalStateException;", "start failed: -38"))), ("Landroid/hardware/Camera;->getNumberOfCameras()I", |_, _| Ok(0)),
    ("Landroid/media/MediaDrm;->native_setup(Ljava/lang/Object;[BLjava/lang/String;)V", |t, _| Err(t.throw("Landroid/media/UnsupportedSchemeException;", "Failed to instantiate drm object."))),
];
