//! Paint, цвета, заливки, фильтры, тексты и шрифты.
use super::{geom::*, *};
use crate::{gc, gfx::{font::*, layout::*, sampling, Bm}, heap, joff};
use skia_safe::{self as sk, gradient_shader::Flags, paint, BlendMode, Color, Color4f, ColorFilter, ColorSpace, MaskFilter, Matrix, Paint, PathEffect, Point, Shader, TileMode};
use std::sync::Arc;

pub fn pt(a: A, i: usize) -> &'static mut Pt { obj(a, i) }
pub fn blend(v: i32) -> BlendMode { if (0..=28).contains(&v) { unsafe { std::mem::transmute::<i32, BlendMode>(v) } } else { BlendMode::SrcOver } }
pub fn argb(v: i32) -> Color { Color::new(v as u32) }
/// Цвет long: старшие 32 бита — sRGB, иначе три полуточных числа, прозрачность и номер пространства.
pub fn color_long(v: i64, cs: Option<&ColorSpace>) -> Color4f {
    let v = v as u64;
    if v & 0x3f == 0 { return Color4f::from(Color::new((v >> 32) as u32)); }
    let h = |x: u64| half(x as u16);
    let c = Color4f::new(h(v >> 48), h(v >> 32), h(v >> 16), (v >> 6 & 0x3ff) as f32 / 1023.);
    match cs { Some(s) if !s.is_srgb() => { let mut p = Paint::default(); p.set_color4f(c, Some(s)); p.color4f() } _ => c }
}
pub fn half(h: u16) -> f32 {
    let (s, e, m) = ((h as u32 & 0x8000) << 16, (h >> 10 & 31) as i32, (h & 1023) as f32);
    let v = match e { 0 => m * 2f32.powi(-24), 31 => if m == 0. { f32::INFINITY } else { f32::NAN }, _ => (1. + m / 1024.) * 2f32.powi(e - 15) };
    f32::from_bits(v.to_bits() | s)
}
fn slice(r: Ref, a: usize, b: usize) -> Vec<u16> { let c = array::<u16>(r); c[a.min(c.len())..b.min(c.len())].to_vec() }
fn part(r: Ref, a: usize, b: usize) -> Vec<u16> { let c = chars(r); c[a.min(c.len())..b.min(c.len())].to_vec() }
fn set_flag(p: &mut Pt, f: i32, on: bool) { let v = if on { p.flags | f } else { p.flags & !f }; flags(p, v); }
fn flags(p: &mut Pt, v: i32) { p.flags = v; p.p.set_anti_alias(v & 1 != 0).set_dither(v & 4 != 0); }
fn shader(p: &mut Pt, s: Option<&Sh>) { p.p.set_shader(s.map(|s| s.get())); }
fn advances(t: &mut Thread, p: &Pt, c: &[u16], from: usize, to: usize, rtl: bool, out: Ref, at: usize) -> R<u64> {
    let _ = t;
    let s = shape(&c[from..to], rtl, p);
    if out != 0 { array_mut::<f32>(out)[at..at + s.adv.len()].copy_from_slice(&s.adv); }
    fl(s.width)
}
fn cursor(c: &[u16], from: usize, to: usize, at: usize, op: i32, p: &Pt) -> i32 {
    let s = shape(&c[from..to], false, p);
    // граница буквы: ширина не ноль и не вторая половина пары
    let ok = |i: usize| i <= from || i >= to || (s.adv[i - from] != 0. && !(0xdc00..0xe000).contains(&c[i]));
    let next = |mut i: usize| { if i < to { i += 1; } while !ok(i) { i += 1; } i };
    let prev = |mut i: usize| { i = i.saturating_sub(1).max(from); while !ok(i) { i -= 1; } i };
    (match op { 0 => next(at), 1 => if ok(at) { at } else { next(at) }, 2 => prev(at), 3 => if ok(at) { at } else { prev(at) }, _ => return if ok(at) { at as i32 } else { -1 } }) as i32
}
fn put_bounds(t: &mut Thread, p: &Pt, c: &[u16], o: Ref) -> R<u64> { let s = shape(c, false, p); let r = s.bounds(); put_rect(t, o, outer(r))?; Ok(0) }

