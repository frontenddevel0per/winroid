//! Canvas: сразу в картинку (BaseCanvas) и запись в узел (BaseRecordingCanvas) — один и тот же код.
use super::{geom::*, node::Prop, paint::*, *};
use crate::gfx::{layout::*, rect, sampling, vector::Tree, Bm, Cv, Node, Op};
use skia_safe::{self as sk, canvas::{lattice::RectType, Lattice, PointMode}, BlendMode, ClipOp, Color, ColorFilter, ColorSpace, Image, Matrix, Paint, Point, RRect, Rect};
use std::sync::Arc;

pub fn cv(a: A, i: usize) -> &'static mut Cv { obj(a, i) }
/// Нарисовать фигуру: сначала тень, потом сама.
fn shape_op(c: &mut Cv, p: &Pt, f: impl Fn(&sk::Canvas, &Paint) + 'static) {
    let q = p.p.clone();
    match p.shadow { Some(s) => { let (d, sp) = shadow_paint(&q, s); c.op(move |c| { c.save(); c.translate(d); f(c, &sp); c.restore(); f(c, &q); }) } None => c.op(move |c| f(c, &q)) }
}
/// Кисть для картинки: без кисти — просто картинка.
fn image_paint(p: Option<&mut Pt>) -> (Paint, bool) { match p { Some(p) => (p.p.clone(), p.filter()), None => (Paint::default(), true) } }
fn draw_image(c: &mut Cv, i: Image, src: Option<Rect>, dst: Rect, p: Paint, filter: bool) {
    let s = sampling(filter);
    c.op(move |c| { c.draw_image_rect_with_sampling_options(&i, src.as_ref().map(|r| (r, sk::canvas::SrcRectConstraint::Strict)), dst, s, &p); });
}
fn density(a: i32, b: i32) -> f32 { if a > 0 && b > 0 && a != b { a as f32 / b as f32 } else { 1. } }
fn points(o: Ref, at: usize, n: usize) -> Vec<Point> { array::<f32>(o)[at..at + n].chunks_exact(2).map(|p| Point::new(p[0], p[1])).collect() }
fn text_run(c: &mut Cv, t: &[u16], x: f32, y: f32, rtl: bool, p: &Pt) {
    if t.is_empty() { return; }
    let s = shape(t, rtl, p);
    c.op(drawer(s.clone(), x - align(p, s.width), y, p));
}
fn on_path(c: &mut Cv, t: &[u16], q: &sk::Path, h: f32, v: f32, p: &Pt) {
    let s = shape(t, false, p);
    let (q, pp) = (q.clone(), p.p.clone());
    let al = p.align;
    c.op(move |c| {
        let mut m = sk::PathMeasure::new(&q, false, None);
        let len = m.length();
        let from = h + match al { 1 => (len - s.width) / 2., 2 => len - s.width, _ => 0. };
        for r in &s.runs { for (k, (g, at)) in r.glyphs.iter().zip(&r.at).enumerate() {
            let w = r.at.get(k + 1).map_or(s.width, |n| n.x) - at.x;
            let Some((o, d)) = m.pos_tan(from + at.x + w / 2.) else { continue };
            c.save();
            c.translate((o.x, o.y)); c.rotate(d.y.atan2(d.x).to_degrees(), None);
            c.draw_glyphs_at(&[*g], [Point::new(-w / 2., at.y + v)].as_slice(), (0., 0.), &r.font, &pp);
            c.restore();
        } }
    });
}

