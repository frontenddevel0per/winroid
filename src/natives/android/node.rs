//! RenderNode, HardwareRenderer, анимации на стороне рисования, VectorDrawable.
use super::{canvas::{cv, vector}, geom::*, looper::Looper, *};
use crate::{gc, gfx::{vector::*, *}, heap, jmethod, joff};
use skia_safe::{self as sk, Color, Matrix, Paint, Shader};
use std::{cell::{Cell, UnsafeCell}, sync::{Arc, Mutex}, time::Instant};

pub fn arc<T>(a: A, i: usize) -> Arc<T> { let p = a.j(i) as usize as *const T; unsafe { Arc::increment_strong_count(p); Arc::from_raw(p) } }
pub fn give<T>(v: Arc<T>) -> R<u64> { Ok(Arc::into_raw(v) as u64) }
pub extern "C" fn drop_arc<T>(p: usize) { if p != 0 { drop(unsafe { Arc::from_raw(p as *const T) }); } }
fn nd(a: A) -> &'static mut Inner { unsafe { &*(a.j(0) as usize as *const Node) }.get() }

/// Записать свойство; ответ — изменилось ли.
macro_rules! setp { ($f:ident, $v:ident) => { |_, a| { let p = &mut nd(a).p; let n = a.$v(2); let k = p.$f != n; p.$f = n; yes(k) } }; }
macro_rules! getf { ($f:ident) => { |_, a| fl(nd(a).p.$f) }; }
macro_rules! geti { ($f:ident) => { |_, a| Ok(nd(a).p.$f as u32 as u64) }; }
pub static NODE: Table = graphics!("RenderNode":
    "nCreate(Ljava/lang/String;)J" => |_, a| give(Node::new(if a.r(0) == 0 { String::new() } else { text(a.r(0)) })), "nGetNativeFinalizer()J" => |_, _| Ok(drop_arc::<Node> as extern "C" fn(usize) as usize as u64),
    "nSetDisplayList(JJ)V" => |_, a| { nd(a).list = if a.j(2) == 0 { None } else { Some(*unsafe { Box::from_raw(a.j(2) as usize as *mut List) }) }; Ok(0) }, "nIsValid(J)Z" => |_, a| yes(nd(a).list.is_some()), "nOutput(J)V" => nop_g, "nGetUsageSize(J)I" => |_, a| Ok(nd(a).list.as_ref().map_or(0, |l| l.ops.len() * 64) as u64), "nGetAllocatedSize(J)I" => |_, a| Ok(nd(a).list.as_ref().map_or(0, |l| l.ops.len() * 64) as u64),
    "nGetUniqueId(J)J" => |_, a| Ok(a.j(0) as u64), "nSetUsageHint(JI)V" => nop_g, "nAddAnimator(JJ)V" => |_, a| { let (n, x) = (arc::<Node>(a, 0), obj::<Arc<Anim>>(a, 2).clone()); x.attach(n); Ok(0) }, "nEndAllAnimators(J)V" => |_, a| { let n = a.j(0) as usize; for x in RUN.lock().unwrap().iter() { x.end_for(n); } Ok(0) },
    "nRequestPositionUpdates(JLandroid/graphics/RenderNode$PositionUpdateListener;)V" => |_, a| { let n = nd(a); if n.watcher != 0 { gc::global_free(n.watcher); } n.watcher = if a.r(2) == 0 { 0 } else { gc::global(a.r(2)) }; Ok(0) },
    "nSetLeft(JI)Z" => setp!(l, i), "nSetTop(JI)Z" => setp!(t, i), "nSetRight(JI)Z" => setp!(r, i), "nSetBottom(JI)Z" => setp!(b, i), "nGetLeft(J)I" => geti!(l), "nGetTop(J)I" => geti!(t), "nGetRight(J)I" => geti!(r), "nGetBottom(J)I" => geti!(b), "nGetWidth(J)I" => |_, a| Ok((nd(a).p.r - nd(a).p.l) as u32 as u64), "nGetHeight(J)I" => |_, a| Ok((nd(a).p.b - nd(a).p.t) as u32 as u64),
    "nSetLeftTopRightBottom(JIIII)Z" => |_, a| { let p = &mut nd(a).p; let n = (a.i(2), a.i(3), a.i(4), a.i(5)); let k = (p.l, p.t, p.r, p.b) != n; (p.l, p.t, p.r, p.b) = n; yes(k) }, "nOffsetLeftAndRight(JI)Z" => |_, a| { let p = &mut nd(a).p; p.l += a.i(2); p.r += a.i(2); yes(a.i(2) != 0) }, "nOffsetTopAndBottom(JI)Z" => |_, a| { let p = &mut nd(a).p; p.t += a.i(2); p.b += a.i(2); yes(a.i(2) != 0) },
    "nSetAlpha(JF)Z" => |_, a| { let p = &mut nd(a).p; let n = a.f(2).clamp(0., 1.); let k = p.alpha != n; p.alpha = n; yes(k) }, "nGetAlpha(J)F" => getf!(alpha), "nSetTranslationX(JF)Z" => setp!(tx, f), "nGetTranslationX(J)F" => getf!(tx), "nSetTranslationY(JF)Z" => setp!(ty, f), "nGetTranslationY(J)F" => getf!(ty), "nSetTranslationZ(JF)Z" => setp!(tz, f), "nGetTranslationZ(J)F" => getf!(tz), "nSetElevation(JF)Z" => setp!(elevation, f), "nGetElevation(J)F" => getf!(elevation),
    "nSetRotation(JF)Z" => setp!(rot, f), "nGetRotation(J)F" => getf!(rot), "nSetRotationX(JF)Z" => setp!(rx, f), "nGetRotationX(J)F" => getf!(rx), "nSetRotationY(JF)Z" => setp!(ry, f), "nGetRotationY(J)F" => getf!(ry), "nSetScaleX(JF)Z" => setp!(sx, f), "nGetScaleX(J)F" => getf!(sx), "nSetScaleY(JF)Z" => setp!(sy, f), "nGetScaleY(J)F" => getf!(sy),
    "nSetPivotX(JF)Z" => |_, a| { let p = &mut nd(a).p; let q = p.pivot(); p.py = q.y; let k = !p.pivot || p.px != a.f(2); p.px = a.f(2); p.pivot = true; yes(k) }, "nSetPivotY(JF)Z" => |_, a| { let p = &mut nd(a).p; let q = p.pivot(); p.px = q.x; let k = !p.pivot || p.py != a.f(2); p.py = a.f(2); p.pivot = true; yes(k) }, "nGetPivotX(J)F" => |_, a| fl(nd(a).p.pivot().x), "nGetPivotY(J)F" => |_, a| fl(nd(a).p.pivot().y), "nResetPivot(J)Z" => |_, a| { let p = &mut nd(a).p; yes(std::mem::replace(&mut p.pivot, false)) }, "nIsPivotExplicitlySet(J)Z" => |_, a| yes(nd(a).p.pivot),
    "nSetCameraDistance(JF)Z" => setp!(camera, f), "nGetCameraDistance(J)F" => getf!(camera), "nSetClipToBounds(JZ)Z" => setp!(clip_bounds, b), "nGetClipToBounds(J)Z" => geti!(clip_bounds), "nSetClipBounds(JIIII)Z" => |_, a| { nd(a).p.clip = Some(sk::IRect::new(a.i(2), a.i(3), a.i(4), a.i(5))); Ok(1) }, "nSetClipBoundsEmpty(J)Z" => |_, a| yes(nd(a).p.clip.take().is_some()), "nSetClipToOutline(JZ)Z" => setp!(clip_outline, b), "nGetClipToOutline(J)Z" => geti!(clip_outline),
    "nSetOutlineNone(J)Z" => |_, a| { nd(a).p.outline = Outline::None; Ok(1) }, "nSetOutlineEmpty(J)Z" => |_, a| { nd(a).p.outline = Outline::Empty; Ok(1) }, "nSetOutlinePath(JJF)Z" => |_, a| { let q = path(a, 2); nd(a).p.outline = Outline::Path(q, a.f(4)); Ok(1) }, "nSetOutlineRoundRect(JIIIIFF)Z" => |_, a| { nd(a).p.outline = Outline::Round(rect(a.i(2) as f32, a.i(3) as f32, a.i(4) as f32, a.i(5) as f32), a.f(6), a.f(7)); Ok(1) },
    "nHasShadow(J)Z" => |_, a| yes(nd(a).p.z() > 0. && matches!(nd(a).p.outline, Outline::Round(..) | Outline::Path(..))), "nSetSpotShadowColor(JI)Z" => |_, a| { nd(a).p.spot = a.r(2); Ok(1) }, "nGetSpotShadowColor(J)I" => geti!(spot), "nSetAmbientShadowColor(JI)Z" => |_, a| { nd(a).p.ambient = a.r(2); Ok(1) }, "nGetAmbientShadowColor(J)I" => geti!(ambient),
    "nSetRevealClip(JZFFF)Z" => |_, a| { nd(a).p.reveal = a.b(2).then_some((a.f(3), a.f(4), a.f(5))); Ok(1) }, "nSetHasOverlappingRendering(JZ)Z" => setp!(overlap, b), "nHasOverlappingRendering(J)Z" => geti!(overlap), "nSetProjectBackwards(JZ)Z" => setp!(backwards, b), "nSetProjectionReceiver(JZ)Z" => setp!(receiver, b), "nSetAllowForceDark(JZ)Z" => setp!(dark, b), "nGetAllowForceDark(J)Z" => geti!(dark),
    "nSetLayerType(JI)Z" => setp!(layer, i), "nGetLayerType(J)I" => geti!(layer), "nSetLayerPaint(JJ)Z" => |_, a| { nd(a).p.paint = opt::<crate::gfx::layout::Pt>(a, 2).map(|p| p.p.clone()); Ok(1) },
    "nSetStaticMatrix(JJ)Z" => |_, a| { nd(a).p.fixed = opt::<Matrix>(a, 2).map(|m| *m); Ok(1) }, "nSetAnimationMatrix(JJ)Z" => |_, a| { nd(a).p.anim = opt::<Matrix>(a, 2).map(|m| *m); Ok(1) }, "nGetAnimationMatrix(JJ)Z" => |_, a| { let m = nd(a).p.anim; if let Some(m) = m { *mx(a, 2) = m; } yes(m.is_some()) },
    "nHasIdentityMatrix(J)Z" => |_, a| yes(nd(a).p.matrix().is_identity()), "nGetTransformMatrix(JJ)V" => |_, a| { *mx(a, 2) = nd(a).p.matrix(); Ok(0) }, "nGetInverseTransformMatrix(JJ)V" => |_, a| { *mx(a, 2) = nd(a).p.matrix().invert().unwrap_or(Matrix::new_identity()); Ok(0) },
);

