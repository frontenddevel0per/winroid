//! Matrix, Path, PathMeasure, Region, PathParser, Color, Camera.
use super::*;
use crate::{gfx::vector::PathData, heap, joff};
use skia_safe::{self as sk, matrix::ScaleToFit, Matrix, Path, PathBuilder, PathDirection, PathFillType, Point, RRect, Rect, Region};

#[macro_export]
macro_rules! graphics { ($c:literal: $($n:literal => $f:expr),* $(,)?) => { &[$((concat!("Landroid/graphics/", $c, ";->", $n), { let f: $crate::natives::Native = $f; f })),*] as $crate::natives::Table }; }
pub use graphics;

pub fn mx(a: A, i: usize) -> &'static mut Matrix { obj(a, i) }
pub fn yes(v: bool) -> R<u64> { Ok(v as u64) }
pub fn rectf(a: A, i: usize) -> Rect { Rect::new(a.f(i), a.f(i + 1), a.f(i + 2), a.f(i + 3)) }
/// Прямоугольник Java: Rect и RectF хранят поля одинаково (left, top, right, bottom по порядку имён).
fn sides(t: &mut Thread, f: bool) -> R<[usize; 4]> {
    Ok(if f { [joff!(t, "Landroid/graphics/RectF;", "left", "F"), joff!(t, "Landroid/graphics/RectF;", "top", "F"), joff!(t, "Landroid/graphics/RectF;", "right", "F"), joff!(t, "Landroid/graphics/RectF;", "bottom", "F")] }
    else { [joff!(t, "Landroid/graphics/Rect;", "left", "I"), joff!(t, "Landroid/graphics/Rect;", "top", "I"), joff!(t, "Landroid/graphics/Rect;", "right", "I"), joff!(t, "Landroid/graphics/Rect;", "bottom", "I")] })
}
pub fn get_rectf(t: &mut Thread, o: Ref) -> R<Rect> { let s = sides(t, true)?; Ok(Rect::new(heap::get(o, s[0]), heap::get(o, s[1]), heap::get(o, s[2]), heap::get(o, s[3]))) }
pub fn put_rectf(t: &mut Thread, o: Ref, r: Rect) -> R<()> { if o != 0 { let s = sides(t, true)?; for (o_, v) in s.iter().zip([r.left, r.top, r.right, r.bottom]) { heap::put(o, *o_, v); } } Ok(()) }
pub fn get_rect(t: &mut Thread, o: Ref) -> R<sk::IRect> { let s = sides(t, false)?; Ok(sk::IRect::new(heap::get(o, s[0]), heap::get(o, s[1]), heap::get(o, s[2]), heap::get(o, s[3]))) }
pub fn put_rect(t: &mut Thread, o: Ref, r: sk::IRect) -> R<()> { if o != 0 { let s = sides(t, false)?; for (o_, v) in s.iter().zip([r.left, r.top, r.right, r.bottom]) { heap::put(o, *o_, v); } } Ok(()) }
fn pts(v: &[f32], at: usize, n: usize) -> Vec<Point> { v[at..at + n * 2].chunks(2).map(|p| Point::new(p[0], p[1])).collect() }

