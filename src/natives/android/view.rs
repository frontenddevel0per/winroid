//! Поверхности, кадры по таймеру, касания и клавиши.
use super::{geom::*, looper::Looper, node::*, *};
use crate::{gc, gfx::{Bm, Cv, Layer}, heap, jmethod, joff, screen};
use std::{collections::HashMap, sync::{atomic::{AtomicBool, AtomicU32}, Arc, Mutex}, time::{Duration, Instant}};

macro_rules! view { ($c:literal: $($n:literal => $f:expr),* $(,)?) => { &[$((concat!("Landroid/view/", $c, ";->", $n), { let f: Native = $f; f })),*] as Table }; }
fn give_layer(a: A, i: usize) -> R<u64> { if a.j(i) == 0 { return Ok(0); } give(arc::<Layer>(a, i)) }
fn free_layer(a: A, i: usize) -> R<u64> { drop_arc::<Layer>(a.j(i) as usize); Ok(0) }
fn ly(a: A, i: usize) -> &'static Layer { unsafe { &*(a.j(i) as usize as *const Layer) } }

/// Изменение места слоя — вместе со всей пачкой.
fn geo(a: A, f: impl FnOnce(&mut crate::gfx::Geo) + Send + 'static) -> R<u64> { let l = arc::<Layer>(a, 2); tx(a).0.push(Box::new(move || f(&mut l.geo.lock().unwrap()))); Ok(0) }
/// Отложенные изменения поверхностей.
#[derive(Default)]
struct Tx(Vec<Box<dyn FnOnce() + Send>>);
fn tx(a: A) -> &'static mut Tx { obj(a, 0) }
pub static CONTROL: Table = view!("SurfaceControl":
    "nativeCreate(Landroid/view/SurfaceSession;Ljava/lang/String;IIIIJLandroid/os/Parcel;)J" => |_, a| { let l = Layer::new(text(a.r(1)), a.i(2), a.i(3)); if a.j(6) != 0 { l.attach(Some(&arc::<Layer>(a, 6))); } l.geo.lock().unwrap().hidden = a.i(5) & 4 != 0; give(l) }, "nativeCopyFromSurfaceControl(J)J" => |_, a| give_layer(a, 0), "nativeMirrorSurface(J)J" => |_, a| give_layer(a, 0), "nativeRelease(J)V" => |_, a| free_layer(a, 0), "nativeDisconnect(J)V" => nop_g, "nativeGetHandle(J)J" => |_, a| Ok(a.j(0) as u64),
    "nativeCreateTransaction()J" => |_, _| boxed(Tx::default()), "nativeGetNativeTransactionFinalizer()J" => |_, _| finalizer::<Tx>(), "nativeApplyTransaction(JZ)V" => |_, a| { for f in std::mem::take(&mut tx(a).0) { f(); } screen::changed(); Ok(0) }, "nativeMergeTransaction(JJ)V" => |_, a| { let mut o = std::mem::take(&mut obj::<Tx>(a, 2).0); tx(a).0.append(&mut o); Ok(0) },
    "nativeSetSize(JJII)V" => |_, a| { let (l, w, h) = (arc::<Layer>(a, 2), a.i(4), a.i(5)); tx(a).0.push(Box::new(move || { let mut s = l.s.lock().unwrap(); s.w = w; s.h = h; })); Ok(0) },
    "nativeSetPosition(JJFF)V" => |_, a| { let p = (a.f(4), a.f(5)); geo(a, move |g| g.at = p) }, "nativeSetMatrix(JJFFFF)V" => |_, a| { let m = [a.f(4), a.f(5), a.f(6), a.f(7)]; geo(a, move |g| g.m = m) }, "nativeSetLayer(JJI)V" => |_, a| { let z = a.i(4); geo(a, move |g| g.z = z) }, "nativeSetAlpha(JJF)V" => |_, a| { let v = a.f(4); geo(a, move |g| g.alpha = v) },
    "nativeSetFlags(JJII)V" => |_, a| { let (f, m) = (a.i(4), a.i(5)); geo(a, move |g| if m & 1 != 0 { g.hidden = f & 1 != 0 }) }, "nativeSetWindowCrop(JJIIII)V" => |_, a| { let r = skia_safe::IRect::new(a.i(4), a.i(5), a.i(6), a.i(7)); geo(a, move |g| g.crop = (!r.is_empty()).then_some(r)) },
    "nativeSetRelativeLayer(JJJI)V" => |_, a| { let (l, u, z) = (arc::<Layer>(a, 2), (a.j(4) != 0).then(|| arc::<Layer>(a, 4)), a.i(6)); tx(a).0.push(Box::new(move || { l.attach(u.as_ref()); l.geo.lock().unwrap().z = z; })); Ok(0) },
    "nativeReparent(JJJ)V" => |_, a| { let (l, u) = (arc::<Layer>(a, 2), (a.j(4) != 0).then(|| arc::<Layer>(a, 4))); tx(a).0.push(Box::new(move || l.attach(u.as_ref()))); Ok(0) },
    "nativeGetPhysicalDisplayIds()[J" => |t, _| { let r = t.array_of("J", 1)?; Ok(r as u64) },
);
pub static SURFACE: Table = view!("Surface":
    "nativeCreateFromSurfaceControl(J)J" => |_, a| give_layer(a, 0), "nativeGetFromSurfaceControl(JJ)J" => |_, a| if a.j(0) == a.j(2) { Ok(a.j(0) as u64) } else { give_layer(a, 2) }, "nativeRelease(J)V" => |_, a| free_layer(a, 0), "nativeIsValid(J)Z" => |_, a| yes(a.j(0) != 0), "nativeIsConsumerRunningBehind(J)Z" => nop_g, "nativeAllocateBuffers(J)V" => nop_g,
    "nativeGetWidth(J)I" => |_, a| Ok(ly(a, 0).s.lock().unwrap().w as u64), "nativeGetHeight(J)I" => |_, a| Ok(ly(a, 0).s.lock().unwrap().h as u64), "nativeGetNextFrameNumber(J)J" => |_, a| Ok(ly(a, 0).s.lock().unwrap().frames + 1), "nativeForceScopedDisconnect(J)I" => nop_g, "nativeSetScalingMode(JI)I" => nop_g, "nativeSetFrameRate(JFI)I" => nop_g, "nativeSetSharedBufferModeEnabled(JZ)I" => nop_g, "nativeSetAutoRefreshEnabled(JZ)I" => nop_g,
    "nativeLockCanvas(JLandroid/graphics/Canvas;Landroid/graphics/Rect;)J" => |t, a| { lock(t, a)?; give_layer(a, 0) }, "nativeUnlockCanvasAndPost(JLandroid/graphics/Canvas;)V" => unlock,
);
/// Холст процессора поверх слоя `a.j(0)`.
pub fn lock(t: &mut Thread, a: A) -> R<()> {
    let mut s = ly(a, 0).s.lock().unwrap();
    let (w, h) = s.buf.unwrap_or((s.w, s.h));
    if s.canvas.as_ref().is_none_or(|b| (b.info.width(), b.info.height()) != (w, h)) { s.canvas = Some(Box::new(Bm::new(w, h, 5, None, true))); }
    let c: i64 = heap::get(a.r(2), joff!(t, "Landroid/graphics/BaseCanvas;", "mNativeCanvasWrapper", "J"));
    unsafe { *(c as usize as *mut Cv) = Cv::bitmap(s.canvas.as_deref_mut()); }
    if a.r(3) != 0 { put_rect(t, a.r(3), skia_safe::IRect::from_wh(w, h))?; } Ok(())
}
pub fn unlock(t: &mut Thread, a: A) -> R<u64> {
    let c: i64 = heap::get(a.r(2), joff!(t, "Landroid/graphics/BaseCanvas;", "mNativeCanvasWrapper", "J"));
    unsafe { *(c as usize as *mut Cv) = Cv::bitmap(None); } crate::arm::libs::post(ly(a, 0)); Ok(0)
}

// ---- кадры ----
struct Vsync { target: u32, looper: Arc<Looper>, waiting: Arc<AtomicBool>, dead: Arc<AtomicBool> }
static FRAME: AtomicU32 = AtomicU32::new(0);
pub static VSYNC: Table = view!("DisplayEventReceiver":
    "nativeInit(Ljava/lang/ref/WeakReference;Landroid/os/MessageQueue;II)J" => |_, a| boxed(Vsync { target: gc::global(a.r(0)), looper: Looper::mine(), waiting: Arc::default(), dead: Arc::default() }),
    "nativeDispose(J)V" => |_, a| { let v = unsafe { Box::from_raw(a.j(0) as usize as *mut Vsync) }; v.dead.store(true, SeqCst); Ok(0) },
    "nativeScheduleVsync(J)V" => |_, a| {
        let v = obj::<Vsync>(a, 0);
        if v.waiting.swap(true, SeqCst) { return Ok(0); }
        let now = (os::now_nanos() as u64);
        let tick = crate::fps::tick(); let next = (now / tick + 1) * tick;
        let (target, waiting, dead) = (v.target, v.waiting.clone(), v.dead.clone());
        v.looper.post(Instant::now() + Duration::from_nanos(next - now), move |t| {
            waiting.store(false, SeqCst);
            if dead.load(SeqCst) { gc::global_free(target); return Ok(()); }
            let g = jmethod!(t, "Ljava/lang/ref/Reference;", "get", "()Ljava/lang/Object;");
            let o = t.call(g, &[gc::global_get(target)])? as Ref;
            if o == 0 { return Ok(()); }
            let (at, id) = (two(next as i64), two(0));
            let m = jmethod!(t, "Landroid/view/DisplayEventReceiver;", "dispatchVsync", "(JJI)V");
            crate::fps::start(t.id); t.call(m, &[o, at[0], at[1], id[0], id[1], FRAME.fetch_add(1, Relaxed)])?;
            Ok(())
        });
        Ok(0)
    },
);

// ---- касания ----
const AXES: usize = 9;
#[derive(Clone, Default)]
pub struct Ev { device: i32, source: i32, display: i32, action: i32, button: i32, flags: i32, edge: i32, meta: i32, buttons: i32, class: i32, off: (f32, f32), prec: (f32, f32), cursor: (f32, f32), scroll: (f32, f32), down: i64, id: i32, who: Vec<(i32, i32)>, at: Vec<(i64, Vec<[f32; AXES]>)> }
fn ev(a: A) -> &'static mut Ev { obj(a, 0) }
macro_rules! coord { ($t:expr, $n:literal) => { joff!($t, "Landroid/view/MotionEvent$PointerCoords;", $n, "F") }; }
fn coords(t: &mut Thread) -> R<[usize; AXES]> { Ok([coord!(t, "x"), coord!(t, "y"), coord!(t, "pressure"), coord!(t, "size"), coord!(t, "touchMajor"), coord!(t, "touchMinor"), coord!(t, "toolMajor"), coord!(t, "toolMinor"), coord!(t, "orientation")]) }
fn read_coords(t: &mut Thread, arr: Ref, n: usize, off: (f32, f32)) -> R<Vec<[f32; AXES]>> {
    let k = coords(t)?;
    Ok(array::<Ref>(arr)[..n].iter().map(|&o| { let mut v: [f32; AXES] = k.map(|f| heap::get(o, f)); v[0] -= off.0; v[1] -= off.1; v }).collect())
}
fn sample(e: &Ev, h: i32) -> &(i64, Vec<[f32; AXES]>) { if h < 0 { e.at.last().unwrap() } else { &e.at[(h as usize).min(e.at.len() - 1)] } }
fn axis(e: &Ev, ax: i32, p: usize, h: i32, raw: bool) -> f32 { if ax == 9 { return e.scroll.1 } if ax == 10 { return e.scroll.0 } let Some(v) = sample(e, h).1.get(p).and_then(|c| c.get(ax as usize)) else { return 0. }; *v + if raw { 0. } else { match ax { 0 => e.off.0, 1 => e.off.1, _ => 0. } } }
fn event_id() -> i32 { static N: AtomicU32 = AtomicU32::new(1); N.fetch_add(1, Relaxed) as i32 }
macro_rules! gi { ($f:ident) => { |_, a| Ok(ev(a).$f as u32 as u64) }; }
macro_rules! si { ($f:ident) => { |_, a| { ev(a).$f = a.i(2); Ok(0) } }; }
pub static MOTION: Table = view!("MotionEvent":
    "nativeInitialize(JIIIIIIIIIFFFFJJI[Landroid/view/MotionEvent$PointerProperties;[Landroid/view/MotionEvent$PointerCoords;)J" => |t, a| {
        let n = a.u(19);
        let off = (a.f(11), a.f(12));
        let (pi, pt) = (joff!(t, "Landroid/view/MotionEvent$PointerProperties;", "id", "I"), joff!(t, "Landroid/view/MotionEvent$PointerProperties;", "toolType", "I"));
        let e = Ev { device: a.i(2), source: a.i(3), display: a.i(4), action: a.i(5), button: 0, scroll: (0., 0.), flags: a.i(6), edge: a.i(7), meta: a.i(8), buttons: a.i(9), class: a.i(10), off, prec: (a.f(13), a.f(14)), cursor: (f32::NAN, f32::NAN), down: a.j(15), id: event_id(), who: array::<Ref>(a.r(20))[..n].iter().map(|&o| (heap::get(o, pi), heap::get(o, pt))).collect(), at: vec![(a.j(17), read_coords(t, a.r(21), n, off)?)] };
        if a.j(0) == 0 { boxed(e) } else { *ev(a) = e; Ok(a.j(0) as u64) }
    },
    "nativeDispose(J)V" => |_, a| { drop_box::<Ev>(a.j(0) as usize); Ok(0) }, "nativeCopy(JJZ)J" => |_, a| { let mut e = obj::<Ev>(a, 2).clone(); if !a.b(4) { let l = e.at.pop().unwrap(); e.at = vec![l]; } if a.j(0) == 0 { boxed(e) } else { *ev(a) = e; Ok(a.j(0) as u64) } },
    "nativeAddBatch(JJ[Landroid/view/MotionEvent$PointerCoords;I)V" => |t, a| { let e = ev(a); let c = read_coords(t, a.r(4), e.who.len(), e.off)?; e.at.push((a.j(2), c)); e.meta |= a.i(5); Ok(0) },
    "nativeGetId(J)I" => gi!(id), "nativeGetDeviceId(J)I" => gi!(device), "nativeGetSource(J)I" => gi!(source), "nativeSetSource(JI)V" => si!(source), "nativeGetDisplayId(J)I" => gi!(display), "nativeSetDisplayId(JI)V" => si!(display), "nativeGetAction(J)I" => gi!(action), "nativeSetAction(JI)V" => si!(action), "nativeGetActionButton(J)I" => gi!(button), "nativeSetActionButton(JI)V" => si!(button), "nativeGetFlags(J)I" => gi!(flags), "nativeSetFlags(JI)V" => si!(flags), "nativeGetEdgeFlags(J)I" => gi!(edge), "nativeSetEdgeFlags(JI)V" => si!(edge), "nativeGetMetaState(J)I" => gi!(meta), "nativeGetButtonState(J)I" => gi!(buttons), "nativeSetButtonState(JI)V" => si!(buttons), "nativeGetClassification(J)I" => gi!(class),
    "nativeOffsetLocation(JFF)V" => |_, a| { let e = ev(a); e.off.0 += a.f(2); e.off.1 += a.f(3); Ok(0) }, "nativeGetXOffset(J)F" => |_, a| fl(ev(a).off.0), "nativeGetYOffset(J)F" => |_, a| fl(ev(a).off.1), "nativeGetXPrecision(J)F" => |_, a| fl(ev(a).prec.0), "nativeGetYPrecision(J)F" => |_, a| fl(ev(a).prec.1), "nativeGetXCursorPosition(J)F" => |_, a| fl(ev(a).cursor.0), "nativeGetYCursorPosition(J)F" => |_, a| fl(ev(a).cursor.1), "nativeSetCursorPosition(JFF)V" => |_, a| { ev(a).cursor = (a.f(2), a.f(3)); Ok(0) },
    "nativeGetDownTimeNanos(J)J" => |_, a| Ok(ev(a).down as u64), "nativeSetDownTimeNanos(JJ)V" => |_, a| { ev(a).down = a.j(2); Ok(0) }, "nativeGetPointerCount(J)I" => |_, a| Ok(ev(a).who.len() as u64), "nativeGetPointerId(JI)I" => |t, a| match ev(a).who.get(a.u(2)) { Some(w) => Ok(w.0 as u32 as u64), None => Err(iae(t, "pointerIndex out of range")) }, "nativeGetToolType(JI)I" => |t, a| match ev(a).who.get(a.u(2)) { Some(w) => Ok(w.1 as u64), None => Err(iae(t, "pointerIndex out of range")) }, "nativeFindPointerIndex(JI)I" => |_, a| Ok(ev(a).who.iter().position(|w| w.0 == a.i(2)).map_or(-1, |i| i as i32) as u32 as u64),
    "nativeGetHistorySize(J)I" => |_, a| Ok(ev(a).at.len() as u64 - 1), "nativeGetEventTimeNanos(JI)J" => |_, a| Ok(sample(ev(a), a.i(2)).0 as u64), "nativeGetAxisValue(JIII)F" => |t, a| { if a.u(3) >= ev(a).who.len() { return Err(iae(t, "pointerIndex out of range")); } fl(axis(ev(a), a.i(2), a.u(3), a.i(4), false)) }, "nativeGetRawAxisValue(JIII)F" => |t, a| { if a.u(3) >= ev(a).who.len() { return Err(iae(t, "pointerIndex out of range")); } fl(axis(ev(a), a.i(2), a.u(3), a.i(4), true)) },
    "nativeGetPointerCoords(JIILandroid/view/MotionEvent$PointerCoords;)V" => |t, a| { let k = coords(t)?; for (i, f) in k.into_iter().enumerate() { heap::put(a.r(4), f, axis(ev(a), i as i32, a.u(2), a.i(3), false)); } Ok(0) },
    "nativeGetPointerProperties(JILandroid/view/MotionEvent$PointerProperties;)V" => |t, a| { let w = ev(a).who[a.u(2)]; heap::put(a.r(3), joff!(t, "Landroid/view/MotionEvent$PointerProperties;", "id", "I"), w.0); heap::put(a.r(3), joff!(t, "Landroid/view/MotionEvent$PointerProperties;", "toolType", "I"), w.1); Ok(0) },
    "nativeIsTouchEvent(J)Z" => |_, a| yes(ev(a).source & 2 != 0 && ev(a).action & 255 <= 6), "nativeScale(JF)V" => |_, a| { let (e, k) = (ev(a), a.f(2)); e.off.0 *= k; e.off.1 *= k; for s in &mut e.at { for c in &mut s.1 { c[0] *= k; c[1] *= k; } } Ok(0) },
    "nativeTransform(JLandroid/graphics/Matrix;)V" => |t, a| { let e = ev(a); let p: i64 = heap::get(a.r(2), joff!(t, "Landroid/graphics/Matrix;", "native_instance", "J")); let m = unsafe { &*(p as usize as *const skia_safe::Matrix) }; let o = e.off; for s in &mut e.at { for c in &mut s.1 { let q = m.map_xy(c[0] + o.0, c[1] + o.1); c[0] = q.x - o.0; c[1] = q.y - o.1; } } Ok(0) },
    "nativeAxisToString(I)Ljava/lang/String;" => |t, a| Ok(match ["X", "Y", "PRESSURE", "SIZE", "TOUCH_MAJOR", "TOUCH_MINOR", "TOOL_MAJOR", "TOOL_MINOR", "ORIENTATION"].get(a.u(0)) { Some(s) => t.string(s)?, None => 0 } as u64), "nativeAxisFromString(Ljava/lang/String;)I" => |_, _| Ok(u32::MAX as u64),
);
pub static KEYS: Table = view!("KeyEvent": "nativeNextId()I" => |_, _| Ok(event_id() as u64), "nativeKeyCodeToString(I)Ljava/lang/String;" => nop_g, "nativeKeyCodeFromString(Ljava/lang/String;)I" => nop_g);

/// Скорость пальца: парабола по точкам за последние 100 мс.
#[derive(Default)]
struct Speed { pts: HashMap<i32, Vec<(i64, f32, f32)>>, v: HashMap<i32, (f32, f32)>, last: i64 }
fn slope(p: &[(i64, f32)]) -> f32 {
    let n = p.len();
    if n < 2 { return 0.; }
    let end = p[n - 1].0;
    let (mut s, mut b) = ([0f64; 5], [0f64; 3]);
    for &(t, x) in p { let t = (t - end) as f64 / 1e9; let mut q = 1.; for (i, v) in s.iter_mut().enumerate() { *v += q; if i < 3 { b[i] += q * x as f64; } q *= t; } }
    if n == 2 { let d = s[0] * s[2] - s[1] * s[1]; return if d.abs() < 1e-18 { 0. } else { ((s[0] * b[1] - s[1] * b[0]) / d) as f32 }; }
    let det = |m: [[f64; 3]; 3]| m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0]) + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    let d = det([[s[0], s[1], s[2]], [s[1], s[2], s[3]], [s[2], s[3], s[4]]]);
    if d.abs() < 1e-24 { return 0.; }
    (det([[s[0], b[0], s[2]], [s[1], b[1], s[3]], [s[2], b[2], s[4]]]) / d) as f32
}
pub static VELOCITY: Table = view!("VelocityTracker":
    "nativeInitialize(Ljava/lang/String;)J" => |_, _| boxed(Speed::default()), "nativeDispose(J)V" => |_, a| { drop_box::<Speed>(a.j(0) as usize); Ok(0) }, "nativeClear(J)V" => |_, a| { *obj::<Speed>(a, 0) = Speed::default(); Ok(0) },
    "nativeAddMovement(JLandroid/view/MotionEvent;)V" => |t, a| {
        let p: i64 = heap::get(a.r(2), joff!(t, "Landroid/view/MotionEvent;", "mNativePtr", "J"));
        let (s, e) = (obj::<Speed>(a, 0), unsafe { &*(p as usize as *const Ev) });
        match e.action & 255 { 0 => *s = Speed::default(), 5 => { let i = (e.action >> 8 & 255) as usize; if let Some(w) = e.who.get(i) { s.pts.remove(&w.0); } } 2 => {} _ => return Ok(0) }
        for (at, c) in &e.at { if at - s.last > 40_000_000 { s.pts.clear(); } s.last = *at; for (w, c) in e.who.iter().zip(c) { let v = s.pts.entry(w.0).or_default(); v.push((*at, c[0], c[1])); if v.len() > 20 { v.remove(0); } } }
        Ok(0)
    },
    "nativeComputeCurrentVelocity(JIF)V" => |_, a| {
        let s = obj::<Speed>(a, 0);
        let (k, max) = (a.i(2) as f32 / 1000., a.f(3));
        s.v = s.pts.iter().map(|(&id, p)| { let from = p.last().unwrap().0 - 100_000_000; let q: Vec<_> = p.iter().filter(|x| x.0 >= from).collect(); let f = |i: usize| (slope(&q.iter().map(|x| (x.0, if i == 0 { x.1 } else { x.2 })).collect::<Vec<_>>()) * k).clamp(-max, max); (id, (f(0), f(1))) }).collect();
        Ok(0)
    },
    "nativeGetXVelocity(JI)F" => |_, a| fl(vel(a).0), "nativeGetYVelocity(JI)F" => |_, a| fl(vel(a).1), "nativeGetEstimator(JILandroid/view/VelocityTracker$Estimator;)Z" => nop_g,
);
fn vel(a: A) -> (f32, f32) { let s = obj::<Speed>(a, 0); let id = if a.i(2) == -1 { s.pts.keys().min().copied().unwrap_or(0) } else { a.i(2) }; s.v.get(&id).copied().unwrap_or((0., 0.)) }