// ---- девятка (картинка, растягиваемая по полосам) ----
pub struct Nine { pub x: Vec<i32>, pub y: Vec<i32>, pub colors: Vec<u32>, pub pad: [i32; 4] }
impl Nine {
    /// Байты чанка в порядке машины, как их отдаёт BitmapFactory.
    pub fn read(b: &[u8]) -> Option<Nine> {
        let g = |o: usize| b.get(o..o + 4).map(|x| i32::from_le_bytes(x.try_into().unwrap()));
        let (nx, ny, nc) = (*b.get(1)? as usize, *b.get(2)? as usize, *b.get(3)? as usize);
        let v = |at: usize, n: usize| (0..n).map(|i| g(at + i * 4)).collect::<Option<Vec<i32>>>();
        Some(Nine { x: v(32, nx)?, y: v(32 + nx * 4, ny)?, colors: v(32 + (nx + ny) * 4, nc)?.into_iter().map(|c| c as u32).collect(), pad: [g(12)?, g(16)?, g(20)?, g(24)?] })
    }
    /// Чанк npTc из PNG (числа от старшего байта) → порядок машины.
    pub fn native(b: &[u8]) -> Vec<u8> { let mut o = b.to_vec(); for c in o[4..].chunks_exact_mut(4) { c.reverse(); } o }
}
fn nine(c: &mut Cv, i: Image, n: &Nine, d: Rect, p: Paint, filter: bool) {
    let (mut x, mut y) = (n.x.clone(), n.y.clone());
    let (w, h) = (i.width(), i.height());
    x.retain(|v| *v <= w); y.retain(|v| *v <= h);
    let cells = (x.len() + 1) * (y.len() + 1);
    // цвета: 1 — просто картинка, 0 — пусто
    let mut kinds = vec![RectType::Default; cells];
    let mut cols = vec![Color::TRANSPARENT; cells];
    let (nx, ny) = (x.len() + 1 - (x.first() == Some(&0)) as usize - (x.last() == Some(&w)) as usize, y.len() + 1 - (y.first() == Some(&0)) as usize - (y.last() == Some(&h)) as usize);
    if n.colors.len() == nx * ny {
        for (k, &col) in n.colors.iter().enumerate() {
            let at = (k / nx + (y.first() == Some(&0)) as usize) * (x.len() + 1) + k % nx + (x.first() == Some(&0)) as usize;
            match col { 1 => {} 0 => kinds[at] = RectType::Transparent, v => { kinds[at] = RectType::FixedColor; cols[at] = Color::new(v); } }
        }
    }
    c.op(move |c| { c.draw_image_lattice(&i, &Lattice { x_divs: &x, y_divs: &y, rect_types: Some(&kinds), bounds: None, colors: Some(&cols) }, d, if filter { sk::FilterMode::Linear } else { sk::FilterMode::Nearest }, Some(&p)); });
}
pub static NINE: Table = graphics!("NinePatch":
    "isNinePatchChunk([B)Z" => |_, a| yes(a.r(0) != 0 && Nine::read(array(a.r(0))).is_some_and(|_| array_len(a.r(0)) >= 32)),
    "validateNinePatchChunk([B)J" => |t, a| { let b: &[u8] = array(a.r(0)); if b.len() < 32 { return Err(t.throw("Ljava/lang/RuntimeException;", "Array too small for chunk.")); } match Nine::read(b) { Some(n) => boxed(n), None => Err(t.throw("Ljava/lang/RuntimeException;", "bad nine patch chunk")) } },
    "nativeFinalize(J)V" => |_, a| { drop_box::<Nine>(a.j(0) as usize); Ok(0) }, "nativeGetTransparentRegion(JJLandroid/graphics/Rect;)J" => |_, _| Ok(0),
);