pub static MATRIX: Table = graphics!("Matrix":
    "nCreate(J)J" => |_, a| boxed(opt::<Matrix>(a, 0).map_or(Matrix::new_identity(), |m| *m)), "nGetNativeFinalizer()J" => |_, _| finalizer::<Matrix>(),
    "nIsIdentity(J)Z" => |_, a| yes(mx(a, 0).is_identity()), "nIsAffine(J)Z" => |_, a| yes(!mx(a, 0).has_perspective()), "nRectStaysRect(J)Z" => |_, a| yes(mx(a, 0).rect_stays_rect()),
    "nReset(J)V" => |_, a| { mx(a, 0).reset(); Ok(0) }, "nSet(JJ)V" => |_, a| { *mx(a, 0) = *mx(a, 2); Ok(0) },
    "nSetTranslate(JFF)V" => |_, a| { mx(a, 0).set_translate((a.f(2), a.f(3))); Ok(0) },
    "nSetScale(JFFFF)V" => |_, a| { mx(a, 0).set_scale((a.f(2), a.f(3)), Point::new(a.f(4), a.f(5))); Ok(0) }, "nSetScale(JFF)V" => |_, a| { mx(a, 0).set_scale((a.f(2), a.f(3)), None); Ok(0) },
    "nSetRotate(JFFF)V" => |_, a| { mx(a, 0).set_rotate(a.f(2), Point::new(a.f(3), a.f(4))); Ok(0) }, "nSetRotate(JF)V" => |_, a| { mx(a, 0).set_rotate(a.f(2), None); Ok(0) },
    "nSetSinCos(JFFFF)V" => |_, a| { mx(a, 0).set_sin_cos((a.f(2), a.f(3)), Point::new(a.f(4), a.f(5))); Ok(0) }, "nSetSinCos(JFF)V" => |_, a| { mx(a, 0).set_sin_cos((a.f(2), a.f(3)), None); Ok(0) },
    "nSetSkew(JFFFF)V" => |_, a| { mx(a, 0).set_skew((a.f(2), a.f(3)), Point::new(a.f(4), a.f(5))); Ok(0) }, "nSetSkew(JFF)V" => |_, a| { mx(a, 0).set_skew((a.f(2), a.f(3)), None); Ok(0) },
    "nSetConcat(JJJ)V" => |_, a| { let m = Matrix::concat(mx(a, 2), mx(a, 4)); *mx(a, 0) = m; Ok(0) },
    "nPreTranslate(JFF)V" => |_, a| { mx(a, 0).pre_translate((a.f(2), a.f(3))); Ok(0) }, "nPostTranslate(JFF)V" => |_, a| { mx(a, 0).post_translate((a.f(2), a.f(3))); Ok(0) },
    "nPreScale(JFFFF)V" => |_, a| { mx(a, 0).pre_scale((a.f(2), a.f(3)), Point::new(a.f(4), a.f(5))); Ok(0) }, "nPreScale(JFF)V" => |_, a| { mx(a, 0).pre_scale((a.f(2), a.f(3)), None); Ok(0) },
    "nPostScale(JFFFF)V" => |_, a| { mx(a, 0).post_scale((a.f(2), a.f(3)), Point::new(a.f(4), a.f(5))); Ok(0) }, "nPostScale(JFF)V" => |_, a| { mx(a, 0).post_scale((a.f(2), a.f(3)), None); Ok(0) },
    "nPreRotate(JFFF)V" => |_, a| { mx(a, 0).pre_rotate(a.f(2), Point::new(a.f(3), a.f(4))); Ok(0) }, "nPreRotate(JF)V" => |_, a| { mx(a, 0).pre_rotate(a.f(2), None); Ok(0) },
    "nPostRotate(JFFF)V" => |_, a| { mx(a, 0).post_rotate(a.f(2), Point::new(a.f(3), a.f(4))); Ok(0) }, "nPostRotate(JF)V" => |_, a| { mx(a, 0).post_rotate(a.f(2), None); Ok(0) },
    "nPreSkew(JFFFF)V" => |_, a| { mx(a, 0).pre_skew((a.f(2), a.f(3)), Point::new(a.f(4), a.f(5))); Ok(0) }, "nPreSkew(JFF)V" => |_, a| { mx(a, 0).pre_skew((a.f(2), a.f(3)), None); Ok(0) },
    "nPostSkew(JFFFF)V" => |_, a| { mx(a, 0).post_skew((a.f(2), a.f(3)), Point::new(a.f(4), a.f(5))); Ok(0) }, "nPostSkew(JFF)V" => |_, a| { mx(a, 0).post_skew((a.f(2), a.f(3)), None); Ok(0) },
    "nPreConcat(JJ)V" => |_, a| { let o = *mx(a, 2); mx(a, 0).pre_concat(&o); Ok(0) }, "nPostConcat(JJ)V" => |_, a| { let o = *mx(a, 2); mx(a, 0).post_concat(&o); Ok(0) },
    "nSetRectToRect(JLandroid/graphics/RectF;Landroid/graphics/RectF;I)Z" => |t, a| {
        let (s, d) = (get_rectf(t, a.r(2))?, get_rectf(t, a.r(3))?);
        let m = Matrix::rect_to_rect(s, d, [ScaleToFit::Fill, ScaleToFit::Start, ScaleToFit::Center, ScaleToFit::End][a.u(4) & 3]);
        *mx(a, 0) = m.unwrap_or(Matrix::new_identity());
        yes(m.is_some())
    },
    "nSetPolyToPoly(J[FI[FII)Z" => |_, a| { let n = a.u(6); let m = Matrix::poly_to_poly(&pts(array(a.r(2)), a.u(3), n), &pts(array(a.r(4)), a.u(5), n)); if let Some(m) = m { *mx(a, 0) = m; } yes(m.is_some()) },
    "nInvert(JJ)Z" => |_, a| { let i = mx(a, 0).invert(); if let (Some(i), Some(o)) = (i, opt::<Matrix>(a, 2)) { *o = i; } yes(i.is_some()) },
    "nMapPoints(J[FI[FIIZ)V" => |t, a| {
        let (d, s, n) = (a.u(3), a.u(5), a.i(6));
        if n < 0 || a.i(3) < 0 || a.i(5) < 0 || array_len(a.r(2)) < d + n as usize * 2 || array_len(a.r(4)) < s + n as usize * 2 { return Err(t.throw("Ljava/lang/ArrayIndexOutOfBoundsException;", "")); }
        let src = pts(array(a.r(4)), s, n as usize);
        let mut o = src.clone();
        if a.b(7) { mx(a, 0).map_points(&mut o, &src); } else { mx(a, 0).map_vectors(&mut o, &src); }
        for (p, q) in array_mut::<f32>(a.r(2))[d..].chunks_mut(2).zip(o) { p[0] = q.x; p[1] = q.y; }
        Ok(0)
    },
    "nMapRect(JLandroid/graphics/RectF;Landroid/graphics/RectF;)Z" => |t, a| { let s = get_rectf(t, a.r(3))?; let (r, k) = mx(a, 0).map_rect(s); put_rectf(t, a.r(2), r)?; yes(k) },
    "nMapRadius(JF)F" => |_, a| fl(mx(a, 0).map_radius(a.f(2)).unwrap_or(0.)),
    "nGetValues(J[F)V" => |_, a| { let mut v = [0.; 9]; mx(a, 0).get_9(&mut v); array_mut::<f32>(a.r(2))[..9].copy_from_slice(&v); Ok(0) },
    "nSetValues(J[F)V" => |_, a| { mx(a, 0).set_9(array::<f32>(a.r(2))[..9].try_into().unwrap()); Ok(0) },
    "nEquals(JJ)Z" => |_, a| yes(mx(a, 0) == mx(a, 2)),
);