/// Кто слушает касания окна: номер окна → приёмник.
static LISTEN: Mutex<Option<HashMap<i32, (u32, Arc<Looper>)>>> = Mutex::new(None);
pub static CHANNEL: Table = view!("InputChannel": "nativeDispose(Z)V" => nop_g, "nativeRelease()V" => nop_g, "nativeGetName()Ljava/lang/String;" => |t, _| Ok(t.string("window")? as u64), "nativeGetToken()Landroid/os/IBinder;" => nop_g, "nativeDup(Landroid/view/InputChannel;)V" => |t, a| { let f = joff!(t, "Landroid/view/InputChannel;", "mPtr", "J"); heap::put(a.r(1), f, heap::get::<i64>(a.r(0), f)); Ok(0) }, "nativeTransferTo(Landroid/view/InputChannel;)V" => |t, a| { let f = joff!(t, "Landroid/view/InputChannel;", "mPtr", "J"); heap::put(a.r(1), f, heap::get::<i64>(a.r(0), f)); heap::put(a.r(0), f, 0i64); Ok(0) });
pub static RECEIVER: Table = view!("InputEventReceiver":
    "nativeInit(Ljava/lang/ref/WeakReference;Landroid/view/InputChannel;Landroid/os/MessageQueue;)J" => |t, a| { let id: i64 = heap::get(a.r(1), joff!(t, "Landroid/view/InputChannel;", "mPtr", "J")); LISTEN.lock().unwrap().get_or_insert_with(HashMap::new).insert(id as i32, (gc::global(a.r(0)), Looper::mine())); Ok(id as u64) },
    "nativeDispose(J)V" => |_, a| { if let Some((g, _)) = LISTEN.lock().unwrap().as_mut().and_then(|m| m.remove(&a.i(0))) { gc::global_free(g); } Ok(0) }, "nativeFinishInputEvent(JIZ)V" => nop_g, "nativeConsumeBatchedInputEvents(JJ)Z" => nop_g,
);
/// Передать событие окну: `make` создаёт его уже на потоке приложения.
fn dispatch(win: i32, make: impl FnOnce(&mut Thread) -> R<Ref> + Send + 'static) { post(win, move |t| { moves(t, win)?; deliver(t, win, make) }); }
fn deliver(t: &mut Thread, win: i32, make: impl FnOnce(&mut Thread) -> R<Ref>) -> R<()> {
    let Some(g) = LISTEN.lock().unwrap().as_ref().and_then(|m| m.get(&win).map(|x| x.0)) else { return Ok(()) };
    let r = gc::global_get(g);
    let m = jmethod!(t, "Ljava/lang/ref/Reference;", "get", "()Ljava/lang/Object;");
    let o = t.call(m, &[r])? as Ref;
    if o == 0 { return Ok(()); }
    let e = make(t)?;
    let m = jmethod!(t, "Landroid/view/InputEventReceiver;", "dispatchInputEvent", "(ILandroid/view/InputEvent;)V");
    t.call(m, &[o, event_id() as u32, e])?;
    Ok(())
}
/// Движения пальца, которых приложение ещё не видело. Мышь шлёт их сотнями в секунду; как и Android, отдаём одним событием на кадр, а
/// промежуточные точки — его историей (по ней считают скорость броска).
static MOVES: Mutex<Option<HashMap<i32, Ev>>> = Mutex::new(None);
fn moves(t: &mut Thread, win: i32) -> R<()> { let e = MOVES.lock().unwrap().as_mut().and_then(|m| m.remove(&win)); match e { Some(e) => deliver(t, win, |t| motion(t, e)), None => Ok(()) } }
/// Палец: 0 — нажал, 1 — отпустил, 2 — ведёт, 3 — отмена. Точка — от угла экрана.
pub fn touch(win: i32, action: i32, x: f32, y: f32, origin: (f32, f32), down: i64) {
    let now = (os::now_nanos() as u64) as i64;
    let e = Ev { device: 1, source: 0x1002, action, off: (-origin.0, -origin.1), prec: (1., 1.), cursor: (f32::NAN, f32::NAN), down, id: event_id(), who: vec![(0, 1)], at: vec![(now, vec![[x, y, if action == 1 { 0. } else { 1. }, 0.02, 8., 8., 8., 8., 0.]])], ..Default::default() };
    if action != 2 { return dispatch(win, move |t| motion(t, e)) }
    { let mut g = MOVES.lock().unwrap(); let m = g.get_or_insert_with(HashMap::new); if let Some(p) = m.get_mut(&win) { if p.down == e.down && p.at.len() < 64 { p.at.extend(e.at); return } } m.insert(win, e); }
    let Some(l) = LISTEN.lock().unwrap().as_ref().and_then(|m| m.get(&win).map(|x| x.1.clone())) else { MOVES.lock().unwrap().as_mut().unwrap().remove(&win); return };
    let (now, tick) = (now as u64, crate::fps::tick()); l.post(Instant::now() + Duration::from_nanos(tick - now % tick), move |t| moves(t, win));
}
/// Колесо мыши: сколько щелчков вбок и вверх.
pub fn wheel(win: i32, x: f32, y: f32, origin: (f32, f32), scroll: (f32, f32)) {
    let now = os::now_nanos() as i64;
    dispatch(win, move |t| motion(t, Ev { device: 2, source: 0x2002, action: 8, off: (-origin.0, -origin.1), prec: (1., 1.), cursor: (x, y), scroll, down: now, id: event_id(), who: vec![(0, 3)], at: vec![(now, vec![[x, y, 0., 0., 0., 0., 0., 0., 0.]])], ..Default::default() }));
}
fn motion(t: &mut Thread, e: Ev) -> R<Ref> {
    let m = jmethod!(t, "Landroid/view/MotionEvent;", "obtain", "()Landroid/view/MotionEvent;");
    let o = t.call(m, &[])? as Ref; let f = joff!(t, "Landroid/view/MotionEvent;", "mNativePtr", "J"); let p: i64 = heap::get(o, f);
    if p == 0 { heap::put(o, f, Box::into_raw(Box::new(e)) as i64); } else { unsafe { *(p as usize as *mut Ev) = e; } }
    Ok(o)
}
/// Выполнить на главном потоке приложения (потоке окна).
pub fn post(win: i32, f: impl FnOnce(&mut Thread) -> R<()> + Send + 'static) -> bool {
    let Some(l) = LISTEN.lock().unwrap().as_ref().and_then(|m| m.get(&win).map(|x| x.1.clone())) else { return false }; l.post(Instant::now(), f); true
}
/// Набранный текст — в поле с фокусом.
pub fn typed(win: i32, s: String) {
    let Some(l) = LISTEN.lock().unwrap().as_ref().and_then(|m| m.get(&win).map(|x| x.1.clone())) else { return };
    l.post(Instant::now(), move |t| { let s = t.string(&s)?; let m = jmethod!(t, "Ldroid/Misc$Ime;", "type", "(Ljava/lang/String;)V"); t.call(m, &[s])?; Ok(()) });
}
/// Клавиша: действие 0 — вниз, 1 — вверх.
pub fn key(win: i32, action: i32, code: i32, meta: i32) {
    let now = (os::now_nanos() as u64) as i64 / 1_000_000;
    dispatch(win, move |t| {
        let m = jmethod!(t, "Landroid/view/KeyEvent;", "obtain", "(JJIIIIIIIIILjava/lang/String;)Landroid/view/KeyEvent;");
        let n = two(now);
        // downTime, eventTime, action, code, repeat, meta, device, scan, flags, source, display
        Ok(t.call(m, &[n[0], n[1], n[0], n[1], action as u32, code as u32, 0, meta as u32, -1i32 as u32, 0, 0x48, 0x101, 0, 0])? as Ref)
    });
}
pub static OURS: Table = &[
    ("Ldroid/Wm;->channel(Landroid/view/InputChannel;I)V", |t, a| { heap::put(a.r(0), joff!(t, "Landroid/view/InputChannel;", "mPtr", "J"), a.i(1) as i64); Ok(0) }),
    ("Ldroid/Wm;->window(IJJZIIIIIIFIIII)V", |_, a| { let l = (a.j(3) != 0).then(|| arc::<Layer>(a, 3)); if let Some(l) = &l { let mut s = l.s.lock().unwrap(); s.w = a.i(15); s.h = a.i(16); } screen::window(a.i(0), l.map(|layer| screen::Win { layer, z: a.j(1), shown: a.b(5), at: (a.i(6), a.i(7), a.i(8), a.i(9)), kind: a.i(10), flags: a.i(11), dim: a.f(12), pic: (a.i(13), a.i(14)) })); Ok(0) }),
    ("Ldroid/Share;->dark(II)Z", |t, a| yes(t.safe(|| screen::dark(a.i(0), a.i(1))))),
    ("Ldroid/Host;->hide()V", |_, _| { crate::window::hide(); Ok(0) }), ("Ldroid/Host;->empty()V", |_, _| { crate::window::gone(); Ok(0) }),
    ("Ldroid/Host;->copied(Ljava/lang/String;)V", |_, a| { crate::window::copied(text(a.r(0))); Ok(0) }),
    ("Lcom/android/internal/util/VirtualRefBasePtr;->nIncStrong(J)V", nop_g), ("Lcom/android/internal/util/VirtualRefBasePtr;->nDecStrong(J)V", nop_g),
    ("Landroid/view/SurfaceSession;->nativeCreate()J", |_, _| Ok(1)), ("Landroid/view/SurfaceSession;->nativeDestroy(J)V", nop_g), ("Landroid/view/SurfaceSession;->nativeKill(J)V", nop_g),
    ("Landroid/view/InputWindowHandle;->nativeDispose()V", nop_g), ("Landroid/view/InputApplicationHandle;->nativeDispose()V", nop_g),
    ("Landroid/view/KeyCharacterMap;->nativeGetKeyboardType(J)I", |_, _| Ok(4)), ("Landroid/view/KeyCharacterMap;->nativeDispose(J)V", nop_g), ("Landroid/view/KeyCharacterMap;->nativeGetCharacter(JII)C", |_, a| Ok(key_char(a.i(2), a.i(3)) as u64)), ("Landroid/view/KeyCharacterMap;->nativeGetNumber(JI)C", |_, a| Ok(if (7..=16).contains(&a.i(2)) { key_char(a.i(2), 0) } else { 0 } as u64)),
    ("Landroid/view/KeyCharacterMap;->nativeGetDisplayLabel(JI)C", |_, a| Ok(key_char(a.i(2), 1) as u64)), ("Landroid/view/KeyCharacterMap;->nativeGetFallbackAction(JIILandroid/view/KeyCharacterMap$FallbackAction;)Z", nop_g), ("Landroid/view/KeyCharacterMap;->nativeGetEvents(J[C)[Landroid/view/KeyEvent;", nop_g), ("Landroid/view/KeyCharacterMap;->nativeGetMatch(JI[CI)C", nop_g),
];
fn key_char(code: i32, meta: i32) -> u16 {
    let shift = meta & 1 != 0;
    (match code { 7..=16 => if shift { b")!@#$%^&*("[code as usize - 7] } else { b'0' + (code - 7) as u8 }, 29..=54 => (if shift { b'A' } else { b'a' }) + (code - 29) as u8, 62 => b' ', 66 => b'\n', 61 => b'\t', 55 => if shift { b'<' } else { b',' }, 56 => if shift { b'>' } else { b'.' }, 69 => if shift { b'_' } else { b'-' }, 70 => if shift { b'+' } else { b'=' }, 76 => if shift { b'?' } else { b'/' }, _ => 0 }) as u16
}