macro_rules! both { ($($n:literal => $f:expr),* $(,)?) => {
    pub static DIRECT: Table = graphics!("BaseCanvas": $($n => $f),*);
    pub static RECORD: Table = graphics!("BaseRecordingCanvas": $($n => $f),*);
}; }
both!(
    "nDrawColor(JII)V" => |_, a| { let (c, m) = (argb(a.i(2)), blend(a.i(3))); cv(a, 0).op(move |k| { k.draw_color(c, m); }); Ok(0) },
    "nDrawColor(JJJI)V" => |_, a| { let (c, m) = (color_long(a.j(4), opt::<ColorSpace>(a, 2).map(|x| &*x)), blend(a.i(6))); cv(a, 0).op(move |k| { k.draw_color(c, m); }); Ok(0) },
    "nDrawPaint(JJ)V" => |_, a| { let p = pt(a, 2).p.clone(); cv(a, 0).op(move |c| { c.draw_paint(&p); }); Ok(0) },
    "nDrawPoint(JFFJ)V" => |_, a| { let q = Point::new(a.f(2), a.f(3)); shape_op(cv(a, 0), pt(a, 4), move |c, p| { c.draw_point(q, p); }); Ok(0) },
    "nDrawPoints(J[FIIJ)V" => |_, a| { let v = points(a.r(2), a.u(3), a.u(4)); shape_op(cv(a, 0), pt(a, 5), move |c, p| { c.draw_points(PointMode::Points, &v, p); }); Ok(0) },
    "nDrawLine(JFFFFJ)V" => |_, a| { let r = rectf(a, 2); shape_op(cv(a, 0), pt(a, 6), move |c, p| { c.draw_line((r.left, r.top), (r.right, r.bottom), p); }); Ok(0) },
    "nDrawLines(J[FIIJ)V" => |_, a| { let v = points(a.r(2), a.u(3), a.u(4) & !3); shape_op(cv(a, 0), pt(a, 5), move |c, p| { c.draw_points(PointMode::Lines, &v, p); }); Ok(0) },
    "nDrawRect(JFFFFJ)V" => |_, a| { let r = rectf(a, 2); shape_op(cv(a, 0), pt(a, 6), move |c, p| { c.draw_rect(r, p); }); Ok(0) },
    "nDrawRegion(JJJ)V" => |_, a| { let r = obj::<sk::Region>(a, 2).clone(); shape_op(cv(a, 0), pt(a, 4), move |c, p| { c.draw_region(&r, p); }); Ok(0) },
    "nDrawCircle(JFFFJ)V" => |_, a| { let (q, r) = (Point::new(a.f(2), a.f(3)), a.f(4)); shape_op(cv(a, 0), pt(a, 5), move |c, p| { c.draw_circle(q, r, p); }); Ok(0) },
    "nDrawOval(JFFFFJ)V" => |_, a| { let r = rectf(a, 2); shape_op(cv(a, 0), pt(a, 6), move |c, p| { c.draw_oval(r, p); }); Ok(0) },
    "nDrawArc(JFFFFFFZJ)V" => |_, a| { let (r, s, w, m) = (rectf(a, 2), a.f(6), a.f(7), a.b(8)); shape_op(cv(a, 0), pt(a, 9), move |c, p| { if w.abs() >= 360. { c.draw_oval(r, p); } else { c.draw_arc(r, s, w, m, p); } }); Ok(0) },
    "nDrawRoundRect(JFFFFFFJ)V" => |_, a| { let (r, x, y) = (rectf(a, 2), a.f(6), a.f(7)); shape_op(cv(a, 0), pt(a, 8), move |c, p| { c.draw_round_rect(r, x, y, p); }); Ok(0) },
    "nDrawDoubleRoundRect(JFFFFFFFFFFFFJ)V" => |_, a| { let (o, i) = (RRect::new_rect_xy(rectf(a, 2), a.f(6), a.f(7)), RRect::new_rect_xy(rectf(a, 8), a.f(12), a.f(13))); shape_op(cv(a, 0), pt(a, 14), move |c, p| { c.draw_drrect(o, i, p); }); Ok(0) },
    "nDrawDoubleRoundRect(JFFFF[FFFFF[FJ)V" => |_, a| { let k = |i: usize| { let v = array::<f32>(a.r(i + 4)); RRect::new_rect_radii(rectf(a, i), &[(v[0], v[1]).into(), (v[2], v[3]).into(), (v[4], v[5]).into(), (v[6], v[7]).into()]) }; let (o, i) = (k(2), k(7)); shape_op(cv(a, 0), pt(a, 12), move |c, p| { c.draw_drrect(o, i, p); }); Ok(0) },
    "nDrawPath(JJJ)V" => |_, a| { let q = path(a, 2); shape_op(cv(a, 0), pt(a, 4), move |c, p| { c.draw_path(&q, p); }); Ok(0) },
    "nDrawVertices(JII[FI[FI[II[SIIJ)V" => |_, a| {
        let n = a.u(3);
        let v = points(a.r(4), a.u(5), n);
        let tex = if a.r(6) != 0 { points(a.r(6), a.u(7), n) } else { vec![Point::default(); n / 2] };
        let col: Vec<Color> = if a.r(8) != 0 { array::<i32>(a.r(8))[a.u(9)..a.u(9) + n / 2].iter().map(|&c| argb(c)).collect() } else { vec![pt(a, 13).p.color(); n / 2] };
        let ix = if a.r(10) != 0 { Some(&array::<u16>(a.r(10))[a.u(11)..a.u(11) + a.u(12)]) } else { None };
        let vs = sk::Vertices::new_copy([sk::vertices::VertexMode::Triangles, sk::vertices::VertexMode::TriangleStrip, sk::vertices::VertexMode::TriangleFan][a.u(2) % 3], &v, &tex, &col, ix);
        let p = pt(a, 13).p.clone();
        cv(a, 0).op(move |c| { c.draw_vertices(&vs, BlendMode::Modulate, &p); });
        Ok(0)
    },
    "nDrawBitmap(JJFFJIII)V" => |_, a| {
        let b = obj::<Bm>(a, 2);
        let (p, f) = image_paint(opt(a, 6));
        let k = density(a.i(8), a.i(10));
        let i = b.image();
        let d = Rect::from_xywh(a.f(4), a.f(5), i.width() as f32 * k, i.height() as f32 * k);
        draw_image(cv(a, 0), i, None, d, p, f || k != 1.);
        Ok(0)
    },
    "nDrawBitmap(JJFFFFFFFFJII)V" => |_, a| { let (p, f) = image_paint(opt(a, 12)); draw_image(cv(a, 0), obj::<Bm>(a, 2).image(), Some(rectf(a, 4)), rectf(a, 8), p, f); Ok(0) },
    "nDrawBitmap(J[IIIFFIIZJ)V" => |_, a| {
        let (w, h) = (a.i(7), a.i(8));
        let mut b = Bm::new(w, h, 5, None, true);
        b.has_alpha = a.b(9);
        super::bitmap::put_colors(&b, array(a.r(2)), a.i(3), a.i(4), 0, 0, w, h);
        let (p, f) = image_paint(opt(a, 10));
        draw_image(cv(a, 0), b.image(), None, Rect::from_xywh(a.f(5), a.f(6), w as f32, h as f32), p, f);
        Ok(0)
    },
    "nDrawBitmapMatrix(JJJJ)V" => |_, a| { let (i, m) = (obj::<Bm>(a, 2).image(), *mx(a, 4)); let (p, f) = image_paint(opt(a, 6)); let s = sampling(f); cv(a, 0).op(move |c| { c.save(); c.concat(&m); c.draw_image_with_sampling_options(&i, (0., 0.), s, Some(&p)); c.restore(); }); Ok(0) },
    "nDrawBitmapMesh(JJII[FI[IIJ)V" => |_, a| {
        let (i, mw, mh) = (obj::<Bm>(a, 2).image(), a.u(4), a.u(5));
        let n = (mw + 1) * (mh + 1);
        let v = points(a.r(6), a.u(7), n * 2);
        let tex: Vec<Point> = (0..n).map(|k| Point::new((k % (mw + 1)) as f32 / mw as f32 * i.width() as f32, (k / (mw + 1)) as f32 / mh as f32 * i.height() as f32)).collect();
        let ix: Vec<u16> = (0..mw * mh).flat_map(|k| { let q = (k / mw * (mw + 1) + k % mw) as u16; let w = mw as u16 + 1; [q, q + w, q + 1, q + 1, q + w, q + w + 1] }).collect();
        let vs = sk::Vertices::new_copy(sk::vertices::VertexMode::Triangles, &v, &tex, &vec![Color::WHITE; n], Some(&ix));
        let (mut p, _) = image_paint(opt(a, 10));
        p.set_shader(i.to_shader(None, sampling(true), None));
        cv(a, 0).op(move |c| { c.draw_vertices(&vs, BlendMode::Modulate, &p); });
        Ok(0)
    },
    "nDrawNinePatch(JJJFFFFJII)V" => |_, a| {
        let (c, b, n) = (cv(a, 0), obj::<Bm>(a, 2), obj::<Nine>(a, 4));
        let (p, f) = image_paint(opt(a, 10));
        let (d, k) = (rectf(a, 6), density(a.i(12), a.i(13)));
        if k == 1. { nine(c, b.image(), n, d, p, f); } else { c.save(); c.concat(Matrix::translate((d.left, d.top))); c.concat(Matrix::scale((k, k))); nine(c, b.image(), n, Rect::from_wh(d.width() / k, d.height() / k), p, f); c.restore(); }
        Ok(0)
    },
    "nDrawText(J[CIIFFIJ)V" => |_, a| { let s = a.u(3); text_run(cv(a, 0), &array::<u16>(a.r(2))[s..s + a.u(4)], a.f(5), a.f(6), a.i(7) & 1 != 0, pt(a, 8)); Ok(0) },
    "nDrawText(JLjava/lang/String;IIFFIJ)V" => |_, a| { text_run(cv(a, 0), &chars(a.r(2))[a.u(3)..a.u(4)], a.f(5), a.f(6), a.i(7) & 1 != 0, pt(a, 8)); Ok(0) },
    "nDrawTextRun(J[CIIIIFFZJJ)V" => |_, a| { let s = a.u(3); text_run(cv(a, 0), &array::<u16>(a.r(2))[s..s + a.u(4)], a.f(7), a.f(8), a.b(9), pt(a, 10)); Ok(0) },
    "nDrawTextRun(JLjava/lang/String;IIIIFFZJ)V" => |_, a| { text_run(cv(a, 0), &chars(a.r(2))[a.u(3)..a.u(4)], a.f(7), a.f(8), a.b(9), pt(a, 10)); Ok(0) },
    "nDrawTextOnPath(J[CIIJFFIJ)V" => |_, a| { let s = a.u(3); on_path(cv(a, 0), &array::<u16>(a.r(2))[s..s + a.u(4)], &path(a, 5), a.f(7), a.f(8), pt(a, 10)); Ok(0) },
    "nDrawTextOnPath(JLjava/lang/String;JFFIJ)V" => |_, a| { on_path(cv(a, 0), &chars(a.r(2)), &path(a, 3), a.f(5), a.f(6), pt(a, 8)); Ok(0) },
);
fn clip_op(v: i32) -> ClipOp { if v == 0 { ClipOp::Difference } else { ClipOp::Intersect } }
pub static CANVAS: Table = graphics!("Canvas":
    "nInitRaster(J)J" => |_, a| boxed(Cv::bitmap(opt(a, 0))), "nSetBitmap(JJ)V" => |_, a| { *cv(a, 0) = Cv::bitmap(opt(a, 2)); Ok(0) }, "nGetNativeFinalizer()J" => |_, _| finalizer::<Cv>(), "nFreeCaches()V" => nop_g, "nFreeTextLayoutCaches()V" => nop_g, "nSetCompatibilityVersion(I)V" => nop_g, "nSetDrawFilter(JJ)V" => nop_g,
    "nIsOpaque(J)Z" => |_, a| yes(cv(a, 0).opaque), "nGetWidth(J)I" => |_, a| Ok(cv(a, 0).w as u64), "nGetHeight(J)I" => |_, a| Ok(cv(a, 0).h as u64),
    "nSave(JI)I" => |_, a| Ok(cv(a, 0).save() as u64),
    "nSaveLayer(JFFFFJI)I" => |_, a| { let p = opt::<Pt>(a, 6).map(|p| p.p.clone()); Ok(cv(a, 0).save_layer(Some(rectf(a, 2)), p) as u64) },
    "nSaveLayerAlpha(JFFFFII)I" => |_, a| { let mut p = Paint::default(); p.set_alpha(a.i(6) as u8); Ok(cv(a, 0).save_layer(Some(rectf(a, 2)), Some(p)) as u64) },
    "nSaveUnclippedLayer(JIIII)I" => |_, a| Ok(cv(a, 0).save_layer(Some(rect(a.i(2) as f32, a.i(3) as f32, a.i(4) as f32, a.i(5) as f32)), None) as u64),
    "nRestoreUnclippedLayer(JIJ)V" => |_, a| {
        // затухание краёв прокрутки: кисть стирает край слоя
        let (c, p) = (cv(a, 0), pt(a, 3).p.clone());
        c.op(move |c| { c.draw_paint(&p); });
        c.restore_to(a.i(2));
        Ok(0)
    },
    "nRestore(J)Z" => |_, a| yes(cv(a, 0).restore()), "nRestoreToCount(JI)V" => |_, a| { cv(a, 0).restore_to(a.i(2)); Ok(0) }, "nGetSaveCount(J)I" => |_, a| Ok(cv(a, 0).depth() as u64),
    "nTranslate(JFF)V" => |_, a| { cv(a, 0).concat(Matrix::translate((a.f(2), a.f(3)))); Ok(0) }, "nScale(JFF)V" => |_, a| { cv(a, 0).concat(Matrix::scale((a.f(2), a.f(3)))); Ok(0) }, "nRotate(JF)V" => |_, a| { cv(a, 0).concat(Matrix::rotate_deg(a.f(2))); Ok(0) }, "nSkew(JFF)V" => |_, a| { cv(a, 0).concat(Matrix::skew((a.f(2), a.f(3)))); Ok(0) },
    "nConcat(JJ)V" => |_, a| { let m = *mx(a, 2); cv(a, 0).concat(m); Ok(0) }, "nSetMatrix(JJ)V" => |_, a| { let m = opt::<Matrix>(a, 2).map_or(Matrix::new_identity(), |m| *m); cv(a, 0).set_matrix(m); Ok(0) }, "nGetMatrix(JJ)V" => |_, a| { *mx(a, 2) = cv(a, 0).matrix(); Ok(0) },
    "nClipRect(JFFFFI)Z" => |_, a| yes(cv(a, 0).clip_rect(rectf(a, 2), clip_op(a.i(6)))), "nClipPath(JJI)Z" => |_, a| yes(cv(a, 0).clip_path(path(a, 2), clip_op(a.i(4)))),
    "nGetClipBounds(JLandroid/graphics/Rect;)Z" => |t, a| { let r = cv(a, 0).clip_bounds(); put_rect(t, a.r(2), r)?; yes(!r.is_empty()) },
    "nQuickReject(JFFFF)Z" => |_, a| yes(cv(a, 0).reject(rectf(a, 2))), "nQuickReject(JJ)Z" => |_, a| yes(cv(a, 0).reject(*path(a, 2).bounds())),
);
fn node(a: A, i: usize) -> Arc<Node> { super::node::arc(a, i) }
fn prop(a: A, i: usize) -> Arc<Prop> { obj::<Arc<Prop>>(a, i).clone() }
pub static RECORDING: Table = graphics!("RecordingCanvas":
    "nCreateDisplayListCanvas(JII)J" => |_, a| boxed(Cv::record(a.i(2), a.i(3))), "nResetDisplayListCanvas(JJII)V" => |_, a| { *cv(a, 0) = Cv::record(a.i(4), a.i(5)); Ok(0) }, "nGetMaximumTextureWidth()I" => |_, _| Ok(8192), "nGetMaximumTextureHeight()I" => |_, _| Ok(8192),
    "nFinishRecording(J)J" => |_, a| boxed(cv(a, 0).finish()), "nInsertReorderBarrier(JZ)V" => |_, a| { cv(a, 0).push(Op::Reorder(a.b(2))); Ok(0) }, "nDrawRenderNode(JJ)V" => |_, a| { let n = node(a, 2); cv(a, 0).push(Op::Node(n)); Ok(0) },
    "nCallDrawGLFunction(JJLjava/lang/Runnable;)V" => nop_g, "nDrawTextureLayer(JJ)V" => |_, a| { let v = super::node::arc::<super::soft::View>(a, 2); cv(a, 0).op(move |c| v.draw(c)); Ok(0) }, "nDrawWebViewFunctor(JI)V" => nop_g,
    // круги и рамки ряби: значения меняет анимация между кадрами
    "nDrawCircle(JJJJJ)V" => |_, a| { let (x, y, r, p) = (prop(a, 2), prop(a, 4), prop(a, 6), prop(a, 8)); cv(a, 0).op(move |c| { p.paint(|q| { c.draw_circle((x.f(), y.f()), r.f(), q); }) }); Ok(0) },
    "nDrawRoundRect(JJJJJJJJ)V" => |_, a| { let v: Vec<_> = (1..8).map(|i| prop(a, i * 2)).collect(); cv(a, 0).op(move |c| { v[6].paint(|q| { c.draw_round_rect(rect(v[0].f(), v[1].f(), v[2].f(), v[3].f()), v[4].f(), v[5].f(), q); }) }); Ok(0) },
);
pub fn vector(a: A, t: Arc<Tree>, b: sk::IRect) -> R<u64> {
    let (f, m) = (opt::<ColorFilter>(a, 4).cloned(), a.b(7));
    cv(a, 2).op(move |c| t.draw(c, b, m, f.as_ref()));
    Ok((b.width() * b.height()) as u32 as u64)
}