// ---- путь: Skia строит его отдельным объектом, поэтому держим оба ----
pub struct Pb { b: PathBuilder, done: Option<Path> }
impl Pb {
    pub fn new(p: Path) -> Pb { let mut b = PathBuilder::new_path(&p); b.set_fill_type(p.fill_type()); Pb { b, done: Some(p) } }
    pub fn path(&mut self) -> &Path { self.done.get_or_insert_with(|| self.b.snapshot()) }
    pub fn b(&mut self) -> &mut PathBuilder { self.done = None; &mut self.b }
    pub fn set(&mut self, p: Path) { *self = Pb::new(p); }
}
fn pb(a: A, i: usize) -> &'static mut Pb { obj(a, i) }
pub fn path(a: A, i: usize) -> Path { pb(a, i).path().clone() }
fn dir(v: i32) -> PathDirection { if v == 0 { PathDirection::CW } else { PathDirection::CCW } }
pub fn fill_type(v: i32) -> PathFillType { [PathFillType::Winding, PathFillType::EvenOdd, PathFillType::InverseWinding, PathFillType::InverseEvenOdd][v as usize & 3] }
/// Относительные команды начинаются с нуля, если путь пуст.
fn start(b: &mut PathBuilder) -> &mut PathBuilder { if b.is_empty() { b.move_to((0., 0.)); } b }
fn radii(v: &[f32], r: Rect) -> RRect { let p: Vec<Point> = v.chunks(2).take(4).map(|c| Point::new(c[0], c[1])).collect(); RRect::new_rect_radii(r, &p.try_into().unwrap()) }