pub static PAINT: Table = graphics!("Paint":
    "nInit()J" => |_, _| boxed(Pt::default()), "nInitWithPaint(J)J" => |_, a| boxed(pt(a, 0).clone()), "nGetNativeFinalizer()J" => |_, _| finalizer::<Pt>(), "nReset(J)V" => |_, a| { *pt(a, 0) = Pt::default(); Ok(0) }, "nSet(JJ)V" => |_, a| { *pt(a, 0) = pt(a, 2).clone(); Ok(0) },
    "nGetFlags(J)I" => |_, a| Ok(pt(a, 0).flags as u32 as u64), "nSetFlags(JI)V" => |_, a| { flags(pt(a, 0), a.i(2)); Ok(0) },
    "nSetAntiAlias(JZ)V" => |_, a| { set_flag(pt(a, 0), 1, a.b(2)); Ok(0) }, "nSetFilterBitmap(JZ)V" => |_, a| { set_flag(pt(a, 0), 2, a.b(2)); Ok(0) }, "nSetDither(JZ)V" => |_, a| { set_flag(pt(a, 0), 4, a.b(2)); Ok(0) }, "nSetUnderlineText(JZ)V" => |_, a| { set_flag(pt(a, 0), 8, a.b(2)); Ok(0) },
    "nSetStrikeThruText(JZ)V" => |_, a| { set_flag(pt(a, 0), 16, a.b(2)); Ok(0) }, "nSetFakeBoldText(JZ)V" => |_, a| { set_flag(pt(a, 0), 32, a.b(2)); Ok(0) }, "nSetLinearText(JZ)V" => |_, a| { set_flag(pt(a, 0), 64, a.b(2)); Ok(0) }, "nSetSubpixelText(JZ)V" => |_, a| { set_flag(pt(a, 0), 128, a.b(2)); Ok(0) },
    "nGetHinting(J)I" => |_, a| Ok(pt(a, 0).hinting as u64), "nSetHinting(JI)V" => |_, a| { pt(a, 0).hinting = a.i(2); Ok(0) },
    "nSetColor(JI)V" => |_, a| { pt(a, 0).p.set_color(argb(a.i(2))); Ok(0) }, "nSetColor(JJJ)V" => |_, a| { let c = color_long(a.j(4), opt::<ColorSpace>(a, 2).map(|x| &*x)); pt(a, 0).p.set_color4f(c, None); Ok(0) }, "nSetAlpha(JI)V" => |_, a| { pt(a, 0).p.set_alpha(a.i(2) as u8); Ok(0) },
    "nGetStyle(J)I" => |_, a| Ok(pt(a, 0).p.style() as u64), "nSetStyle(JI)V" => |_, a| { pt(a, 0).p.set_style([paint::Style::Fill, paint::Style::Stroke, paint::Style::StrokeAndFill][a.u(2) % 3]); Ok(0) },
    "nGetStrokeWidth(J)F" => |_, a| fl(pt(a, 0).p.stroke_width()), "nSetStrokeWidth(JF)V" => |_, a| { pt(a, 0).p.set_stroke_width(a.f(2)); Ok(0) }, "nGetStrokeMiter(J)F" => |_, a| fl(pt(a, 0).p.stroke_miter()), "nSetStrokeMiter(JF)V" => |_, a| { pt(a, 0).p.set_stroke_miter(a.f(2)); Ok(0) },
    "nGetStrokeCap(J)I" => |_, a| Ok(pt(a, 0).p.stroke_cap() as u64), "nSetStrokeCap(JI)V" => |_, a| { pt(a, 0).p.set_stroke_cap([paint::Cap::Butt, paint::Cap::Round, paint::Cap::Square][a.u(2) % 3]); Ok(0) },
    "nGetStrokeJoin(J)I" => |_, a| Ok(pt(a, 0).p.stroke_join() as u64), "nSetStrokeJoin(JI)V" => |_, a| { pt(a, 0).p.set_stroke_join([paint::Join::Miter, paint::Join::Round, paint::Join::Bevel][a.u(2) % 3]); Ok(0) },
    "nGetFillPath(JJJ)Z" => |_, a| { let mut b = sk::PathBuilder::new(); let k = sk::path_utils::fill_path_with_paint(&path(a, 2), &pt(a, 0).p, &mut b, None, None); obj::<Pb>(a, 4).set(b.detach()); yes(k) },
    "nSetShader(JJ)J" => |_, a| { shader(pt(a, 0), opt::<Sh>(a, 2).map(|s| &*s)); Ok(a.j(2) as u64) }, "nSetColorFilter(JJ)J" => |_, a| { pt(a, 0).p.set_color_filter(opt::<ColorFilter>(a, 2).cloned()); Ok(a.j(2) as u64) },
    "nSetXfermode(JI)V" => |_, a| { pt(a, 0).p.set_blend_mode(blend(a.i(2))); Ok(0) }, "nSetPathEffect(JJ)J" => |_, a| { pt(a, 0).p.set_path_effect(opt::<PathEffect>(a, 2).cloned()); Ok(a.j(2) as u64) }, "nSetMaskFilter(JJ)J" => |_, a| { pt(a, 0).p.set_mask_filter(opt::<Option<MaskFilter>>(a, 2).and_then(|x| x.clone())); Ok(a.j(2) as u64) },
    "nSetShadowLayer(JFFFJJ)V" => |_, a| { let c = color_long(a.j(7), opt::<ColorSpace>(a, 5).map(|x| &*x)).to_color(); pt(a, 0).shadow = (a.f(2) > 0.).then_some((a.f(2), a.f(3), a.f(4), c)); Ok(0) }, "nHasShadowLayer(J)Z" => |_, a| yes(pt(a, 0).shadow.is_some()),
    "nSetTypeface(JJ)V" => |_, a| { pt(a, 0).face = opt::<Face>(a, 2).cloned(); Ok(0) }, "nGetTextAlign(J)I" => |_, a| Ok(pt(a, 0).align as u64), "nSetTextAlign(JI)V" => |_, a| { pt(a, 0).align = a.i(2); Ok(0) },
    "nSetTextLocales(JLjava/lang/String;)I" => |_, _| Ok(0), "nSetTextLocalesByMinikinLocaleListId(JI)V" => nop_g, "nIsElegantTextHeight(J)Z" => |_, a| yes(pt(a, 0).elegant), "nSetElegantTextHeight(JZ)V" => |_, a| { pt(a, 0).elegant = a.b(2); Ok(0) },
    "nGetTextSize(J)F" => |_, a| fl(pt(a, 0).size), "nSetTextSize(JF)V" => |_, a| { if a.f(2) >= 0. { pt(a, 0).size = a.f(2); } Ok(0) }, "nGetTextScaleX(J)F" => |_, a| fl(pt(a, 0).scale), "nSetTextScaleX(JF)V" => |_, a| { pt(a, 0).scale = a.f(2); Ok(0) }, "nGetTextSkewX(J)F" => |_, a| fl(pt(a, 0).skew), "nSetTextSkewX(JF)V" => |_, a| { pt(a, 0).skew = a.f(2); Ok(0) },
    "nGetLetterSpacing(J)F" => |_, a| fl(pt(a, 0).letter), "nSetLetterSpacing(JF)V" => |_, a| { pt(a, 0).letter = a.f(2); Ok(0) }, "nGetWordSpacing(J)F" => |_, a| fl(pt(a, 0).word), "nSetWordSpacing(JF)V" => |_, a| { pt(a, 0).word = a.f(2); Ok(0) },
    "nGetStartHyphenEdit(J)I" => |_, a| Ok(pt(a, 0).hyphen.0 as u64), "nGetEndHyphenEdit(J)I" => |_, a| Ok(pt(a, 0).hyphen.1 as u64), "nSetStartHyphenEdit(JI)V" => |_, a| { pt(a, 0).hyphen.0 = a.i(2); Ok(0) }, "nSetEndHyphenEdit(JI)V" => |_, a| { pt(a, 0).hyphen.1 = a.i(2); Ok(0) },
    "nSetFontFeatureSettings(JLjava/lang/String;)V" => |_, a| { pt(a, 0).features = if a.r(2) == 0 { String::new() } else { text(a.r(2)) }; Ok(0) },
    "nAscent(J)F" => |_, a| fl(pt(a, 0).metrics().ascent), "nDescent(J)F" => |_, a| fl(pt(a, 0).metrics().descent), "nGetUnderlinePosition(J)F" => |_, a| fl(pt(a, 0).metrics().underline), "nGetUnderlineThickness(J)F" => |_, a| fl(pt(a, 0).metrics().underline_w), "nGetStrikeThruPosition(J)F" => |_, a| fl(pt(a, 0).metrics().strike), "nGetStrikeThruThickness(J)F" => |_, a| fl(pt(a, 0).metrics().strike_w),
    "nGetFontMetrics(JLandroid/graphics/Paint$FontMetrics;)F" => |t, a| {
        let (m, o) = (pt(a, 0).metrics(), a.r(2));
        if o != 0 { heap::put(o, joff!(t, "Landroid/graphics/Paint$FontMetrics;", "top", "F"), m.top); heap::put(o, joff!(t, "Landroid/graphics/Paint$FontMetrics;", "ascent", "F"), m.ascent); heap::put(o, joff!(t, "Landroid/graphics/Paint$FontMetrics;", "descent", "F"), m.descent); heap::put(o, joff!(t, "Landroid/graphics/Paint$FontMetrics;", "bottom", "F"), m.bottom); heap::put(o, joff!(t, "Landroid/graphics/Paint$FontMetrics;", "leading", "F"), m.leading); }
        fl(m.descent - m.ascent + m.leading)
    },
    "nGetFontMetricsInt(JLandroid/graphics/Paint$FontMetricsInt;)I" => |t, a| {
        let (m, o) = (pt(a, 0).metrics(), a.r(2));
        let r = |v: f32| (v + 0.5).floor() as i32;
        let (asc, desc, lead) = (r(m.ascent), r(m.descent), r(m.leading));
        if o != 0 { heap::put(o, joff!(t, "Landroid/graphics/Paint$FontMetricsInt;", "top", "I"), m.top.floor() as i32); heap::put(o, joff!(t, "Landroid/graphics/Paint$FontMetricsInt;", "ascent", "I"), asc); heap::put(o, joff!(t, "Landroid/graphics/Paint$FontMetricsInt;", "descent", "I"), desc); heap::put(o, joff!(t, "Landroid/graphics/Paint$FontMetricsInt;", "bottom", "I"), m.bottom.ceil() as i32); heap::put(o, joff!(t, "Landroid/graphics/Paint$FontMetricsInt;", "leading", "I"), lead); }
        Ok((desc - asc + lead) as u32 as u64)
    },
    "nGetTextAdvances(J[CIIIII[FI)F" => |t, a| { let (f, n) = (a.u(3), a.u(4)); let c = array::<u16>(a.r(2)); advances(t, pt(a, 0), c, f, f + n, a.i(7) & 1 != 0, a.r(8), a.u(9)) },
    "nGetTextAdvances(JLjava/lang/String;IIIII[FI)F" => |t, a| { let c = chars(a.r(2)); advances(t, pt(a, 0), &c, a.u(3), a.u(4), a.i(7) & 1 != 0, a.r(8), a.u(9)) },
    "nGetTextRunCursor(J[CIIIII)I" => |_, a| Ok(cursor(array(a.r(3)), a.u(4), a.u(4) + a.u(5), a.u(7), a.i(8), pt(a, 1)) as u32 as u64), "nGetTextRunCursor(JLjava/lang/String;IIIII)I" => |_, a| Ok(cursor(&chars(a.r(3)), a.u(4), a.u(5), a.u(7), a.i(8), pt(a, 1)) as u32 as u64),
    "nGetRunAdvance(J[CIIIIZI)F" => |_, a| { let (s, e) = (a.u(3), a.u(4)); let v = shape(&array::<u16>(a.r(2))[s..e], a.b(7), pt(a, 0)); fl(v.adv[..(a.u(8) - s).min(e - s)].iter().sum()) },
    "nGetOffsetForAdvance(J[CIIIIZF)I" => |_, a| { let (s, e) = (a.u(3), a.u(4)); let v = shape(&array::<u16>(a.r(2))[s..e], a.b(7), pt(a, 0)); let (mut x, want) = (0., a.f(8)); let mut best = (f32::MAX, s); for i in 0..=e - s { let d = (x - want).abs(); if (i == e - s || v.adv[i] != 0.) && d < best.0 { best = (d, s + i); } if i < e - s { x += v.adv[i]; } } Ok(best.1 as u64) },
    "nBreakText(J[CIIFI[F)I" => |_, a| { let (f, n) = (a.u(3), a.i(4)); let k = n.unsigned_abs() as usize; let c = &array::<u16>(a.r(2))[f..f + k]; fit(pt(a, 0), c, n < 0, a.f(5), a.r(7)) },
    "nBreakText(JLjava/lang/String;ZFI[F)I" => |_, a| fit(pt(a, 0), &chars(a.r(2)), !a.b(3), a.f(4), a.r(6)),
    "nGetTextPath(JI[CIIFFJ)V" => |_, a| { let p = text_path(&slice(a.r(3), a.u(4), a.u(4) + a.u(5)), a.f(6), a.f(7), pt(a, 0), a.i(2) & 1 != 0); obj::<Pb>(a, 8).set(p); Ok(0) },
    "nGetTextPath(JILjava/lang/String;IIFFJ)V" => |_, a| { let p = text_path(&part(a.r(3), a.u(4), a.u(5)), a.f(6), a.f(7), pt(a, 0), a.i(2) & 1 != 0); obj::<Pb>(a, 8).set(p); Ok(0) },
    "nGetStringBounds(JLjava/lang/String;IIILandroid/graphics/Rect;)V" => |t, a| put_bounds(t, pt(a, 0), &part(a.r(2), a.u(3), a.u(4)), a.r(6)), "nGetCharArrayBounds(J[CIIILandroid/graphics/Rect;)V" => |t, a| put_bounds(t, pt(a, 0), &slice(a.r(2), a.u(3), a.u(3) + a.u(4)), a.r(6)),
    "nHasGlyph(JILjava/lang/String;)Z" => |_, a| { let s = text(a.r(3)); yes(!s.is_empty() && pt(a, 0).face().is_some_and(|f| s.chars().all(|c| matches!(c as u32, 0xfe0e | 0xfe0f | 0x200d) || f.pick(c).is_some_and(|p| p.font.has(c))))) },
    "nEqualsForTextMeasurement(JJ)Z" => |_, a| { let (x, y) = (pt(a, 0), pt(a, 2)); let k = |p: &Pt| (p.size.to_bits(), p.scale.to_bits(), p.skew.to_bits(), p.letter.to_bits(), p.word.to_bits(), p.flags, p.hyphen, p.features.clone(), p.face.as_ref().map(|f| (Arc::as_ptr(&f.set) as usize, f.weight, f.italic))); yes(k(x) == k(y)) },
);
fn fit(p: &Pt, c: &[u16], back: bool, max: f32, out: Ref) -> R<u64> {
    let s = shape(c, false, p);
    let (mut w, mut n) = (0f32, 0);
    let mut one = |i: usize| -> bool { if w + s.adv[i] > max { return false; } w += s.adv[i]; n += 1; true };
    if back { for i in (0..c.len()).rev() { if !one(i) { break; } } } else { for i in 0..c.len() { if !one(i) { break; } } }
    if out != 0 && array_len(out) > 0 { array_mut::<f32>(out)[0] = w; }
    Ok(n)
}

