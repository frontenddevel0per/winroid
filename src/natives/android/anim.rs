//! `AnimatedImageDrawable`: живые GIF и WebP. Кадр выбирается по часам в момент рисования, распаковываются они по порядку.
use super::{bitmap::{Pic, Src}, canvas::cv, os::now_nanos, *};
use crate::gfx::sampling;
use skia_safe as sk;

type WebP = image_webp::WebPDecoder<std::io::Cursor<Vec<u8>>>;
enum From { Skia(sk::Codec<'static>), Webp(WebP) }
pub struct Anim { from: From, buf: Vec<u8>, size: (i32, i32), n: usize, at: usize, pic: Option<sk::Image>, to: (i32, i32), crop: Option<sk::Rect>, paint: sk::Paint, mirror: bool, run: bool, due: i64, loops: i32, left: i32 }
/// Есть ли в картинке больше одного кадра.
pub fn moves(p: &mut Pic) -> bool { match &mut p.src { Src::Codec(c) => c.encoded_format() == sk::EncodedImageFormat::GIF && c.get_frame_count() > 1, Src::Webp(b, ..) => image_webp::WebPDecoder::new(std::io::Cursor::new(&b[..])).is_ok_and(|d| d.is_animated() && d.num_frames() > 1) } }
impl Anim {
    fn new(p: &mut Pic) -> Option<Anim> {
        let (from, n, loops) = match &mut p.src {
            Src::Webp(b, ..) => { let d = image_webp::WebPDecoder::new(std::io::Cursor::new(b.clone())).ok()?; let l = match d.loop_count() { image_webp::LoopCount::Forever => -1, image_webp::LoopCount::Times(n) => n.get() as i32 - 1 }; let n = d.num_frames() as usize; (From::Webp(d), n, l) }
            Src::Codec(c) => { let l = c.get_repetition_count().map_or(-1, |n| n as i32); let n = c.get_frame_count(); let bytes = p.raw.take()?; let mut c = sk::Codec::from_data(bytes)?; c.get_frame_count(); /* сведения о кадрах есть только после подсчёта */ (From::Skia(c), n, l) }
        };
        let mut a = Anim { from, buf: vec![0; (p.w * p.h * 4) as usize], size: (p.w, p.h), n: n.max(1), at: 0, pic: None, to: (p.w, p.h), crop: None, paint: sk::Paint::default(), mirror: false, run: false, due: 0, loops, left: loops }; a.load(0)?; Some(a)
    }
    /// Распаковать кадр `i` (по порядку или с начала) — его длительность, нс.
    fn load(&mut self, i: usize) -> Option<i64> {
        let (w, h) = self.size; let ms = match &mut self.from {
            From::Webp(d) => { if i == 0 { d.reset_animation(); } let mut o = vec![0u8; d.output_buffer_size()?]; let ms = d.read_frame(&mut o).ok()?; if d.has_alpha() { self.buf.copy_from_slice(&o) } else { for (q, p) in self.buf.chunks_exact_mut(4).zip(o.chunks_exact(3)) { q[..3].copy_from_slice(p); q[3] = 255 } } ms as i64 }
            From::Skia(c) => {
                let f = c.get_frame_info(i)?; let o = sk::codec::Options { zero_initialized: sk::codec::ZeroInitialized::No, subset: None, frame_index: i, prior_frame: (i > 0 && f.required_frame == i as i32 - 1).then(|| i - 1), max_decode_memory: None }; let k = sk::ImageInfo::new((w, h), sk::ColorType::RGBA8888, sk::AlphaType::Unpremul, None); if o.prior_frame.is_none() { self.buf.fill(0) } /* сам он прошлый кадр не стирает */
                let r = c.get_pixels_with_options(&k, &mut self.buf, w as usize * 4, Some(&o)); if !matches!(r, sk::codec::Result::Success | sk::codec::Result::IncompleteInput) { eprintln!("живая картинка: кадр {i}: {r:?}"); return None } f.duration as i64
            }
        };
        self.at = i; self.pic = sk::images::raster_from_data(&sk::ImageInfo::new((w, h), sk::ColorType::RGBA8888, sk::AlphaType::Unpremul, None), sk::Data::new_copy(&self.buf), w as usize * 4); Some(if ms <= 10 { 100 } else { ms } * 1_000_000)
    }
    /// Дойти до нужного кадра. Ответ — через сколько мс перерисовать, 0 — стоим, −1 — только что доиграла.
    fn step(&mut self) -> i64 {
        if !self.run { return 0 } let now = now_nanos(); if self.due == 0 { let d = self.load(0).unwrap_or(100_000_000); self.due = now + d; }
        let mut k = 0; while now >= self.due && k < self.n { k += 1; let mut i = self.at + 1; if i >= self.n { if self.left == 0 { self.run = false; return -1 } if self.left > 0 { self.left -= 1 } i = 0 } let Some(d) = self.load(i) else { self.run = false; return -1 }; self.due += d; }
        if now >= self.due { self.due = now + 16_000_000 } ((self.due - now) / 1_000_000).max(1)
    }
}
fn an(a: A) -> &'static mut Anim { obj(a, 0) }
pub static ANIM: Table = &[
    ("Landroid/graphics/drawable/AnimatedImageDrawable;->nCreate(JLandroid/graphics/ImageDecoder;IIJZLandroid/graphics/Rect;)J", |t, a| {
        let p = obj::<Pic>(a, 0); let Some(mut x) = t.safe(|| Anim::new(p)) else { return Err(t.throw("Ljava/io/IOException;", "cannot decode animation")) }; if a.i(3) > 0 && a.i(4) > 0 { x.to = (a.i(3), a.i(4)) } if a.r(8) != 0 { let r = geom::get_rect(t, a.r(8))?; x.crop = Some(sk::Rect::from(r)); } boxed(x)
    }),
    ("Landroid/graphics/drawable/AnimatedImageDrawable;->nGetNativeFinalizer()J", |_, _| finalizer::<Anim>()),
    ("Landroid/graphics/drawable/AnimatedImageDrawable;->nDraw(JJ)J", |t, a| {
        let x = an(a); let ms = t.safe(|| x.step()); let Some(i) = x.pic.clone() else { return Ok(-1i64 as u64) }; let (w, h) = (x.to.0 as f32, x.to.1 as f32); let (paint, mirror, crop) = (x.paint.clone(), x.mirror, x.crop);
        cv(a, 2).op(move |c| { let r = crop.unwrap_or(sk::Rect::from_wh(w, h)); c.save(); c.clip_rect(sk::Rect::from_wh(r.width(), r.height()), None, false); if mirror { c.translate((r.width(), 0.)); c.scale((-1., 1.)); } c.translate((-r.left, -r.top)); c.draw_image_rect_with_sampling_options(&i, None, sk::Rect::from_wh(w, h), sampling(true), &paint); c.restore(); });
        Ok(ms as u64) // −1 — доиграла: слушателей зовёт сама Java
    }),
    ("Landroid/graphics/drawable/AnimatedImageDrawable;->nSetAlpha(JI)V", |_, a| { an(a).paint.set_alpha(a.i(2).clamp(0, 255) as u8); Ok(0) }), ("Landroid/graphics/drawable/AnimatedImageDrawable;->nGetAlpha(J)I", |_, a| Ok(an(a).paint.alpha() as u64)),
    ("Landroid/graphics/drawable/AnimatedImageDrawable;->nSetColorFilter(JJ)V", |_, a| { an(a).paint.set_color_filter(opt::<sk::ColorFilter>(a, 2).cloned()); Ok(0) }),
    ("Landroid/graphics/drawable/AnimatedImageDrawable;->nIsRunning(J)Z", |_, a| Ok(an(a).run as u64)), ("Landroid/graphics/drawable/AnimatedImageDrawable;->nStart(J)Z", |_, a| { let x = an(a); if x.run { return Ok(0) } x.run = true; x.due = 0; x.left = x.loops; Ok(1) }), ("Landroid/graphics/drawable/AnimatedImageDrawable;->nStop(J)Z", |_, a| Ok(std::mem::take(&mut an(a).run) as u64)),
    ("Landroid/graphics/drawable/AnimatedImageDrawable;->nGetRepeatCount(J)I", |_, a| Ok(an(a).loops as u32 as u64)), ("Landroid/graphics/drawable/AnimatedImageDrawable;->nSetRepeatCount(JI)V", |_, a| { let x = an(a); x.loops = a.i(2); x.left = x.loops; Ok(0) }),
    ("Landroid/graphics/drawable/AnimatedImageDrawable;->nSetOnAnimationEndListener(JLandroid/graphics/drawable/AnimatedImageDrawable;)V", |_, _| Ok(0)),
    ("Landroid/graphics/drawable/AnimatedImageDrawable;->nNativeByteSize(J)J", |_, a| Ok(an(a).buf.len() as u64 * 2)), ("Landroid/graphics/drawable/AnimatedImageDrawable;->nSetMirrored(JZ)V", |_, a| { an(a).mirror = a.b(2); Ok(0) }),
];
#[test]
fn gif_plays() {
    // два кадра 1×1 по 100 мс, бесконечно
    let b = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\xff\x00\x00\x00\x00\xff\x21\xff\x0bNETSCAPE2.0\x03\x01\x00\x00\x00\x21\xf9\x04\x00\x0a\x00\x00\x00\x2c\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02\x44\x01\x00\x21\xf9\x04\x00\x0a\x00\x00\x00\x2c\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02\x4c\x01\x00\x3b";
    let mut p = Pic::open(b).unwrap(); assert!(moves(&mut p)); let mut a = Anim::new(&mut p).unwrap(); assert_eq!((a.n, a.loops), (2, -1)); assert_eq!(a.buf[..4], [255, 0, 0, 255]); a.load(1).unwrap(); assert_eq!(a.buf[..4], [0, 0, 255, 255]); a.load(0).unwrap(); assert_eq!(a.buf[..4], [255, 0, 0, 255]);

    // три кадра 4×1: красная пара точек едет вправо, прошлый кадр стирается
    let b = b"\x47\x49\x46\x38\x39\x61\x04\x00\x01\x00\x81\x00\x00\xff\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x21\xff\x0b\x4e\x45\x54\x53\x43\x41\x50\x45\x32\x2e\x30\x03\x01\x00\x00\x00\x21\xf9\x04\x09\x0a\x00\x01\x00\x2c\x00\x00\x00\x00\x04\x00\x01\x00\x00\x08\x07\x00\x01\x00\x08\x10\x20\x20\x00\x21\xf9\x04\x09\x0a\x00\x01\x00\x2c\x01\x00\x00\x00\x02\x00\x01\x00\x81\xff\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x08\x05\x00\x01\x00\x08\x08\x00\x21\xf9\x04\x09\x0a\x00\x01\x00\x2c\x02\x00\x00\x00\x02\x00\x01\x00\x81\xff\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x08\x05\x00\x01\x00\x08\x08\x00\x3b";
    let mut p = Pic::open(b).unwrap(); let mut a = Anim::new(&mut p).unwrap(); for (i, w) in [[255, 255, 0, 0], [0, 255, 255, 0], [0, 0, 255, 255], [255, 255, 0, 0]].iter().enumerate() { a.load(i % 3).unwrap(); assert_eq!(a.buf.chunks(4).map(|p| p[3]).collect::<Vec<_>>(), w.to_vec(), "кадр {i}"); }
}