pub static PATH: Table = graphics!("Path":
    "nInit()J" => |_, _| boxed(Pb::new(Path::default())), "nInit(J)J" => |_, a| boxed(Pb::new(opt::<Pb>(a, 0).map_or(Path::default(), |p| p.path().clone()))), "nGetFinalizer()J" => |_, _| finalizer::<Pb>(),
    "nReset(J)V" => |_, a| { pb(a, 0).set(Path::default()); Ok(0) }, "nRewind(J)V" => |_, a| { let f = pb(a, 0).b.fill_type(); let b = pb(a, 0).b(); b.reset(); b.set_fill_type(f); Ok(0) }, "nSet(JJ)V" => |_, a| { let p = path(a, 2); pb(a, 0).set(p); Ok(0) },
    "nIsConvex(J)Z" => |_, a| yes(pb(a, 0).path().is_convex()), "nIsEmpty(J)Z" => |_, a| yes(pb(a, 0).path().is_empty()), "nGetFillType(J)I" => |_, a| Ok(pb(a, 0).b.fill_type() as u64), "nSetFillType(JI)V" => |_, a| { pb(a, 0).b().set_fill_type(fill_type(a.i(2))); Ok(0) },
    "nIsRect(JLandroid/graphics/RectF;)Z" => |t, a| { let r = pb(a, 0).path().is_rect(); if let Some((r, ..)) = r { put_rectf(t, a.r(2), r)?; } yes(r.is_some()) },
    "nComputeBounds(JLandroid/graphics/RectF;)V" => |t, a| { let r = *pb(a, 0).path().bounds(); put_rectf(t, a.r(2), r)?; Ok(0) },
    "nIncReserve(JI)V" => nop_g,
    "nMoveTo(JFF)V" => |_, a| { pb(a, 0).b().move_to((a.f(2), a.f(3))); Ok(0) }, "nRMoveTo(JFF)V" => |_, a| { start(pb(a, 0).b()).r_move_to((a.f(2), a.f(3))); Ok(0) },
    "nLineTo(JFF)V" => |_, a| { start(pb(a, 0).b()).line_to((a.f(2), a.f(3))); Ok(0) }, "nRLineTo(JFF)V" => |_, a| { start(pb(a, 0).b()).r_line_to((a.f(2), a.f(3))); Ok(0) },
    "nQuadTo(JFFFF)V" => |_, a| { start(pb(a, 0).b()).quad_to((a.f(2), a.f(3)), (a.f(4), a.f(5))); Ok(0) }, "nRQuadTo(JFFFF)V" => |_, a| { start(pb(a, 0).b()).r_quad_to((a.f(2), a.f(3)), (a.f(4), a.f(5))); Ok(0) },
    "nCubicTo(JFFFFFF)V" => |_, a| { start(pb(a, 0).b()).cubic_to((a.f(2), a.f(3)), (a.f(4), a.f(5)), (a.f(6), a.f(7))); Ok(0) }, "nRCubicTo(JFFFFFF)V" => |_, a| { start(pb(a, 0).b()).r_cubic_to((a.f(2), a.f(3)), (a.f(4), a.f(5)), (a.f(6), a.f(7))); Ok(0) },
    "nArcTo(JFFFFFFZ)V" => |_, a| { pb(a, 0).b().arc_to(rectf(a, 2), a.f(6), a.f(7), a.b(8)); Ok(0) }, "nClose(J)V" => |_, a| { pb(a, 0).b().close(); Ok(0) },
    "nAddRect(JFFFFI)V" => |_, a| { pb(a, 0).b().add_rect(rectf(a, 2), dir(a.i(6)), None); Ok(0) }, "nAddOval(JFFFFI)V" => |_, a| { pb(a, 0).b().add_oval(rectf(a, 2), dir(a.i(6)), None); Ok(0) },
    "nAddCircle(JFFFI)V" => |_, a| { pb(a, 0).b().add_circle((a.f(2), a.f(3)), a.f(4), dir(a.i(5))); Ok(0) }, "nAddArc(JFFFFFF)V" => |_, a| { pb(a, 0).b().add_arc(rectf(a, 2), a.f(6), a.f(7)); Ok(0) },
    "nAddRoundRect(JFFFFFFI)V" => |_, a| { pb(a, 0).b().add_rrect(RRect::new_rect_xy(rectf(a, 2), a.f(6), a.f(7)), dir(a.i(8)), None); Ok(0) },
    "nAddRoundRect(JFFFF[FI)V" => |_, a| { pb(a, 0).b().add_rrect(radii(array(a.r(6)), rectf(a, 2)), dir(a.i(7)), None); Ok(0) },
    "nAddPath(JJFF)V" => |_, a| { let p = path(a, 2); pb(a, 0).b().add_path_with_offset(&p, (a.f(4), a.f(5)), None); Ok(0) }, "nAddPath(JJ)V" => |_, a| { let p = path(a, 2); pb(a, 0).b().add_path(&p, None); Ok(0) },
    "nAddPath(JJJ)V" => |_, a| { let p = path(a, 2); pb(a, 0).b().add_path_with_transform(&p, mx(a, 4), None); Ok(0) },
    "nOffset(JFF)V" => |_, a| { pb(a, 0).b().offset((a.f(2), a.f(3))); Ok(0) }, "nSetLastPoint(JFF)V" => |_, a| { pb(a, 0).b().set_last_pt((a.f(2), a.f(3))); Ok(0) },
    "nTransform(JJJ)V" => |_, a| { let p = path(a, 0).make_transform(mx(a, 2)); (if a.j(4) == 0 { pb(a, 0) } else { pb(a, 4) }).set(p); Ok(0) }, "nTransform(JJ)V" => |_, a| { let p = path(a, 0).make_transform(mx(a, 2)); pb(a, 0).set(p); Ok(0) },
    "nOp(JJIJ)Z" => |_, a| { use sk::PathOp as O; let r = path(a, 0).op(&path(a, 2), [O::Difference, O::Intersect, O::Union, O::XOR, O::ReverseDifference][a.u(4) % 5]); let k = r.is_some(); if let Some(r) = r { pb(a, 5).set(r); } yes(k) },
    "nApproximate(JF)[F" => |t, a| {
        // тройки (доля длины, x, y); концы — точь-в-точь как в пути
        let all = flatten(&path(a, 0), a.f(2));
        let len: f32 = all.windows(2).map(|w| if w[1].0 { 0. } else { Point::distance(w[0].1, w[1].1) }).sum();
        let o = t.array_of("F", all.len() * 3)?;
        let mut at = 0.;
        for (i, c) in array_mut::<f32>(o).chunks_mut(3).enumerate() {
            if i > 0 && !all[i].0 { at += Point::distance(all[i - 1].1, all[i].1); }
            let f = if i + 1 == all.len() && len > 0. { 1. } else if len > 0. { at / len } else { 0. };
            c.copy_from_slice(&[f, all[i].1.x, all[i].1.y]);
        }
        Ok(o as u64)
    },
);
/// Ломаная с погрешностью не больше заданной; true у точки — начало нового контура.
fn flatten(p: &Path, err: f32) -> Vec<(bool, Point)> {
    use sk::PathVerb as V;
    let e2 = err * err;
    let mut out: Vec<(bool, Point)> = vec![];
    let mut cur = Point::default();
    let mut first = cur;
    fn cut(f: &dyn Fn(f32) -> Point, a: (f32, Point), b: (f32, Point), e2: f32, deep: u32, out: &mut Vec<(bool, Point)>) {
        let t = (a.0 + b.0) / 2.;
        let m = f(t);
        let d = m - (a.1 + b.1) * 0.5;
        if deep < 12 && (deep < 1 || d.x * d.x + d.y * d.y > e2) { cut(f, a, (t, m), e2, deep + 1, out); out.push((false, m)); cut(f, (t, m), b, e2, deep + 1, out); }
    }
    for r in p.iter() {
        let v = r.points();
        let end = v.last().copied().unwrap_or(cur);
        let k = |i: usize| v[v.len() - i];
        let s = cur;
        match r.verb() {
            V::Move => { first = end; out.push((true, end)); }
            V::Line => out.push((false, end)),
            V::Quad => { let c = k(2); cut(&|t| s * ((1. - t) * (1. - t)) + c * (2. * t * (1. - t)) + end * (t * t), (0., s), (1., end), e2, 0, &mut out); out.push((false, end)); }
            V::Conic => { let (c, w) = (k(2), r.conic_weight()); cut(&|t| { let (x, y, z) = ((1. - t) * (1. - t), 2. * w * t * (1. - t), t * t); (s * x + c * y + end * z) * (1. / (x + y + z)) }, (0., s), (1., end), e2, 0, &mut out); out.push((false, end)); }
            V::Cubic => { let (c, d) = (k(3), k(2)); cut(&|t| { let u = 1. - t; s * (u * u * u) + c * (3. * u * u * t) + d * (3. * u * t * t) + end * (t * t * t) }, (0., s), (1., end), e2, 0, &mut out); out.push((false, end)); }
            _ => { if cur != first { out.push((false, first)); } cur = first; continue; }
        }
        cur = end;
    }
    if out.is_empty() { out.push((true, Point::default())); }
    if out.len() == 1 { let q = out[0].1; out.push((false, q)); }
    out
}
pub fn nop_g(_: &mut Thread, _: A) -> R<u64> { Ok(0) }