// ---- заливки ----

/// Заливка со своей матрицей. Картинка изменяемая — пиксели читаются в момент рисования.
pub struct Sh { s: Shader }
impl Sh { pub fn get(&self) -> Shader { self.s.clone() } }
fn sh(s: Option<Shader>, m: Option<&mut Matrix>) -> R<u64> { let s = s.unwrap_or_else(sk::shaders::empty); boxed(Sh { s: match m { Some(m) => s.with_local_matrix(m), None => s } }) }
fn tile(v: i32) -> TileMode { [TileMode::Clamp, TileMode::Repeat, TileMode::Mirror, TileMode::Decal][v as usize & 3] }
fn colors(o: Ref, cs: Option<&ColorSpace>) -> Vec<Color4f> { array::<i64>(o).iter().map(|&c| color_long(c, cs)).collect() }
fn stops(o: Ref, n: usize) -> Option<&'static [f32]> { if o == 0 { return None; } let p = array::<f32>(o); p.get(..n) }
const PM: Flags = Flags::INTERPOLATE_COLORS_IN_PREMUL;
pub static SHADERS: Table = &[
    ("Landroid/graphics/Shader;->nativeGetFinalizer()J", |_, _| finalizer::<Sh>()),
    ("Landroid/graphics/BitmapShader;->nativeCreate(JJII)J", |_, a| { let b = opt::<Bm>(a, 2); sh(b.and_then(|b| b.image().to_shader((tile(a.i(4)), tile(a.i(5))), sampling(true), None)), opt(a, 0)) }),
    ("Landroid/graphics/ComposeShader;->nativeCreate(JJJI)J", |_, a| sh(Some(sk::shaders::blend(blend(a.i(6)), obj::<Sh>(a, 2).get(), obj::<Sh>(a, 4).get())), opt(a, 0))),
    ("Landroid/graphics/LinearGradient;->nativeCreate(JFFFF[J[FIJ)J", |_, a| { let c = colors(a.r(7), opt::<ColorSpace>(a, 10).map(|x| &*x)); sh(sk::gradient_shader::linear((Point::new(a.f(3), a.f(4)), Point::new(a.f(5), a.f(6))), c.as_slice(), stops(a.r(8), c.len()), tile(a.i(9)), PM, None), opt(a, 1)) }),
    ("Landroid/graphics/RadialGradient;->nativeCreate(JFFF[J[FIJ)J", |_, a| { let c = colors(a.r(5), opt::<ColorSpace>(a, 8).map(|x| &*x)); sh(sk::gradient_shader::radial((a.f(2), a.f(3)), a.f(4), c.as_slice(), stops(a.r(6), c.len()), tile(a.i(7)), PM, None), opt(a, 0)) }),
    ("Landroid/graphics/SweepGradient;->nativeCreate(JFF[J[FJ)J", |_, a| { let c = colors(a.r(4), opt::<ColorSpace>(a, 6).map(|x| &*x)); sh(sk::gradient_shader::sweep((a.f(2), a.f(3)), c.as_slice(), stops(a.r(5), c.len()), TileMode::Clamp, None, PM, None), opt(a, 0)) }),
    ("Landroid/graphics/RuntimeShader;->nativeGetFinalizer()J", |_, _| finalizer::<Sh>()),
    ("Landroid/graphics/ColorSpace$Rgb;->nativeGetNativeFinalizer()J", |_, _| finalizer::<ColorSpace>()),
    ("Landroid/graphics/ColorSpace$Rgb;->nativeCreate(FFFFFFF[F)J", |_, a| {
        // параметры a b c d e f g, матрица по столбцам
        let m = array::<f32>(a.r(7));
        let f = sk::ColorSpaceTransferFn { a: a.f(0), b: a.f(1), c: a.f(2), d: a.f(3), e: a.f(4), f: a.f(5), g: a.f(6) };
        let x = sk::ColorSpaceXYZ { vals: [[m[0], m[3], m[6]], [m[1], m[4], m[7]], [m[2], m[5], m[8]]] };
        boxed(ColorSpace::new_rgb(&f, &x).unwrap_or_else(ColorSpace::new_srgb))
    }),
    ("Landroid/graphics/ColorFilter;->nativeGetFinalizer()J", |_, _| finalizer::<ColorFilter>()),
    ("Landroid/graphics/BlendModeColorFilter;->native_CreateBlendModeFilter(II)J", |_, a| cf(sk::color_filters::blend(argb(a.i(0)), blend(a.i(1))))), ("Landroid/graphics/PorterDuffColorFilter;->native_CreateBlendModeFilter(II)J", |_, a| cf(sk::color_filters::blend(argb(a.i(0)), blend(a.i(1))))),
    ("Landroid/graphics/LightingColorFilter;->native_CreateLightingFilter(II)J", |_, a| cf(sk::color_filters::lighting(argb(a.i(0)), argb(a.i(1))))),
    ("Landroid/graphics/ColorMatrixColorFilter;->nativeColorMatrixFilter([F)J", |_, a| { let mut m: [f32; 20] = array::<f32>(a.r(0))[..20].try_into().unwrap(); for i in [4, 9, 14, 19] { m[i] /= 255.; } cf(Some(sk::color_filters::matrix_row_major(&m, None))) }),
    ("Landroid/graphics/PathEffect;->nativeDestructor(J)V", |_, a| { drop_box::<PathEffect>(a.j(0) as usize); Ok(0) }),
    ("Landroid/graphics/DashPathEffect;->nativeCreate([FF)J", |_, a| pe(PathEffect::dash(array(a.r(0)), a.f(1)))), ("Landroid/graphics/CornerPathEffect;->nativeCreate(F)J", |_, a| pe(PathEffect::corner_path(a.f(0)))), ("Landroid/graphics/DiscretePathEffect;->nativeCreate(FF)J", |_, a| pe(PathEffect::discrete(a.f(0), a.f(1), None))),
    ("Landroid/graphics/ComposePathEffect;->nativeCreate(JJ)J", |_, a| pe(Some(PathEffect::compose(obj::<PathEffect>(a, 0).clone(), obj::<PathEffect>(a, 2).clone())))), ("Landroid/graphics/SumPathEffect;->nativeCreate(JJ)J", |_, a| pe(Some(PathEffect::sum(obj::<PathEffect>(a, 0).clone(), obj::<PathEffect>(a, 2).clone())))),
    ("Landroid/graphics/PathDashPathEffect;->nativeCreate(JFFI)J", |_, a| pe(PathEffect::path_1d(&path(a, 0), a.f(2), a.f(3), [sk::path_1d_path_effect::Style::Translate, sk::path_1d_path_effect::Style::Rotate, sk::path_1d_path_effect::Style::Morph][a.u(4) % 3]))),
    ("Landroid/graphics/MaskFilter;->nativeDestructor(J)V", |_, a| { drop_box::<Option<MaskFilter>>(a.j(0) as usize); Ok(0) }),
    ("Landroid/graphics/BlurMaskFilter;->nativeConstructor(FI)J", |_, a| boxed(MaskFilter::blur([sk::BlurStyle::Normal, sk::BlurStyle::Solid, sk::BlurStyle::Outer, sk::BlurStyle::Inner][a.u(1) & 3], 0.57735 * a.f(0) + 0.5, None))),
    ("Landroid/graphics/EmbossMaskFilter;->nativeConstructor([FFFF)J", |_, _| boxed(None::<MaskFilter>)),
    ("Landroid/graphics/DrawFilter;->nativeDestructor(J)V", nop_g), ("Landroid/graphics/PaintFlagsDrawFilter;->nativeConstructor(II)J", |_, _| Ok(0)),
];
fn cf(f: Option<ColorFilter>) -> R<u64> { f.map_or(Ok(0), boxed) }
fn pe(f: Option<PathEffect>) -> R<u64> { f.map_or(Ok(0), boxed) }