// ---- анимации ----

pub enum Interp { Linear, AccDec, Acc(f32), Dec(f32), Ant(f32), AntOver(f32), Bounce, Cycle(f32), Over(f32), Path(Vec<f32>, Vec<f32>), Lut(Vec<f32>) }
impl Interp {
    pub fn at(&self, t: f32) -> f32 {
        use std::f32::consts::PI;
        let a = |t: f32, s: f32| t * t * ((s + 1.) * t - s);
        let o = |t: f32, s: f32| t * t * ((s + 1.) * t + s);
        match self {
            Interp::Linear => t, Interp::AccDec => ((t + 1.) * PI).cos() / 2. + 0.5, Interp::Acc(f) => if *f == 1. { t * t } else { t.powf(2. * f) }, Interp::Dec(f) => if *f == 1. { 1. - (1. - t) * (1. - t) } else { 1. - (1. - t).powf(2. * f) },
            Interp::Ant(s) => a(t, *s), Interp::AntOver(s) => if t < 0.5 { 0.5 * a(t * 2., *s) } else { 0.5 * (o(t * 2. - 2., *s) + 2.) }, Interp::Over(s) => o(t - 1., *s) + 1., Interp::Cycle(c) => (2. * c * PI * t).sin(),
            Interp::Bounce => { let t = t * 1.1226; let b = |t: f32| t * t * 8.; if t < 0.3535 { b(t) } else if t < 0.7408 { b(t - 0.54719) + 0.7 } else if t < 0.9644 { b(t - 0.8526) + 0.9 } else { b(t - 1.0435) + 0.95 } }
            Interp::Path(x, y) => { if t <= 0. || x.len() < 2 { return 0.; } if t >= 1. { return 1.; } let i = x.partition_point(|v| *v <= t).clamp(1, x.len() - 1); let d = x[i] - x[i - 1]; if d == 0. { y[i - 1] } else { y[i - 1] + (t - x[i - 1]) / d * (y[i] - y[i - 1]) } }
            Interp::Lut(v) => { if v.is_empty() { return t; } let p = t * (v.len() - 1) as f32; let i = (p as usize).min(v.len() - 1); let j = (i + 1).min(v.len() - 1); v[i] + (v[j] - v[i]) * (p - i as f32) }
        }
    }
}
pub static INTERP: Table = graphics!("animation/NativeInterpolatorFactory":
    "createAccelerateDecelerateInterpolator()J" => |_, _| boxed(Arc::new(Interp::AccDec)), "createAccelerateInterpolator(F)J" => |_, a| boxed(Arc::new(Interp::Acc(a.f(0)))), "createAnticipateInterpolator(F)J" => |_, a| boxed(Arc::new(Interp::Ant(a.f(0)))), "createAnticipateOvershootInterpolator(F)J" => |_, a| boxed(Arc::new(Interp::AntOver(a.f(0)))), "createBounceInterpolator()J" => |_, _| boxed(Arc::new(Interp::Bounce)),
    "createCycleInterpolator(F)J" => |_, a| boxed(Arc::new(Interp::Cycle(a.f(0)))), "createDecelerateInterpolator(F)J" => |_, a| boxed(Arc::new(Interp::Dec(a.f(0)))), "createLinearInterpolator()J" => |_, _| boxed(Arc::new(Interp::Linear)), "createLutInterpolator([F)J" => |_, a| boxed(Arc::new(Interp::Lut(array(a.r(0)).to_vec()))), "createOvershootInterpolator(F)J" => |_, a| boxed(Arc::new(Interp::Over(a.f(0)))), "createPathInterpolator([F[F)J" => |_, a| boxed(Arc::new(Interp::Path(array(a.r(0)).to_vec(), array(a.r(1)).to_vec()))),
);
fn interp(a: A, i: usize) -> Arc<Interp> { opt::<Arc<Interp>>(a, i).cloned().unwrap_or(Arc::new(Interp::Linear)) }