struct Pm { m: sk::PathMeasure }
fn pm(a: A) -> &'static mut sk::PathMeasure { &mut obj::<Pm>(a, 0).m }
pub static MEASURE: Table = graphics!("PathMeasure":
    "native_create(JZ)J" => |_, a| boxed(Pm { m: sk::PathMeasure::new(&opt::<Pb>(a, 0).map_or(Path::default(), |p| p.path().clone()), a.b(2), None) }), "native_destroy(J)V" => |_, a| { drop_box::<Pm>(a.j(0) as usize); Ok(0) },
    "native_setPath(JJZ)V" => |_, a| { pm(a).set_path(&opt::<Pb>(a, 2).map_or(Path::default(), |p| p.path().clone()), a.b(4)); Ok(0) }, "native_getLength(J)F" => |_, a| fl(pm(a).length()), "native_isClosed(J)Z" => |_, a| yes(pm(a).is_closed()), "native_nextContour(J)Z" => |_, a| yes(pm(a).next_contour()),
    "native_getPosTan(JF[F[F)Z" => |_, a| { let r = pm(a).pos_tan(a.f(2)); if let Some((p, v)) = r { for (o, q) in [(a.r(3), p), (a.r(4), v)] { if o != 0 { array_mut::<f32>(o)[..2].copy_from_slice(&[q.x, q.y]); } } } yes(r.is_some()) },
    "native_getMatrix(JFJI)Z" => |_, a| { let r = pm(a).matrix(a.f(2), sk::path_measure::MatrixFlags::from_bits_truncate(a.i(5) as u32)); if let Some(m) = r { *mx(a, 3) = m; } yes(r.is_some()) },
    "native_getSegment(JFFJZ)Z" => |_, a| yes(pm(a).get_segment(a.f(2), a.f(3), pb(a, 4).b(), a.b(6))),
);