// ---- шрифты ----

type Fonts = Vec<Arc<FontFile>>;
/// Байты ByteBuffer: держим буфер, чтобы память шрифта не ушла.
fn bytes(t: &mut Thread, b: Ref) -> R<&'static [u8]> {
    let p: i64 = heap::get(b, joff!(t, "Ljava/nio/Buffer;", "address", "J"));
    let (pos, lim): (i32, i32) = (heap::get(b, joff!(t, "Ljava/nio/Buffer;", "position", "I")), heap::get(b, joff!(t, "Ljava/nio/Buffer;", "limit", "I")));
    gc::global(b);
    Ok(if p == 0 || lim <= pos { &[] } else { unsafe { std::slice::from_raw_parts((p as usize as *const u8).add(pos as usize), (lim - pos) as usize) } })
}
struct FontB(Vec<(u32, f32)>);
struct FamB { fonts: Fonts, langs: String, variant: i32, axes: Vec<(u32, f32)> }
fn face(a: A, i: usize) -> Option<Face> { opt::<Face>(a, i).cloned().or_else(default_face) }
fn no_font(t: &mut Thread) -> Exc { t.throw("Ljava/lang/RuntimeException;", "Failed to create font") }
pub static FONTS: Table = &[
    ("Landroid/graphics/fonts/Font$Builder;->nInitBuilder()J", |_, _| boxed(FontB(vec![]))), ("Landroid/graphics/fonts/Font$Builder;->nAddAxis(JIF)V", |_, a| { obj::<FontB>(a, 0).0.push((a.r(2), a.f(3))); Ok(0) }),
    ("Landroid/graphics/fonts/Font$Builder;->nGetReleaseNativeFont()J", |_, _| finalizer::<Arc<FontFile>>()),
    ("Landroid/graphics/fonts/Font$Builder;->nBuild(JLjava/nio/ByteBuffer;Ljava/lang/String;IZI)J", |t, a| { let ax = unsafe { Box::from_raw(a.j(0) as usize as *mut FontB) }.0; let b = bytes(t, a.r(2))?; match FontFile::new(b, a.r(6), a.i(4), a.b(5) as i32, ax) { Some(f) => boxed(Arc::new(f)), None => Err(iae(t, "Failed to create internal object. maybe invalid font data.")) } }),
    ("Landroid/graphics/fonts/FontFamily$Builder;->nInitBuilder()J", |_, _| boxed(Fonts::new())), ("Landroid/graphics/fonts/FontFamily$Builder;->nAddFont(JJ)V", |_, a| { obj::<Fonts>(a, 0).push(obj::<Arc<FontFile>>(a, 2).clone()); Ok(0) }), ("Landroid/graphics/fonts/FontFamily$Builder;->nGetReleaseNativeFamily()J", |_, _| finalizer::<Arc<Family>>()),
    ("Landroid/graphics/fonts/FontFamily$Builder;->nBuild(JLjava/lang/String;IZ)J", |_, a| { let fonts = *unsafe { Box::from_raw(a.j(0) as usize as *mut Fonts) }; boxed(Arc::new(Family { fonts, langs: if a.r(2) == 0 { String::new() } else { text(a.r(2)) }, variant: a.i(3) })) }),
    ("Landroid/graphics/FontFamily;->nInitBuilder(Ljava/lang/String;I)J", |_, a| boxed(FamB { fonts: vec![], langs: if a.r(0) == 0 { String::new() } else { text(a.r(0)) }, variant: a.i(1), axes: vec![] })), ("Landroid/graphics/FontFamily;->nAddAxisValue(JIF)V", |_, a| { obj::<FamB>(a, 0).axes.push((a.r(2), a.f(3))); Ok(0) }),
    ("Landroid/graphics/FontFamily;->nCreateFamily(J)J", |_, a| { let b = obj::<FamB>(a, 0); if b.fonts.is_empty() { return Ok(0); } boxed(Arc::new(Family { fonts: std::mem::take(&mut b.fonts), langs: b.langs.clone(), variant: b.variant })) }),
    ("Landroid/graphics/FontFamily;->nGetBuilderReleaseFunc()J", |_, _| finalizer::<FamB>()), ("Landroid/graphics/FontFamily;->nGetFamilyReleaseFunc()J", |_, _| finalizer::<Arc<Family>>()),
    ("Landroid/graphics/FontFamily;->nAddFont(JLjava/nio/ByteBuffer;III)Z", add_font), ("Landroid/graphics/FontFamily;->nAddFontWeightStyle(JLjava/nio/ByteBuffer;III)Z", add_font),
    ("Landroid/graphics/Typeface;->nativeGetReleaseFunc()J", |_, _| finalizer::<Face>()),
    ("Landroid/graphics/Typeface;->nativeCreateFromArray([JII)J", |t, a| {
        let fams: Vec<Arc<Family>> = array::<i64>(a.r(0)).iter().map(|&p| unsafe { &*(p as usize as *const Arc<Family>) }.clone()).filter(|f| !f.fonts.is_empty()).collect();
        let Some(f) = fams.first() else { return Err(no_font(t)) };
        let w = if a.i(1) >= 0 { a.i(1) } else { f.fonts.iter().map(|x| x.weight).min_by_key(|w| (w - 400).abs()).unwrap() };
        let it = if a.i(2) >= 0 { a.i(2) != 0 } else { f.fonts.iter().all(|x| x.italic) };
        boxed(Face { set: Set::new(fams), weight: w, italic: it, base: w })
    }),
    ("Landroid/graphics/Typeface;->nativeCreateFromTypeface(JI)J", |t, a| { let Some(f) = face(a, 0) else { return Err(no_font(t)) }; let s = a.i(2); boxed(Face { weight: if s & 1 != 0 { (f.base + 300).min(1000) } else { f.base }, italic: s & 2 != 0, base: f.base, set: f.set }) }),
    ("Landroid/graphics/Typeface;->nativeCreateFromTypefaceWithExactStyle(JIZ)J", |t, a| { let Some(f) = face(a, 0) else { return Err(no_font(t)) }; boxed(Face { weight: a.i(2), italic: a.b(3), ..f }) }),
    ("Landroid/graphics/Typeface;->nativeCreateFromTypefaceWithVariation(JLjava/util/List;)J", |t, a| { let Some(f) = face(a, 0) else { return Err(no_font(t)) }; boxed(f) }),
    ("Landroid/graphics/Typeface;->nativeCreateWeightAlias(JI)J", |t, a| { let Some(f) = face(a, 0) else { return Err(no_font(t)) }; boxed(Face { weight: a.i(2), base: a.i(2), ..f }) }),
    ("Landroid/graphics/Typeface;->nativeGetStyle(J)I", |_, a| Ok(face(a, 0).map_or(0, |f| f.style()) as u64)), ("Landroid/graphics/Typeface;->nativeGetWeight(J)I", |_, a| Ok(face(a, 0).map_or(400, |f| f.weight) as u64)),
    ("Landroid/graphics/Typeface;->nativeSetDefault(J)V", |_, a| { if let Some(f) = opt::<Face>(a, 0) { set_default(f.clone()); } Ok(0) }), ("Landroid/graphics/Typeface;->nativeRegisterGenericFamily(Ljava/lang/String;J)V", nop_g), ("Landroid/graphics/Typeface;->nativeGetSupportedAxes(J)[I", nop_g),
];
fn add_font(t: &mut Thread, a: A) -> R<u64> {
    let b = bytes(t, a.r(2))?;
    let f = obj::<FamB>(a, 0);
    let ax = std::mem::take(&mut f.axes);
    match FontFile::new(b, a.r(3), a.i(4), a.i(5), ax) { Some(x) => { f.fonts.push(Arc::new(x)); Ok(1) } None => Ok(0) }
}