/// Значение, которое меняется между кадрами без участия Java.
pub enum Prop { F(Cell<f32>), P(UnsafeCell<Paint>) }
unsafe impl Send for Prop {}
unsafe impl Sync for Prop {}
impl Prop {
    pub fn f(&self) -> f32 { if let Prop::F(v) = self { v.get() } else { 0. } }
    pub fn paint(&self, f: impl FnOnce(&Paint)) { if let Prop::P(p) = self { f(unsafe { &*p.get() }) } }
}
pub enum Target { Node(i32), Prop(Arc<Prop>, i32), Reveal(f32, f32, f32, f32) }
struct AnimState { to: f32, from: Option<f32>, dur: i64, delay: i64, curve: Arc<Interp>, node: Option<Arc<Node>>, listener: u32, start: Option<Instant>, on: bool, done: bool }
pub struct Anim { target: Target, s: Mutex<AnimState> }
static RUN: Mutex<Vec<Arc<Anim>>> = Mutex::new(vec![]);
static SETS: Mutex<Vec<Arc<AnimSet>>> = Mutex::new(vec![]);
fn node_get(p: &Props, i: i32) -> f32 { match i { 0 => p.tx, 1 => p.ty, 2 => p.tz, 3 => p.sx, 4 => p.sy, 5 => p.rot, 6 => p.rx, 7 => p.ry, 8 => p.l as f32 + p.tx, 9 => p.t as f32 + p.ty, 10 => p.elevation + p.tz, _ => p.alpha } }
fn node_set(p: &mut Props, i: i32, v: f32) { match i { 0 => p.tx = v, 1 => p.ty = v, 2 => p.tz = v, 3 => p.sx = v, 4 => p.sy = v, 5 => p.rot = v, 6 => p.rx = v, 7 => p.ry = v, 8 => p.tx = v - p.l as f32, 9 => p.ty = v - p.t as f32, 10 => p.tz = v - p.elevation, _ => p.alpha = v.clamp(0., 1.) } }
impl Anim {
    fn new(target: Target, to: f32) -> Arc<Anim> { Arc::new(Anim { target, s: Mutex::new(AnimState { to, from: None, dur: 300, delay: 0, curve: Arc::new(Interp::AccDec), node: None, listener: 0, start: None, on: false, done: false }) }) }
    fn attach(self: Arc<Anim>, n: Arc<Node>) { self.s.lock().unwrap().node = Some(n); let mut r = RUN.lock().unwrap(); if !r.iter().any(|x| Arc::ptr_eq(x, &self)) { r.push(self); } }
    fn end_for(&self, n: usize) { let mut s = self.s.lock().unwrap(); if s.node.as_ref().is_some_and(|x| Arc::as_ptr(x) as usize == n) { s.done = true; } }
    fn get(&self, s: &AnimState) -> f32 {
        match &self.target { Target::Node(i) => s.node.as_ref().map_or(0., |n| node_get(&n.get().p, *i)), Target::Prop(p, f) => match &**p { Prop::F(v) => v.get(), Prop::P(q) => { let q = unsafe { &*q.get() }; if *f == 0 { q.stroke_width() } else { q.alpha() as f32 } } }, Target::Reveal(_, _, r, _) => *r }
    }
    fn set(&self, s: &AnimState, v: f32) {
        match &self.target { Target::Node(i) => if let Some(n) = &s.node { node_set(&mut n.get().p, *i, v) }, Target::Prop(p, f) => match &**p { Prop::F(c) => c.set(v), Prop::P(q) => { let q = unsafe { &mut *q.get() }; if *f == 0 { q.set_stroke_width(v); } else { q.set_alpha(v.clamp(0., 255.) as u8); } } }, Target::Reveal(x, y, ..) => if let Some(n) = &s.node { n.get().p.reveal = Some((*x, *y, v)); } }
    }
    /// Шаг; true — закончилась.
    fn step(&self, now: Instant) -> bool {
        let mut s = self.s.lock().unwrap();
        if s.done { let v = s.to; if s.on { self.set(&s, v); } if let (Target::Reveal(..), Some(n)) = (&self.target, &s.node) { n.get().p.reveal = None; } return true; }
        if !s.on { return false; }
        let start = *s.start.get_or_insert(now);
        let t = now.duration_since(start).as_millis() as i64 - s.delay;
        if t < 0 { return false; }
        if s.from.is_none() { s.from = Some(self.get(&s)); }
        let k = if s.dur <= 0 { 1. } else { (t as f32 / s.dur as f32).min(1.) };
        let (f, to) = (s.from.unwrap(), s.to);
        let v = if k >= 1. { to } else { f + (to - f) * s.curve.at(k) };
        self.set(&s, v);
        if k >= 1. { s.done = true; }
        false
    }
}
fn an(a: A) -> std::sync::MutexGuard<'static, AnimState> { obj::<Arc<Anim>>(a, 0).s.lock().unwrap() }
fn pr(a: A, i: usize) -> Arc<Prop> { obj::<Arc<Prop>>(a, i).clone() }
pub static ANIMATOR: Table = graphics!("animation/RenderNodeAnimator":
    "nCreateAnimator(IF)J" => |_, a| boxed(Anim::new(Target::Node(a.i(0)), a.f(1))), "nCreateCanvasPropertyFloatAnimator(JF)J" => |_, a| boxed(Anim::new(Target::Prop(pr(a, 0), 0), a.f(2))), "nCreateCanvasPropertyPaintAnimator(JIF)J" => |_, a| boxed(Anim::new(Target::Prop(pr(a, 0), a.i(2)), a.f(3))), "nCreateRevealAnimator(IIFF)J" => |_, a| boxed(Anim::new(Target::Reveal(a.i(0) as f32, a.i(1) as f32, a.f(2), a.f(3)), a.f(3))),
    "nSetStartValue(JF)V" => |_, a| { an(a).from = Some(a.f(2)); Ok(0) }, "nSetDuration(JJ)V" => |_, a| { an(a).dur = a.j(2); Ok(0) }, "nGetDuration(J)J" => |_, a| Ok(an(a).dur as u64), "nSetStartDelay(JJ)V" => |_, a| { an(a).delay = a.j(2); Ok(0) }, "nSetInterpolator(JJ)V" => |_, a| { an(a).curve = interp(a, 2); Ok(0) }, "nSetAllowRunningAsync(JZ)V" => nop_g,
    "nSetListener(JLandroid/graphics/animation/RenderNodeAnimator;)V" => |_, a| { let mut s = an(a); if s.listener != 0 { gc::global_free(s.listener); } s.listener = if a.r(2) == 0 { 0 } else { gc::global(a.r(2)) }; Ok(0) }, "nStart(J)V" => |_, a| { an(a).on = true; Ok(0) }, "nEnd(J)V" => |_, a| { an(a).done = true; Ok(0) },
);
pub static CANVAS_PROP: Table = graphics!("CanvasProperty": "nCreateFloat(F)J" => |_, a| boxed(Arc::new(Prop::F(Cell::new(a.f(0))))), "nCreatePaint(J)J" => |_, a| { let p = obj::<crate::gfx::layout::Pt>(a, 0).p.clone(); boxed(Arc::new(Prop::P(UnsafeCell::new(p)))) });