fn rg(a: A, i: usize) -> &'static mut Region { obj(a, i) }
fn me(t: &mut Thread, o: Ref) -> R<&'static mut Region> { let p: i64 = heap::get(o, joff!(t, "Landroid/graphics/Region;", "mNativeRegion", "J")); Ok(unsafe { &mut *(p as usize as *mut Region) }) }
fn rop(v: i32) -> sk::region::RegionOp { use sk::region::RegionOp::*; [Difference, Intersect, Union, XOR, ReverseDifference, Replace][v as usize % 6] }
fn ir(a: A, i: usize) -> sk::IRect { sk::IRect::new(a.i(i), a.i(i + 1), a.i(i + 2), a.i(i + 3)) }
pub static REGION: Table = graphics!("Region":
    "nativeConstructor()J" => |_, _| boxed(Region::new()), "nativeDestructor(J)V" => |_, a| { drop_box::<Region>(a.j(0) as usize); Ok(0) },
    "nativeSetRegion(JJ)V" => |_, a| { let o = rg(a, 2).clone(); rg(a, 0).set(&o); Ok(0) }, "nativeSetRect(JIIII)Z" => |_, a| yes(rg(a, 0).set_rect(ir(a, 2))), "nativeSetPath(JJJ)Z" => |_, a| { let c = rg(a, 4).clone(); yes(rg(a, 0).set_path(&path(a, 2), &c)) },
    "nativeGetBounds(JLandroid/graphics/Rect;)Z" => |t, a| { let r = *rg(a, 0).bounds(); put_rect(t, a.r(2), r)?; yes(!rg(a, 0).is_empty()) },
    "nativeGetBoundaryPath(JJ)Z" => |_, a| { let p = rg(a, 0).boundary_path(); let k = p.is_some(); pb(a, 2).set(p.unwrap_or_default()); yes(k) },
    "nativeOp(JIIIII)Z" => |_, a| yes(rg(a, 0).op_rect(ir(a, 2), rop(a.i(6)))), "nativeOp(JLandroid/graphics/Rect;JI)Z" => |t, a| { let r = get_rect(t, a.r(2))?; let o = rg(a, 3).clone(); yes(rg(a, 0).op_rect_region(r, &o, rop(a.i(5)))) },
    "nativeOp(JJJI)Z" => |_, a| { let (x, y) = (rg(a, 2).clone(), rg(a, 4).clone()); let r = rg(a, 0); r.set(&x); yes(r.op_region(&y, rop(a.i(6)))) },
    "nativeEquals(JJ)Z" => |_, a| yes(rg(a, 0) == rg(a, 2)), "nativeToString(J)Ljava/lang/String;" => |t, a| { let s = sk::region::Iterator::new(rg(a, 0)).fold(String::new(), |s, r| format!("{s}({},{},{},{})", r.left, r.top, r.right, r.bottom)); Ok(t.string(&format!("SkRegion({s})"))? as u64) },
    "isEmpty()Z" => |t, a| yes(me(t, a.r(0))?.is_empty()), "isRect()Z" => |t, a| yes(me(t, a.r(0))?.is_rect()), "isComplex()Z" => |t, a| yes(me(t, a.r(0))?.is_complex()),
    "contains(II)Z" => |t, a| yes(me(t, a.r(0))?.contains_point((a.i(1), a.i(2)).into())), "quickContains(IIII)Z" => |t, a| yes(me(t, a.r(0))?.quick_contains(ir(a, 1))), "quickReject(IIII)Z" => |t, a| yes(me(t, a.r(0))?.quick_reject_rect(ir(a, 1))),
    "quickReject(Landroid/graphics/Region;)Z" => |t, a| { let o = me(t, a.r(1))?; yes(me(t, a.r(0))?.quick_reject_region(o)) },
    "translate(IILandroid/graphics/Region;)V" => |t, a| { let r = me(t, a.r(0))?.translated((a.i(1), a.i(2))); let d = if a.r(3) == 0 { a.r(0) } else { a.r(3) }; me(t, d)?.set(&r); Ok(0) },
    "scale(FLandroid/graphics/Region;)V" => |t, a| { let k = a.f(1); let rs: Vec<_> = sk::region::Iterator::new(me(t, a.r(0))?).map(|r| { let f = |v: i32| (v as f32 * k + 0.5) as i32; sk::IRect::new(f(r.left), f(r.top), f(r.right), f(r.bottom)) }).collect(); let d = if a.r(2) == 0 { a.r(0) } else { a.r(2) }; me(t, d)?.set_rects(&rs); Ok(0) },
);
struct Walk(Vec<sk::IRect>);
pub static REGION_IT: Table = graphics!("RegionIterator":
    "nativeConstructor(J)J" => |_, a| { let mut v: Vec<_> = sk::region::Iterator::new(rg(a, 0)).collect(); v.reverse(); boxed(Walk(v)) }, "nativeDestructor(J)V" => |_, a| { drop_box::<Walk>(a.j(0) as usize); Ok(0) },
    "nativeNext(JLandroid/graphics/Rect;)Z" => |t, a| match obj::<Walk>(a, 0).0.pop() { Some(r) => { put_rect(t, a.r(2), r)?; Ok(1) } None => Ok(0) },
);