// ---- абзац ----

type Pieces = Vec<(Piece, f32)>;
struct Breaker { indents: Vec<i32> }
pub fn measured(a: A, i: usize) -> Option<&'static mut Measured> { opt(a, i) }
pub static TEXT: Table = &[
    ("Landroid/graphics/text/MeasuredText$Builder;->nInitBuilder()J", |_, _| boxed(Pieces::new())), ("Landroid/graphics/text/MeasuredText$Builder;->nFreeBuilder(J)V", |_, a| { drop_box::<Pieces>(a.j(0) as usize); Ok(0) }),
    ("Landroid/graphics/text/MeasuredText$Builder;->nAddStyleRun(JJIIZ)V", |_, a| { obj::<Pieces>(a, 0).push((Piece { start: a.u(4), end: a.u(5), p: Some(pt(a, 2).clone()), rtl: a.b(6) }, 0.)); Ok(0) }),
    ("Landroid/graphics/text/MeasuredText$Builder;->nAddReplacementRun(JJIIF)V", |_, a| { obj::<Pieces>(a, 0).push((Piece { start: a.u(4), end: a.u(5), p: None, rtl: false }, a.f(6))); Ok(0) }),
    ("Landroid/graphics/text/MeasuredText$Builder;->nBuildMeasuredText(JJ[CZZ)J", |_, a| { let p = std::mem::take(obj::<Pieces>(a, 0)); boxed(Measured::new(array(a.r(4)), p)) }),
    ("Landroid/graphics/text/MeasuredText;->nGetReleaseFunc()J", |_, _| finalizer::<Measured>()), ("Landroid/graphics/text/MeasuredText;->nGetMemoryUsage(J)I", |_, a| Ok(obj::<Measured>(a, 0).adv.len() as u64 * 12)),
    ("Landroid/graphics/text/MeasuredText;->nGetWidth(JII)F", |_, a| fl(obj::<Measured>(a, 0).width(a.u(2), a.u(3)))), ("Landroid/graphics/text/MeasuredText;->nGetCharWidthAt(JI)F", |_, a| fl(obj::<Measured>(a, 0).adv[a.u(2)])),
    ("Landroid/graphics/text/MeasuredText;->nGetBounds(J[CIILandroid/graphics/Rect;)V", |t, a| {
        let (m, c, s, e) = (obj::<Measured>(a, 0), array::<u16>(a.r(2)), a.u(3), a.u(4));
        let (mut r, mut x) = (sk::Rect::default(), 0.);
        for p in &m.pieces { let (f, g) = (p.start.max(s), p.end.min(e)); if f >= g { continue; } if let Some(q) = &p.p { let v = shape(&c[f..g], p.rtl, q); let b = v.bounds(); if !b.is_empty() { r.join(b.with_offset((x, 0.))); } x += v.width; } else { x += m.width(f, g); } }
        put_rect(t, a.r(5), outer(r))?;
        Ok(0)
    }),
    ("Landroid/graphics/text/LineBreaker;->nInit(IIZ[I)J", |_, a| boxed(Breaker { indents: if a.r(3) == 0 { vec![] } else { array::<i32>(a.r(3)).to_vec() } })), ("Landroid/graphics/text/LineBreaker;->nGetReleaseFunc()J", |_, _| finalizer::<Breaker>()), ("Landroid/graphics/text/LineBreaker;->nGetReleaseResultFunc()J", |_, _| finalizer::<Vec<Line>>()),
    ("Landroid/graphics/text/LineBreaker;->nComputeLineBreaks(J[CJIFIF[FFI)J", |_, a| {
        let (b, m, n) = (obj::<Breaker>(a, 0), obj::<Measured>(a, 3), a.u(5));
        let tabs = if a.r(9) == 0 { &[][..] } else { array::<f32>(a.r(9)) };
        boxed(break_lines(&array::<u16>(a.r(2))[..n], m, &Limits { first: a.f(6), count: a.i(7), rest: a.f(8), indents: &b.indents, offset: a.u(11), tabs, tab: a.f(10) }))
    }),
    ("Landroid/graphics/text/LineBreaker;->nGetLineCount(J)I", |_, a| Ok(obj::<Vec<Line>>(a, 0).len() as u64)), ("Landroid/graphics/text/LineBreaker;->nGetLineBreakOffset(JI)I", |_, a| Ok(obj::<Vec<Line>>(a, 0)[a.u(2)].end as u64)), ("Landroid/graphics/text/LineBreaker;->nGetLineWidth(JI)F", |_, a| fl(obj::<Vec<Line>>(a, 0)[a.u(2)].width)),
    ("Landroid/graphics/text/LineBreaker;->nGetLineAscent(JI)F", |_, a| fl(obj::<Vec<Line>>(a, 0)[a.u(2)].ascent)), ("Landroid/graphics/text/LineBreaker;->nGetLineDescent(JI)F", |_, a| fl(obj::<Vec<Line>>(a, 0)[a.u(2)].descent)), ("Landroid/graphics/text/LineBreaker;->nGetLineFlag(JI)I", |_, a| Ok(if obj::<Vec<Line>>(a, 0)[a.u(2)].tab { 0x20000000 } else { 0 })),
    ("Landroid/text/Hyphenator;->nInit()V", nop_g),
    ("Landroid/text/AndroidCharacter;->getMirror(C)C", |_, a| Ok(a.r(0) as u16 as u64)), ("Landroid/text/AndroidCharacter;->mirror([CII)Z", nop_g),
];
/// Целый прямоугольник, в который влезает дробный.
fn outer(r: sk::Rect) -> sk::IRect { sk::IRect::new(r.left.floor() as i32, r.top.floor() as i32, r.right.ceil() as i32, r.bottom.ceil() as i32) }