// ---- анимация векторного значка ----
pub enum Hold { Group(Arc<Item>, i32), Path(Arc<Item>, i32), Color(Arc<Item>, i32, u32, u32), Data(Arc<Item>, PathData, PathData), Root(Arc<Tree>) }
pub struct Holder { h: Hold, from: f32, to: f32, data: Mutex<Vec<f32>> }
struct Part { h: Arc<Holder>, curve: Arc<Interp>, delay: i64, dur: i64, repeat: i32, mode: i32 }
#[derive(Default)]
struct SetState { parts: Vec<Part>, start: Option<Instant>, on: bool, reverse: bool, listener: u32, id: i32, end: bool }
pub struct AnimSet(Mutex<SetState>);
unsafe impl Send for AnimSet {}
unsafe impl Sync for AnimSet {}
fn mix_color(a: u32, b: u32, f: f32) -> u32 { (0..4).fold(0, |v, i| { let (x, y) = ((a >> (i * 8) & 255) as f32, (b >> (i * 8) & 255) as f32); v | ((x + (y - x) * f).clamp(0., 255.) as u32) << (i * 8) }) }
impl Holder {
    fn put(&self, f: f32) {
        let d = self.data.lock().unwrap();
        let v = if d.is_empty() { self.from + (self.to - self.from) * f } else { let p = f.clamp(0., 1.) * (d.len() - 1) as f32; let i = p as usize; let j = (i + 1).min(d.len() - 1); d[i] + (d[j] - d[i]) * (p - i as f32) };
        match &self.h {
            Hold::Group(i, k) => if let Kind::Group { v: g, .. } = &mut *i.kind.lock().unwrap() { g[*k as usize % 7] = v; },
            Hold::Path(i, k) => if let Kind::Full(s) = &mut *i.kind.lock().unwrap() { match k { 0 => s.stroke_w = v, 2 => s.stroke_a = v, 4 => s.fill_a = v, 5..=7 => s.trim[*k as usize - 5] = v, _ => {} } },
            Hold::Color(i, k, a, b) => if let Kind::Full(s) = &mut *i.kind.lock().unwrap() { let c = mix_color(*a, *b, f); if *k == 1 { s.stroke = c } else { s.fill = c } },
            Hold::Data(i, a, b) => i.set(a.mix(b, f)),
            Hold::Root(t) => *t.alpha.lock().unwrap() = v,
        }
    }
}
impl AnimSet {
    fn step(&self, now: Instant) -> bool {
        let mut s = self.0.lock().unwrap();
        if !s.on { return true; }
        let start = *s.start.get_or_insert(now);
        let len = |p: &Part| if p.repeat < 0 { i64::MAX / 4 } else { p.delay + p.dur * (p.repeat as i64 + 1) };
        let total = s.parts.iter().map(len).max().unwrap_or(0);
        let mut at = now.duration_since(start).as_millis() as i64;
        let done = s.end || at >= total;
        if done { at = total; }
        if s.reverse { at = total - at; }
        for p in &s.parts {
            let t = at - p.delay;
            if t < 0 { if s.reverse { p.h.put(p.curve.at(0.)); } continue; }
            let (n, f) = if p.dur <= 0 { (0, 1.) } else { let n = t / p.dur; if p.repeat >= 0 && n > p.repeat as i64 { (p.repeat as i64, 1.) } else { (n, (t % p.dur) as f32 / p.dur as f32) } };
            let f = if done && !s.reverse && p.repeat >= 0 { 1. } else { f };
            p.h.put(p.curve.at(if p.mode == 2 && n % 2 == 1 { 1. - f } else { f }));
        }
        if done { s.on = false; }
        done
    }
}
fn set(a: A) -> &'static Arc<AnimSet> { obj::<Arc<AnimSet>>(a, 0) }
fn start(a: A, reverse: bool) -> R<u64> {
    let s = set(a).clone();
    { let mut g = s.0.lock().unwrap(); g.on = true; g.start = None; g.end = false; g.reverse = reverse; g.id = a.i(3); if g.listener != 0 { gc::global_free(g.listener); } g.listener = if a.r(2) == 0 { 0 } else { gc::global(a.r(2)) }; }
    let mut r = SETS.lock().unwrap();
    r.retain(|x| !Arc::ptr_eq(x, &s));
    r.push(s);
    Ok(0)
}
fn hold(h: Hold, from: f32, to: f32) -> R<u64> { boxed(Arc::new(Holder { h, from, to, data: Mutex::default() })) }
pub static AVD: Table = graphics!("drawable/AnimatedVectorDrawable":
    "nCreateAnimatorSet()J" => |_, _| boxed(Arc::new(AnimSet(Mutex::default()))), "nSetVectorDrawableTarget(JJ)V" => nop_g,
    "nAddAnimator(JJJJJII)V" => |_, a| { let p = Part { h: obj::<Arc<Holder>>(a, 2).clone(), curve: interp(a, 4), delay: a.j(6), dur: a.j(8), repeat: a.i(10), mode: a.i(11) }; set(a).0.lock().unwrap().parts.push(p); Ok(0) },
    "nSetPropertyHolderData(J[FI)V" => |_, a| { *obj::<Arc<Holder>>(a, 0).data.lock().unwrap() = array::<f32>(a.r(2))[..a.u(3)].to_vec(); Ok(0) }, "nSetPropertyHolderData(J[II)V" => |_, a| { *obj::<Arc<Holder>>(a, 0).data.lock().unwrap() = array::<i32>(a.r(2))[..a.u(3)].iter().map(|v| *v as f32).collect(); Ok(0) },
    "nCreateGroupPropertyHolder(JIFF)J" => |_, a| hold(Hold::Group(obj::<Arc<Item>>(a, 0).clone(), a.i(2)), a.f(3), a.f(4)), "nCreatePathPropertyHolder(JIFF)J" => |_, a| hold(Hold::Path(obj::<Arc<Item>>(a, 0).clone(), a.i(2)), a.f(3), a.f(4)), "nCreatePathColorPropertyHolder(JIII)J" => |_, a| hold(Hold::Color(obj::<Arc<Item>>(a, 0).clone(), a.i(2), a.r(3), a.r(4)), 0., 1.),
    "nCreatePathDataPropertyHolder(JJJ)J" => |_, a| hold(Hold::Data(obj::<Arc<Item>>(a, 0).clone(), obj::<PathData>(a, 2).clone(), obj::<PathData>(a, 4).clone()), 0., 1.), "nCreateRootAlphaPropertyHolder(JFF)J" => |_, a| hold(Hold::Root(obj::<Arc<Tree>>(a, 0).clone()), a.f(2), a.f(3)),
    "nStart(JLandroid/graphics/drawable/AnimatedVectorDrawable$VectorDrawableAnimatorRT;I)V" => |_, a| start(a, false), "nReverse(JLandroid/graphics/drawable/AnimatedVectorDrawable$VectorDrawableAnimatorRT;I)V" => |_, a| start(a, true), "nEnd(J)V" => |_, a| { set(a).0.lock().unwrap().end = true; Ok(0) },
    "nReset(J)V" => |_, a| { let mut g = set(a).0.lock().unwrap(); g.on = false; for p in &g.parts { p.h.put(p.curve.at(0.)); } Ok(0) },
);
/// Продвинуть все анимации. Ответ — есть ли ещё живые.
fn animate(_: &mut Thread) -> bool {
    let now = Instant::now();
    let mut over: Vec<(u32, i32, bool)> = vec![];
    let mut r = RUN.lock().unwrap();
    r.retain(|x| { let end = x.step(now); if end { let mut s = x.s.lock().unwrap(); if s.listener != 0 { over.push((std::mem::take(&mut s.listener), 0, false)); } s.node = None; } !end });
    let mut live = r.iter().any(|x| x.s.lock().unwrap().on);
    drop(r);
    let mut r = SETS.lock().unwrap();
    r.retain(|x| { let end = x.step(now); if end { let mut s = x.0.lock().unwrap(); if s.listener != 0 { over.push((std::mem::take(&mut s.listener), s.id, true)); } } !end });
    live |= !r.is_empty();
    drop(r);
    for (g, id, avd) in over {
        Looper::mine().post(now, move |t| {
            let o = gc::global_get(g);
            gc::global_free(g);
            if avd { let m = jmethod!(t, "Landroid/graphics/drawable/AnimatedVectorDrawable$VectorDrawableAnimatorRT;", "callOnFinished", "(Landroid/graphics/drawable/AnimatedVectorDrawable$VectorDrawableAnimatorRT;I)V"); t.call(m, &[o, id as u32])?; }
            else { let m = jmethod!(t, "Landroid/graphics/animation/RenderNodeAnimator;", "callOnFinished", "(Landroid/graphics/animation/RenderNodeAnimator;)V"); t.call(m, &[o])?; }
            Ok(())
        });
    }
    live
}