fn parse(t: &mut Thread, s: Ref, n: i32) -> R<PathData> { let c = chars(s); PathData::parse(&String::from_utf16_lossy(&c[..(n.max(0) as usize).min(c.len())])).map_err(|e| iae(t, &e)) }
pub static PARSER: Table = &[
    ("Landroid/util/PathParser;->nParseStringForPath(JLjava/lang/String;I)V", |t, a| { let d = parse(t, a.r(2), a.i(3))?; pb(a, 0).set(d.path()); Ok(0) }),
    ("Landroid/util/PathParser;->nCreatePathDataFromString(Ljava/lang/String;I)J", |t, a| { let d = parse(t, a.r(0), a.i(1))?; boxed(d) }),
    ("Landroid/util/PathParser;->nCreateEmptyPathData()J", |_, _| boxed(PathData::default())), ("Landroid/util/PathParser;->nCreatePathData(J)J", |_, a| boxed(obj::<PathData>(a, 0).clone())),
    ("Landroid/util/PathParser;->nFinalize(J)V", |_, a| { drop_box::<PathData>(a.j(0) as usize); Ok(0) }),
    ("Landroid/util/PathParser;->nCanMorph(JJ)Z", |_, a| yes(obj::<PathData>(a, 0).can_morph(obj(a, 2)))),
    ("Landroid/util/PathParser;->nSetPathData(JJ)V", |_, a| { *obj::<PathData>(a, 0) = obj::<PathData>(a, 2).clone(); Ok(0) }),
    ("Landroid/util/PathParser;->nInterpolatePathData(JJJF)Z", |_, a| { let (x, y) = (obj::<PathData>(a, 2), obj::<PathData>(a, 4)); let k = x.can_morph(y); if k { *obj::<PathData>(a, 0) = x.mix(y, a.f(6)); } yes(k) }),
    ("Landroid/util/PathParser;->nCreatePathFromPathData(JJ)V", |_, a| { pb(a, 0).set(obj::<PathData>(a, 2).path()); Ok(0) }),
    ("Landroid/graphics/Color;->nativeRGBToHSV(III[F)V", |_, a| {
        let (r, g, b) = (a.i(0) as f32 / 255., a.i(1) as f32 / 255., a.i(2) as f32 / 255.);
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let d = max - min;
        let mut h = if d == 0. { 0. } else if r == max { (g - b) / d } else if g == max { 2. + (b - r) / d } else { 4. + (r - g) / d } * 60.;
        if h < 0. { h += 360.; }
        array_mut::<f32>(a.r(3))[..3].copy_from_slice(&[h, if max == 0. { 0. } else { d / max }, max]);
        Ok(0)
    }),
    ("Landroid/graphics/Color;->nativeHSVToColor(I[F)I", |_, a| {
        let v = array::<f32>(a.r(1));
        let (s, x) = (v[1].clamp(0., 1.), v[2].clamp(0., 1.));
        let h = if v[0] < 0. || v[0] >= 360. { 0. } else { v[0] / 60. };
        let f = h.fract();
        let (p, q, w) = (x * (1. - s), x * (1. - s * f), x * (1. - s * (1. - f)));
        let (r, g, b) = match h as i32 { 0 => (x, w, p), 1 => (q, x, p), 2 => (p, x, w), 3 => (p, q, x), 4 => (w, p, x), _ => (x, p, q) };
        let k = |v: f32| (v * 255. + 0.5) as u32;
        Ok(((a.i(0) as u32) << 24 | k(r) << 16 | k(g) << 8 | k(b)) as u64)
    }),
];