// ---- VectorDrawable ----
fn it(a: A) -> &'static Arc<Item> { obj(a, 0) }
fn grp(a: A, i: usize) -> f32 { if let Kind::Group { v, .. } = &*it(a).kind.lock().unwrap() { v[i] } else { 0. } }
fn grp_set(a: A, i: usize) -> R<u64> { if let Kind::Group { v, .. } = &mut *it(a).kind.lock().unwrap() { v[i] = a.f(2); } Ok(0) }
fn full<T>(a: A, f: impl FnOnce(&mut Shape) -> T) -> Option<T> { if let Kind::Full(s) = &mut *it(a).kind.lock().unwrap() { Some(f(s)) } else { None } }
fn gradient(a: A) -> Option<Shader> { opt::<super::paint::Sh>(a, 2).map(|s| s.get()) }
macro_rules! g7 { ($i:expr) => { |_, a| fl(grp(a, $i)) }; }
macro_rules! s7 { ($i:expr) => { |_, a| grp_set(a, $i) }; }
macro_rules! gs { ($f:ident) => { |_, a| fl(full(a, |s| s.$f).unwrap_or(0.)) }; }
macro_rules! ss { ($f:ident, $k:ident) => { |_, a| { full(a, |s| s.$f = a.$k(2)); Ok(0) } }; }
pub static VECTOR: Table = graphics!("drawable/VectorDrawable":
    "nCreateTree(J)J" => |_, a| boxed(Arc::new(Tree { root: it(a).clone(), view: Mutex::new((0., 0.)), alpha: Mutex::new(1.), aa: Mutex::new(true) })), "nCreateTreeFromCopy(JJ)J" => |_, a| { let o = obj::<Arc<Tree>>(a, 0); boxed(Arc::new(Tree { root: obj::<Arc<Item>>(a, 2).clone(), view: Mutex::new(*o.view.lock().unwrap()), alpha: Mutex::new(*o.alpha.lock().unwrap()), aa: Mutex::new(*o.aa.lock().unwrap()) })) },
    "nSetRendererViewportSize(JFF)V" => |_, a| { *obj::<Arc<Tree>>(a, 0).view.lock().unwrap() = (a.f(2), a.f(3)); Ok(0) }, "nSetRootAlpha(JF)Z" => |_, a| { let t = obj::<Arc<Tree>>(a, 0); let k = *t.alpha.lock().unwrap() != a.f(2); *t.alpha.lock().unwrap() = a.f(2); yes(k) }, "nGetRootAlpha(J)F" => |_, a| fl(*obj::<Arc<Tree>>(a, 0).alpha.lock().unwrap()), "nSetAntiAlias(JZ)V" => |_, a| { *obj::<Arc<Tree>>(a, 0).aa.lock().unwrap() = a.b(2); Ok(0) }, "nSetAllowCaching(JZ)V" => nop_g,
    "nDraw(JJJLandroid/graphics/Rect;ZZ)I" => |t, a| { let r = get_rect(t, a.r(6))?; vector(a, obj::<Arc<Tree>>(a, 0).clone(), r) },
    "nCreateFullPath()J" => |_, _| boxed(Item::new(Kind::Full(Box::default()))), "nCreateFullPath(J)J" => |_, a| boxed(it(a).copy()), "nCreateClipPath()J" => |_, _| boxed(Item::new(Kind::Clip)), "nCreateClipPath(J)J" => |_, a| boxed(it(a).copy()), "nCreateGroup()J" => |_, _| boxed(Item::new(Kind::Group { v: [0., 0., 0., 1., 1., 0., 0.], kids: vec![] })), "nCreateGroup(J)J" => |_, a| boxed(it(a).copy()),
    "nAddChild(JJ)V" => |_, a| { let c = obj::<Arc<Item>>(a, 2).clone(); if let Kind::Group { kids, .. } = &mut *it(a).kind.lock().unwrap() { kids.push(c); } Ok(0) }, "nSetName(JLjava/lang/String;)V" => |_, a| { *it(a).name.lock().unwrap() = if a.r(2) == 0 { String::new() } else { text(a.r(2)) }; Ok(0) },
    "nSetPathData(JJ)V" => |_, a| { it(a).set(obj::<PathData>(a, 2).clone()); Ok(0) }, "nSetPathString(JLjava/lang/String;I)V" => |t, a| { let d = PathData::parse(&text(a.r(2))).map_err(|e| iae(t, &e))?; it(a).set(d); Ok(0) },
    "nUpdateFullPathProperties(JFIFIFFFFFIII)V" => |_, a| { full(a, |s| { s.stroke_w = a.f(2); s.stroke = a.r(3); s.stroke_a = a.f(4); s.fill = a.r(5); s.fill_a = a.f(6); s.trim = [a.f(7), a.f(8), a.f(9)]; s.miter = a.f(10); s.cap = a.i(11); s.join = a.i(12); s.rule = a.i(13); }); Ok(0) },
    "nGetFullPathProperties(J[BI)Z" => |_, a| { let k = full(a, |s| { let v = [s.stroke_w.to_bits(), s.stroke, s.stroke_a.to_bits(), s.fill, s.fill_a.to_bits(), s.trim[0].to_bits(), s.trim[1].to_bits(), s.trim[2].to_bits(), s.cap as u32, s.join as u32, s.miter.to_bits(), s.rule as u32]; for (o, v) in array_mut::<u8>(a.r(2)).chunks_mut(4).zip(v) { o.copy_from_slice(&v.to_le_bytes()); } }); yes(k.is_some()) },
    "nUpdateFullPathFillGradient(JJ)V" => |_, a| { full(a, |s| s.fill_sh = gradient(a)); Ok(0) }, "nUpdateFullPathStrokeGradient(JJ)V" => |_, a| { full(a, |s| s.stroke_sh = gradient(a)); Ok(0) },
    "nGetGroupProperties(J[FI)Z" => |_, a| { if let Kind::Group { v, .. } = &*it(a).kind.lock().unwrap() { array_mut::<f32>(a.r(2))[..7].copy_from_slice(v); } Ok(1) }, "nUpdateGroupProperties(JFFFFFFF)V" => |_, a| { if let Kind::Group { v, .. } = &mut *it(a).kind.lock().unwrap() { *v = std::array::from_fn(|i| a.f(2 + i)); } Ok(0) },
    "nGetRotation(J)F" => g7!(0), "nGetPivotX(J)F" => g7!(1), "nGetPivotY(J)F" => g7!(2), "nGetScaleX(J)F" => g7!(3), "nGetScaleY(J)F" => g7!(4), "nGetTranslateX(J)F" => g7!(5), "nGetTranslateY(J)F" => g7!(6), "nSetRotation(JF)V" => s7!(0), "nSetPivotX(JF)V" => s7!(1), "nSetPivotY(JF)V" => s7!(2), "nSetScaleX(JF)V" => s7!(3), "nSetScaleY(JF)V" => s7!(4), "nSetTranslateX(JF)V" => s7!(5), "nSetTranslateY(JF)V" => s7!(6),
    "nGetStrokeWidth(J)F" => gs!(stroke_w), "nSetStrokeWidth(JF)V" => ss!(stroke_w, f), "nGetStrokeAlpha(J)F" => gs!(stroke_a), "nSetStrokeAlpha(JF)V" => ss!(stroke_a, f), "nGetFillAlpha(J)F" => gs!(fill_a), "nSetFillAlpha(JF)V" => ss!(fill_a, f), "nSetFillColor(JI)V" => ss!(fill, r), "nSetStrokeColor(JI)V" => ss!(stroke, r), "nGetFillColor(J)I" => |_, a| Ok(full(a, |s| s.fill).unwrap_or(0) as u64), "nGetStrokeColor(J)I" => |_, a| Ok(full(a, |s| s.stroke).unwrap_or(0) as u64),
    "nGetTrimPathStart(J)F" => |_, a| fl(full(a, |s| s.trim[0]).unwrap_or(0.)), "nGetTrimPathEnd(J)F" => |_, a| fl(full(a, |s| s.trim[1]).unwrap_or(0.)), "nGetTrimPathOffset(J)F" => |_, a| fl(full(a, |s| s.trim[2]).unwrap_or(0.)), "nSetTrimPathStart(JF)V" => |_, a| { full(a, |s| s.trim[0] = a.f(2)); Ok(0) }, "nSetTrimPathEnd(JF)V" => |_, a| { full(a, |s| s.trim[1] = a.f(2)); Ok(0) }, "nSetTrimPathOffset(JF)V" => |_, a| { full(a, |s| s.trim[2] = a.f(2)); Ok(0) },
);

// ---- кадр ----
pub struct Hr { root: Arc<Node>, layer: Option<Arc<Layer>>, light: Light, stopped: bool, before: u32, after: u32, extra: Vec<Arc<Node>>, seen: Vec<(u32, sk::IRect)> }
fn hr(a: A) -> &'static mut Hr { obj(a, 0) }
pub fn layer_of(t: &mut Thread, s: Ref) -> R<Option<Arc<Layer>>> {
    if s == 0 { return Ok(None); }
    let p: i64 = heap::get(s, joff!(t, "Landroid/view/Surface;", "mNativeObject", "J"));
    if p == 0 { return Ok(None); }
    let p = p as usize as *const Layer;
    Ok(Some(unsafe { Arc::increment_strong_count(p); Arc::from_raw(p) }))
}
fn callback(slot: &mut u32, o: Ref) -> R<u64> { if *slot != 0 { gc::global_free(*slot); } *slot = if o == 0 { 0 } else { gc::global(o) }; Ok(0) }
fn frame(h: &Hr) { if let Some(l) = &h.layer { l.draw(|c| { draw_node(c, &h.root, &h.light); for n in &h.extra { draw_node(c, n, &h.light); } }); } }
pub static RENDERER: Table = graphics!("HardwareRenderer":
    "nCreateRootRenderNode()J" => |_, _| { let n = Node::new("root".into()); n.get().p.clip_bounds = false; give(n) }, "nCreateProxy(ZZJ)J" => |_, a| boxed(Hr { root: arc(a, 2), layer: None, light: Light::default(), stopped: false, before: 0, after: 0, extra: vec![], seen: vec![] }), "nDeleteProxy(J)V" => |_, a| { drop_box::<Hr>(a.j(0) as usize); Ok(0) },
    "nSetSurface(JLandroid/view/Surface;Z)V" => |t, a| { hr(a).layer = layer_of(t, a.r(2))?; Ok(0) }, "nSetStopped(JZ)V" => |_, a| { hr(a).stopped = a.b(2); Ok(0) }, "nPause(J)Z" => nop_g, "nIsDrawingEnabled()Z" => |_, _| Ok(1), "nLoadSystemProperties(J)Z" => nop_g, "nGetRenderThreadTid(J)I" => |_, _| Ok(std::process::id() as u64),
    "nSetLightGeometry(JFFFF)V" => |_, a| { let l = &mut hr(a).light; l.at = sk::Point3::new(a.f(2), a.f(3), a.f(4)); l.radius = a.f(5); Ok(0) }, "nSetLightAlpha(JFF)V" => |_, a| { let l = &mut hr(a).light; l.ambient = a.f(2); l.spot = a.f(3); Ok(0) },
    "nSetFrameCallback(JLandroid/graphics/HardwareRenderer$FrameDrawingCallback;)V" => |_, a| callback(&mut hr(a).before, a.r(2)), "nSetFrameCompleteCallback(JLandroid/graphics/HardwareRenderer$FrameCompleteCallback;)V" => |_, a| callback(&mut hr(a).after, a.r(2)),
    "nSyncAndDrawFrame(J[JI)I" => |t, a| {
        let h = hr(a);
        if h.layer.is_none() { return Ok(2); }
        if h.stopped { return Ok(4); }
        let live = animate(t);
        let n = two(1);
        if h.before != 0 { let o = gc::global_get(h.before); gc::global_free(std::mem::take(&mut h.before)); let m = jmethod!(t, "Landroid/graphics/HardwareRenderer$FrameDrawingCallback;", "onFrameDraw", "(J)V"); t.call_virtual(m, &[o, n[0], n[1]])?; }
        PLACES.lock().unwrap().clear(); crate::fps::draw(|| t.safe(|| frame(h))); let now = std::mem::take(&mut *PLACES.lock().unwrap());
        for (w, r) in &now { if h.seen.contains(&(*w, *r)) { continue } let o = gc::global_get(*w); if o == 0 { continue } let m = jmethod!(t, "Landroid/graphics/RenderNode$PositionUpdateListener;", "positionChanged", "(JIIII)V"); t.call_virtual(m, &[o, n[0], n[1], r.left as u32, r.top as u32, r.right as u32, r.bottom as u32])?; }
        for (w, _) in &h.seen { if now.iter().any(|x| x.0 == *w) { continue } let o = gc::global_get(*w); if o == 0 { continue } let m = jmethod!(t, "Landroid/graphics/RenderNode$PositionUpdateListener;", "positionLost", "(J)V"); t.call_virtual(m, &[o, n[0], n[1]])?; }
        h.seen = now;
        if h.after != 0 { let o = gc::global_get(h.after); gc::global_free(std::mem::take(&mut h.after)); let m = jmethod!(t, "Landroid/graphics/HardwareRenderer$FrameCompleteCallback;", "onFrameComplete", "(J)V"); t.call_virtual(m, &[o, n[0], n[1]])?; }
        Ok(live as u64)
    },
    "nDrawRenderNode(JJ)V" => |t, a| { let n = arc::<Node>(a, 2); let h = hr(a); if let Some(l) = &h.layer { t.safe(|| l.draw(|c| draw_node(c, &n, &h.light))); } Ok(0) },
    "nAddRenderNode(JJZ)V" => |_, a| { let n = arc::<Node>(a, 2); hr(a).extra.push(n); Ok(0) }, "nRemoveRenderNode(JJ)V" => |_, a| { let n = a.j(2) as usize; hr(a).extra.retain(|x| Arc::as_ptr(x) as usize != n); Ok(0) },
    "nRegisterVectorDrawableAnimator(JJ)V" => nop_g, "nRegisterAnimatingRenderNode(JJ)V" => nop_g,
    "nCreateHardwareBitmap(JII)Landroid/graphics/Bitmap;" => |t, a| { let n = arc::<Node>(a, 0); let mut b = Bm::new(a.i(2), a.i(3), 5, None, true); Cv::bitmap(Some(&mut b)).op(move |c| { c.clear(Color::TRANSPARENT); draw_node(c, &n, &Light::default()); }); b.mutable = false; b.config = HARDWARE; let d = super::bitmap::density(t)?; super::bitmap::java(t, b, d, 0) },
    "nCopySurfaceInto(Landroid/view/Surface;IIIIJ)I" => |t, a| {
        let Some(l) = layer_of(t, a.r(0))? else { return Ok(3) };
        let Some(i) = l.image() else { return Ok(1) };
        let b = obj::<Bm>(a, 5);
        let s = (a.i(1) != a.i(3)).then(|| rect(a.i(1) as f32, a.i(2) as f32, a.i(3) as f32, a.i(4) as f32));
        let d = sk::Rect::from_iwh(b.info.width(), b.info.height());
        Cv::bitmap(Some(b)).op(move |c| { c.draw_image_rect_with_sampling_options(&i, s.as_ref().map(|r| (r, sk::canvas::SrcRectConstraint::Strict)), d, sampling(true), &Paint::default()); });
        Ok(0)
    },
    "preload()V" => nop_g, "setupShadersDiskCache(Ljava/lang/String;Ljava/lang/String;)V" => nop_g, "disableVsync()V" => nop_g,
);
#[allow(unused_imports)]
use cv as _;
