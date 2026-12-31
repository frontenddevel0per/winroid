//! Bitmap, BitmapFactory, ImageDecoder.
use super::{canvas::Nine, geom::*, paint::*, *};
use crate::{gfx::{layout::Pt, Bm, HARDWARE}, heap, jmethod, joff, natives::io, posix};
use skia_safe::{self as sk, AlphaType, Color, ColorSpace, ColorType, EncodedImageFormat, ImageInfo, Paint};

/// Картинка по объекту android.graphics.Bitmap.
pub fn of(_: &mut Thread, o: Ref) -> Option<&'static mut Bm> { if o == 0 { return None } let p: u64 = heap::get(o, crate::class::class_of(o).field("mNativePtr", "J").off()); if p == 0 { None } else { Some(unsafe { &mut *(p as *mut Bm) }) } }
pub fn bm(a: A, i: usize) -> &'static mut Bm { obj(a, i) }
/// Обернуть в android.graphics.Bitmap.
pub fn java(t: &mut Thread, b: Bm, density: i32, nine: Ref) -> R<u64> {
    let (w, h) = (b.info.width() as u32, b.info.height() as u32);
    let p = two(Box::into_raw(Box::new(b)) as i64);
    Ok(new_with(t, "Landroid/graphics/Bitmap;", "(JIIIZ[BLandroid/graphics/NinePatch$InsetStruct;)V", &[p[0], p[1], w, h, density as u32, 1, nine, 0])? as u64)
}
fn argb_info(b: &Bm, w: i32, h: i32, pre: bool) -> ImageInfo { ImageInfo::new((w, h), ColorType::BGRA8888, if pre { AlphaType::Premul } else { AlphaType::Unpremul }, b.info.color_space().map(|_| ColorSpace::new_srgb())) }
pub fn put_colors(b: &Bm, c: &[i32], off: i32, stride: i32, x: i32, y: i32, w: i32, h: i32) {
    for r in 0..h {
        let from = (off + r * stride) as usize;
        let mut row: Vec<u8> = c[from..from + w as usize].iter().flat_map(|v| v.to_le_bytes()).collect();
        let Some(p) = sk::Pixmap::new(&argb_info(b, w, 1, false), &mut row, w as usize * 4) else { return };
        if let Some(mut d) = b.pixmap().extract_subset(sk::IRect::from_xywh(x, y + r, w, 1)) { p.read_pixels_to_pixmap(&mut d, (0, 0)); }
    }
}
fn get_colors(b: &Bm, c: &mut [i32], off: i32, stride: i32, x: i32, y: i32, w: i32, h: i32) {
    for r in 0..h {
        let from = (off + r * stride) as usize;
        let mut row = vec![0u8; w as usize * 4];
        if let Some(mut p) = sk::Pixmap::new(&argb_info(b, w, 1, false), &mut row, w as usize * 4) { b.pixmap().read_pixels_to_pixmap(&mut p, (x, y + r)); }
        for (o, q) in c[from..from + w as usize].iter_mut().zip(row.chunks(4)) { *o = i32::from_le_bytes(q.try_into().unwrap()); if !b.has_alpha { *o |= 0xff << 24; } }
    }
}
/// Буфер NIO: адрес начала и сколько байт осталось.
fn buffer(t: &mut Thread, o: Ref) -> R<(*mut u8, usize)> {
    let g = |o: Ref, f: usize| -> i32 { heap::get(o, f) };
    let (pos, lim, sh) = (g(o, joff!(t, "Ljava/nio/Buffer;", "position", "I")), g(o, joff!(t, "Ljava/nio/Buffer;", "limit", "I")), g(o, joff!(t, "Ljava/nio/Buffer;", "_elementSizeShift", "I")));
    let p: i64 = heap::get(o, joff!(t, "Ljava/nio/Buffer;", "address", "J"));
    let n = ((lim - pos).max(0) as usize) << sh;
    if p != 0 { return Ok(((p as usize + ((pos as usize) << sh)) as *mut u8, n)); }
    let (arr, off) = { let m = jmethod!(t, "Ljava/nio/Buffer;", "array", "()Ljava/lang/Object;"); let arr = t.call(m, &[o])? as Ref; let m = jmethod!(t, "Ljava/nio/Buffer;", "arrayOffset", "()I"); (arr, t.call(m, &[o])? as usize) };
    Ok((unsafe { (heap::at::<u8>(arr, 16) as *mut u8).add((off + pos as usize) << sh) }, n))
}
fn erase(b: &mut Bm, c: impl Into<sk::Color4f>) { let c = c.into(); b.touch(); b.pixmap().erase_4f(c, None); }
pub fn out_bytes(t: &mut Thread, stream: Ref, tmp: Ref, d: &[u8]) -> R<()> {
    let m = jmethod!(t, "Ljava/io/OutputStream;", "write", "([BII)V");
    for c in d.chunks(array_len(tmp).max(1)) { array_mut::<u8>(tmp)[..c.len()].copy_from_slice(c); t.call_virtual(m, &[stream, tmp, 0, c.len() as u32])?; }
    Ok(())
}

pub static BITMAP: Table = graphics!("Bitmap":
    "nativeCreate([IIIIIIZJ)Landroid/graphics/Bitmap;" => |t, a| {
        let (w, h) = (a.i(3), a.i(4));
        let mut b = Bm::new(w, h, a.i(5), opt::<ColorSpace>(a, 7).cloned(), a.b(6));
        if a.r(0) != 0 { put_colors(&b, array(a.r(0)), a.i(1), a.i(2), 0, 0, w, h); }
        b.touch();
        { let d = density(t)?; java(t, b, d, 0) }
    },
    "nativeCopy(JIZ)Landroid/graphics/Bitmap;" => |t, a| { let b = bm(a, 0).copy(a.i(2), a.b(3)); { let d = density(t)?; java(t, b, d, 0) } }, "nativeCopyPreserveInternalConfig(J)Landroid/graphics/Bitmap;" => |t, a| { let b = bm(a, 0); let c = b.copy(b.config, false); { let d = density(t)?; java(t, c, d, 0) } },
    "nativeCopyAshmem(J)Landroid/graphics/Bitmap;" => |t, a| { let b = bm(a, 0); let c = b.copy(b.config, false); { let d = density(t)?; java(t, c, d, 0) } }, "nativeCopyAshmemConfig(JI)Landroid/graphics/Bitmap;" => |t, a| { let c = bm(a, 0).copy(a.i(2), false); { let d = density(t)?; java(t, c, d, 0) } },
    "nativeGetNativeFinalizer()J" => |_, _| finalizer::<Bm>(), "nativeRecycle(J)V" => |_, a| { bm(a, 0).recycled = true; Ok(0) }, "nativePrepareToDraw(J)V" => nop_g,
    "nativeReconfigure(JIIIZ)V" => |t, a| { let b = bm(a, 0); let n = Bm::new(a.i(2), a.i(3), a.i(4), b.info.color_space(), true); if n.row * a.u(3) > b.data.len() { return Err(iae(t, "Bitmap not large enough to support new configuration")); } let d = b.data.clone(); *b = n; b.data = d; Ok(0) },
    "nativeCompress(JIILjava/io/OutputStream;[B)Z" => |t, a| {
        let b = bm(a, 0);
        let q = a.i(3).clamp(0, 100) as u32;
        let d = match a.i(2) {
            0 => b.image().encode(None, EncodedImageFormat::JPEG, q),
            1 => b.image().encode(None, EncodedImageFormat::PNG, 100),
            _ => {
                // WebP без потерь: другого кодировщика нет
                let c = b.copy(5, false);
                let mut v = vec![];
                let i = ImageInfo::new(c.info.dimensions(), ColorType::RGBA8888, AlphaType::Unpremul, None);
                let mut px = vec![0u8; c.row * c.info.height() as usize];
                if let Some(mut p) = sk::Pixmap::new(&i, &mut px, c.row) { c.pixmap().read_pixels_to_pixmap(&mut p, (0, 0)); }
                image_webp::WebPEncoder::new(&mut v).encode(&px, c.info.width() as u32, c.info.height() as u32, image_webp::ColorType::Rgba8).ok().map(|_| sk::Data::new_copy(&v))
            }
        };
        let Some(d) = d else { return Ok(0) };
        out_bytes(t, a.r(4), a.r(5), d.as_bytes())?;
        Ok(1)
    },
    "nativeErase(JI)V" => |_, a| { erase(bm(a, 0), argb(a.i(2))); Ok(0) }, "nativeErase(JJJ)V" => |_, a| { let c = color_long(a.j(4), opt::<ColorSpace>(a, 2).map(|x| &*x)); erase(bm(a, 0), c); Ok(0) },
    "nativeRowBytes(J)I" => |_, a| Ok(bm(a, 0).row as u64), "nativeConfig(J)I" => |_, a| Ok(bm(a, 0).config as u64), "nativeGetAllocationByteCount(J)I" => |_, a| Ok(bm(a, 0).data.len() as u64),
    "nativeGetPixel(JII)I" => |_, a| { let mut v = [0]; get_colors(bm(a, 0), &mut v, 0, 1, a.i(2), a.i(3), 1, 1); Ok(v[0] as u32 as u64) }, "nativeGetColor(JII)J" => |_, a| { let mut v = [0]; get_colors(bm(a, 0), &mut v, 0, 1, a.i(2), a.i(3), 1, 1); Ok((v[0] as u32 as u64) << 32) },
    "nativeGetPixels(J[IIIIIII)V" => |_, a| { get_colors(bm(a, 0), array_mut(a.r(2)), a.i(3), a.i(4), a.i(5), a.i(6), a.i(7), a.i(8)); Ok(0) },
    "nativeSetPixel(JIII)V" => |_, a| { let b = bm(a, 0); put_colors(b, &[a.i(4)], 0, 1, a.i(2), a.i(3), 1, 1); b.touch(); Ok(0) }, "nativeSetPixels(J[IIIIIII)V" => |_, a| { let b = bm(a, 0); put_colors(b, array(a.r(2)), a.i(3), a.i(4), a.i(5), a.i(6), a.i(7), a.i(8)); b.touch(); Ok(0) },
    "nativeCopyPixelsToBuffer(JLjava/nio/Buffer;)V" => |t, a| { let (p, n) = buffer(t, a.r(2))?; let s = bm(a, 0).pixels(); let k = n.min(s.len()); unsafe { std::ptr::copy(s.as_ptr(), p, k); } Ok(0) },
    "nativeCopyPixelsFromBuffer(JLjava/nio/Buffer;)V" => |t, a| { let (p, n) = buffer(t, a.r(2))?; let b = bm(a, 0); let s = b.pixels(); let k = n.min(s.len()); unsafe { std::ptr::copy(p, s.as_mut_ptr(), k); } b.touch(); Ok(0) },
    "nativeGenerationId(J)I" => |_, a| Ok(bm(a, 0).gen as u64), "nativeHasAlpha(J)Z" => |_, a| yes(bm(a, 0).has_alpha), "nativeIsPremultiplied(J)Z" => |_, a| yes(bm(a, 0).info.alpha_type() != AlphaType::Unpremul),
    "nativeSetPremultiplied(JZ)V" => |_, a| { let b = bm(a, 0); if b.info.alpha_type() != AlphaType::Opaque { b.info = b.info.with_alpha_type(if a.b(2) { AlphaType::Premul } else { AlphaType::Unpremul }); b.touch(); } Ok(0) }, "nativeSetHasAlpha(JZZ)V" => |_, a| { let b = bm(a, 0); b.has_alpha = a.b(2); b.touch(); Ok(0) },
    "nativeHasMipMap(J)Z" => nop_g, "nativeSetHasMipMap(JZ)V" => nop_g, "nativeIsImmutable(J)Z" => |_, a| yes(!bm(a, 0).mutable), "nativeSetImmutable(J)V" => |_, a| { bm(a, 0).mutable = false; Ok(0) },
    "nativeSameAs(JJ)Z" => |_, a| { let (x, y) = (bm(a, 0), bm(a, 2)); yes(x.info.dimensions() == y.info.dimensions() && x.info.color_type() == y.info.color_type() && x.pixels() == y.pixels()) },
    "nativeIsSRGB(J)Z" => |_, a| yes(bm(a, 0).info.color_space().is_none_or(|c| c.is_srgb())), "nativeIsSRGBLinear(J)Z" => nop_g, "nativeSetColorSpace(JJ)V" => |_, a| { let b = bm(a, 0); b.info = b.info.with_color_space(opt::<ColorSpace>(a, 2).cloned()); b.touch(); Ok(0) },
    "nativeComputeColorSpace(J)Landroid/graphics/ColorSpace;" => |t, _| { let m = jmethod!(t, "Landroid/graphics/ColorSpace;", "get", "(Landroid/graphics/ColorSpace$Named;)Landroid/graphics/ColorSpace;"); let c = jmethod!(t, "Landroid/graphics/ColorSpace$Named;", "valueOf", "(Ljava/lang/String;)Landroid/graphics/ColorSpace$Named;"); let s = t.string("SRGB")?; let n = t.call(c, &[s])? as Ref; t.call(m, &[n]) },
    "nativeExtractAlpha(JJ[I)Landroid/graphics/Bitmap;" => |t, a| {
        let b = bm(a, 0);
        let mf = opt::<Pt>(a, 2).and_then(|p| p.p.mask_filter());
        let pad = if mf.is_some() { 32 } else { 0 };
        let (w, h) = (b.info.width(), b.info.height());
        let mut o = Bm::new(w + pad * 2, h + pad * 2, 1, None, true);
        let mut p = Paint::default();
        p.set_color(Color::BLACK).set_mask_filter(mf);
        let i = b.image();
        crate::gfx::Cv::bitmap(Some(&mut o)).op(move |c| { c.draw_image_with_sampling_options(&i, (pad as f32, pad as f32), sk::SamplingOptions::default(), Some(&p)); });
        if a.r(4) != 0 { array_mut::<i32>(a.r(4))[..2].copy_from_slice(&[-pad, -pad]); }
        { let d = density(t)?; java(t, o, d, 0) }
    },
    "nativeGetHardwareBuffer(J)Landroid/hardware/HardwareBuffer;" => nop_g, "nativeWrapHardwareBufferBitmap(Landroid/hardware/HardwareBuffer;J)Landroid/graphics/Bitmap;" => nop_g, "nativeWriteToParcel(JILandroid/os/Parcel;)Z" => nop_g,
);
pub fn density(t: &mut Thread) -> R<i32> { let m = jmethod!(t, "Landroid/graphics/Bitmap;", "getDefaultDensity", "()I"); Ok(t.call(m, &[])? as i32) }

// ---- чтение картинок ----

pub enum Src { Codec(sk::Codec<'static>), Webp(Vec<u8>, u32, u32, bool, Option<EncodedImageFormat>) }
pub struct Pic { pub src: Src, pub w: i32, pub h: i32, pub turn: sk::EncodedOrigin, pub nine: Option<Vec<u8>>, /// сам файл — для живых картинок
    pub raw: Option<sk::Data> }
impl Pic {
    pub fn open(b: &[u8]) -> Option<Pic> {
        if b.len() > 16 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" {
            let d = image_webp::WebPDecoder::new(std::io::Cursor::new(b)).ok()?;
            let ((w, h), al) = (d.dimensions(), d.has_alpha());
            return Some(Pic { src: Src::Webp(b.to_vec(), w, h, al, None), w: w as i32, h: h as i32, turn: sk::EncodedOrigin::TopLeft, nine: None, raw: None });
        }
        let c = sk::Codec::from_data(sk::Data::new_copy(b))?; let raw = b.starts_with(b"GIF8").then(|| sk::Data::new_copy(b));
        let (s, turn) = (c.dimensions(), c.origin());
        Some(Pic { src: Src::Codec(c), w: s.width, h: s.height, turn, nine: chunk(b), raw })
    }
    pub fn mime(&self) -> &'static str { match &self.src { Src::Webp(..) => "image/webp", Src::Codec(c) => match c.encoded_format() { EncodedImageFormat::JPEG => "image/jpeg", EncodedImageFormat::PNG => "image/png", EncodedImageFormat::GIF => "image/gif", EncodedImageFormat::BMP => "image/bmp", EncodedImageFormat::ICO => "image/x-ico", EncodedImageFormat::WBMP => "image/vnd.wap.wbmp", _ => "image/x-unknown" } } }
    pub fn opaque(&self) -> bool { match &self.src { Src::Webp(_, _, _, a, _) => !a, Src::Codec(c) => c.info().alpha_type() == AlphaType::Opaque } }
    /// Распаковать и уменьшить до нужного размера.
    pub fn decode(&mut self, w: i32, h: i32, config: i32, premul: bool) -> Option<Bm> {
        let mut full = Bm::new(self.w, self.h, if w == self.w && h == self.h && premul { config } else { 5 }, None, false);
        full.has_alpha = !self.opaque() && full.has_alpha;
        match &mut self.src {
            Src::Codec(c) => {
                let i = if premul { full.info.clone() } else { full.info.with_alpha_type(AlphaType::Unpremul) };
                let r = c.get_pixels_with_options(&i, full.pixels(), full.row, None);
                if !matches!(r, sk::codec::Result::Success | sk::codec::Result::IncompleteInput | sk::codec::Result::ErrorInInput) { return None; }
                if !premul { full.info = i; }
            }
            Src::Webp(b, ww, hh, al, _) => {
                let mut d = image_webp::WebPDecoder::new(std::io::Cursor::new(&b[..])).ok()?;
                let mut px = vec![0u8; d.output_buffer_size()?];
                d.read_image(&mut px).ok()?;
                let rgba: Vec<u8> = if *al { px } else { px.chunks_exact(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect() };
                let mut rgba = rgba;
                let i = ImageInfo::new((*ww as i32, *hh as i32), ColorType::RGBA8888, AlphaType::Unpremul, Some(ColorSpace::new_srgb()));
                if !premul { full.info = full.info.with_alpha_type(AlphaType::Unpremul); }
                sk::Pixmap::new(&i, &mut rgba, *ww as usize * 4)?.read_pixels_to_pixmap(&mut full.pixmap(), (0, 0));
            }
        }
        if (w, h) == (self.w, self.h) { return Some(full); }
        let mut o = Bm::new(w, h, config, None, false);
        o.has_alpha = full.has_alpha && o.has_alpha;
        if !premul { o.info = o.info.with_alpha_type(AlphaType::Unpremul); }
        let sm = if w < self.w / 2 { sk::SamplingOptions::new(sk::FilterMode::Linear, sk::MipmapMode::Linear) } else { crate::gfx::sampling(true) };
        full.image().scale_pixels(&mut o.pixmap(), sm, None);
        Some(o)
    }
}
/// Разметка «девятки» из PNG.
fn chunk(b: &[u8]) -> Option<Vec<u8>> {
    if !b.starts_with(b"\x89PNG") { return None; }
    let mut at = 8;
    while at + 12 <= b.len() {
        let n = u32::from_be_bytes(b[at..at + 4].try_into().unwrap()) as usize;
        match &b[at + 4..at + 8] { b"npTc" => return b.get(at + 8..at + 8 + n).filter(|c| c.len() >= 32).map(Nine::native), b"IDAT" => return None, _ => at = at.checked_add(12 + n)? }
    }
    None
}
/// Разметка записана в точках исходной картинки: растянуть вместе с ней.
fn stretch(n: &mut [u8], scale: f32) {
    if scale == 1. { return; }
    let (nx, ny) = (n[1] as usize, n[2] as usize);
    for i in (12..28).step_by(4).chain((32..32 + (nx + ny) * 4).step_by(4)) { if let Some(s) = n.get_mut(i..i + 4) { let v = (i32::from_le_bytes(s.try_into().unwrap()) as f32 * scale + 0.5) as i32; s.copy_from_slice(&v.to_le_bytes()); } }
}
macro_rules! op { ($t:expr, $n:literal, $d:literal) => { joff!($t, "Landroid/graphics/BitmapFactory$Options;", $n, $d) }; }
fn config_of(t: &mut Thread, c: Ref) -> R<i32> { if c == 0 { return Ok(5); } Ok(heap::get(c, joff!(t, "Landroid/graphics/Bitmap$Config;", "nativeInt", "I"))) }
pub fn config(t: &mut Thread, n: i32) -> R<Ref> { let m = jmethod!(t, "Landroid/graphics/Bitmap$Config;", "nativeToConfig", "(I)Landroid/graphics/Bitmap$Config;"); Ok(t.call(m, &[n as u32])? as Ref) }
pub fn decode(t: &mut Thread, b: &[u8], pad: Ref, o: Ref) -> R<u64> {
    let (mut sample, mut bounds, mut mutable, mut premul, mut conf, mut scale, mut den) = (1, false, false, true, 5, 1f32, 0);
    let mut reuse = 0;
    if o != 0 {
        heap::put(o, op!(t, "outWidth", "I"), -1); heap::put(o, op!(t, "outHeight", "I"), -1); heap::put(o, op!(t, "outMimeType", "Ljava/lang/String;"), 0u32);
        sample = heap::get::<i32>(o, op!(t, "inSampleSize", "I")).max(1);
        bounds = heap::get::<u8>(o, op!(t, "inJustDecodeBounds", "Z")) != 0;
        mutable = heap::get::<u8>(o, op!(t, "inMutable", "Z")) != 0;
        premul = heap::get::<u8>(o, op!(t, "inPremultiplied", "Z")) != 0;
        let c = heap::get(o, op!(t, "inPreferredConfig", "Landroid/graphics/Bitmap$Config;"));
        conf = config_of(t, c)?;
        reuse = heap::get(o, op!(t, "inBitmap", "Landroid/graphics/Bitmap;"));
        if heap::get::<u8>(o, op!(t, "inScaled", "Z")) != 0 {
            let g = |t: &mut Thread| -> R<_> { Ok((heap::get::<i32>(o, op!(t, "inDensity", "I")), heap::get::<i32>(o, op!(t, "inTargetDensity", "I")), heap::get::<i32>(o, op!(t, "inScreenDensity", "I")))) };
            let (d, target, screen) = g(t)?;
            if d != 0 && target != 0 && d != screen { scale = target as f32 / d as f32; }
        }
        den = 0;
    }
    let Some(mut p) = t.safe(|| Pic::open(b)) else { return Ok(0) };
    let (mut w, mut h) = ((p.w / sample).max(1), (p.h / sample).max(1));
    if scale != 1. { w = (w as f32 * scale + 0.5) as i32; h = (h as f32 * scale + 0.5) as i32; }
    if p.opaque() && conf == 4 { conf = 3; }
    if o != 0 {
        heap::put(o, op!(t, "outWidth", "I"), w); heap::put(o, op!(t, "outHeight", "I"), h);
        let m = t.string(p.mime())?;
        heap::put(o, op!(t, "outMimeType", "Ljava/lang/String;"), m);
        let c = config(t, conf)?;
        heap::put(o, op!(t, "outConfig", "Landroid/graphics/Bitmap$Config;"), c);
        if bounds { return Ok(0); }
    }
    let nine = p.nine.take();
    let Some(mut out) = t.safe(|| p.decode(w.max(1), h.max(1), conf, premul)) else { return Ok(0) };
    out.config = conf;
    out.mutable = mutable && conf != HARDWARE;
    if reuse != 0 {
        let to: i64 = heap::get(reuse, joff!(t, "Landroid/graphics/Bitmap;", "mNativePtr", "J"));
        let b = unsafe { &mut *(to as usize as *mut Bm) };
        out.mutable = true;
        *b = out;
        let m = jmethod!(t, "Landroid/graphics/Bitmap;", "reinit", "(IIZ)V");
        t.call(m, &[reuse, w as u32, h as u32, premul as u32])?;
        return Ok(reuse as u64);
    }
    let mut chunk = 0;
    if let Some(mut n) = nine {
        stretch(&mut n, scale);
        if let Some(x) = Nine::read(&n) { put_rect(t, pad, sk::IRect::new(x.pad[0], x.pad[2], x.pad[1], x.pad[3]))?; }
        chunk = t.new_bytes(&n)?;
    } else if pad != 0 { put_rect(t, pad, sk::IRect::new(-1, -1, -1, -1))?; }
    let _ = den;
    let d = density(t)?;
    java(t, out, d, chunk)
}
/// Прочитать поток Java до конца.
pub fn drain(t: &mut Thread, s: Ref, tmp: Ref) -> R<Vec<u8>> {
    let m = jmethod!(t, "Ljava/io/InputStream;", "read", "([BII)I");
    let mut v = vec![];
    let tmp = if tmp == 0 || array_len(tmp) == 0 { t.array_of("B", 16384)? } else { tmp };
    loop {
        let n = t.call_virtual(m, &[s, tmp, 0, array_len(tmp) as u32])? as i32;
        if n < 0 { return Ok(v); }
        v.extend_from_slice(array::<u8>(tmp).get(..n as usize).unwrap_or(&[]));
    }
}
fn read_fd(t: &mut Thread, o: Ref) -> R<Vec<u8>> {
    let fd = io::fd_num(t, o)?;
    let at = posix::lseek(fd, 0, 1).unwrap_or(0);
    let mut v = vec![];
    let mut b = vec![0u8; 65536];
    while let Ok(n) = posix::read(fd, &mut b) { if n == 0 { break; } v.extend_from_slice(&b[..n]); }
    let _ = posix::lseek(fd, at, 0);
    Ok(v)
}
pub static FACTORY: Table = graphics!("BitmapFactory":
    "nativeDecodeStream(Ljava/io/InputStream;[BLandroid/graphics/Rect;Landroid/graphics/BitmapFactory$Options;JJ)Landroid/graphics/Bitmap;" => |t, a| { let b = drain(t, a.r(0), a.r(1))?; decode(t, &b, a.r(2), a.r(3)) },
    "nativeDecodeByteArray([BIILandroid/graphics/BitmapFactory$Options;JJ)Landroid/graphics/Bitmap;" => |t, a| { let b = array::<u8>(a.r(0))[a.u(1)..a.u(1) + a.u(2)].to_vec(); decode(t, &b, 0, a.r(3)) },
    "nativeDecodeAsset(JLandroid/graphics/Rect;Landroid/graphics/BitmapFactory$Options;JJ)Landroid/graphics/Bitmap;" => |t, a| { let b = res::asset_bytes(a, 0); decode(t, b, a.r(2), a.r(3)) },
    "nativeDecodeFileDescriptor(Ljava/io/FileDescriptor;Landroid/graphics/Rect;Landroid/graphics/BitmapFactory$Options;JJ)Landroid/graphics/Bitmap;" => |t, a| { let b = read_fd(t, a.r(0))?; decode(t, &b, a.r(1), a.r(2)) },
    "nativeIsSeekable(Ljava/io/FileDescriptor;)Z" => |t, a| { let fd = io::fd_num(t, a.r(0))?; yes(posix::lseek(fd, 0, 1).is_ok()) },
);
fn decoder(t: &mut Thread, b: &[u8], src: Ref) -> R<u64> {
    let Some(mut p) = t.safe(|| Pic::open(b)) else { eprintln!("картинка не распознана: {} байт, начало {:02x?}", b.len(), &b[..b.len().min(12)]); return Err(new_error(t, src)?) }; let live = t.safe(|| super::anim::moves(&mut p)) as u32;
    let (w, h, n) = (p.w as u32, p.h as u32, p.nine.is_some() as u32);
    let q = two(Box::into_raw(Box::new(p)) as i64);
    Ok(new_with(t, "Landroid/graphics/ImageDecoder;", "(JIIZZ)V", &[q[0], q[1], w, h, live, n])? as u64)
}
fn new_error(t: &mut Thread, src: Ref) -> R<Exc> { let e = new_with(t, "Landroid/graphics/ImageDecoder$DecodeException;", "(ILjava/lang/Throwable;Landroid/graphics/ImageDecoder$Source;)V", &[3, 0, src])?; Ok(t.throw_ref(e)) }
pub static DECODER: Table = graphics!("ImageDecoder":
    "nCreate(JZLandroid/graphics/ImageDecoder$Source;)Landroid/graphics/ImageDecoder;" => |t, a| { let b = res::asset_bytes(a, 0); decoder(t, b, a.r(3)) },
    "nCreate([BIIZLandroid/graphics/ImageDecoder$Source;)Landroid/graphics/ImageDecoder;" => |t, a| { let b = array::<u8>(a.r(0))[a.u(1)..a.u(1) + a.u(2)].to_vec(); decoder(t, &b, a.r(4)) },
    "nCreate(Ljava/nio/ByteBuffer;IIZLandroid/graphics/ImageDecoder$Source;)Landroid/graphics/ImageDecoder;" => |t, a| { let (p, n) = buffer(t, a.r(0))?; let b = unsafe { std::slice::from_raw_parts(p, n) }.to_vec(); decoder(t, &b, a.r(4)) },
    "nCreate(Ljava/io/InputStream;[BZLandroid/graphics/ImageDecoder$Source;)Landroid/graphics/ImageDecoder;" => |t, a| { let b = drain(t, a.r(0), a.r(1))?; decoder(t, &b, a.r(3)) },
    "nCreate(Ljava/io/FileDescriptor;ZLandroid/graphics/ImageDecoder$Source;)Landroid/graphics/ImageDecoder;" => |t, a| { let b = read_fd(t, a.r(0))?; decoder(t, &b, a.r(2)) },
    "nClose(J)V" => |_, a| { drop_box::<Pic>(a.j(0) as usize); Ok(0) }, "nGetMimeType(J)Ljava/lang/String;" => |t, a| Ok(t.string(obj::<Pic>(a, 0).mime())? as u64), "nGetColorSpace(J)Landroid/graphics/ColorSpace;" => nop_g, "nGetPadding(JLandroid/graphics/Rect;)V" => |t, a| { let r = obj::<Pic>(a, 0).nine.as_ref().and_then(|n| Nine::read(n)).map_or(sk::IRect::new(-1, -1, -1, -1), |x| sk::IRect::new(x.pad[0], x.pad[2], x.pad[1], x.pad[3])); put_rect(t, a.r(2), r)?; Ok(0) },
    "nGetSampledSize(JI)Landroid/util/Size;" => |t, a| { let p = obj::<Pic>(a, 0); let k = a.i(2).max(1); Ok(new_with(t, "Landroid/util/Size;", "(II)V", &[(p.w / k).max(1) as u32, (p.h / k).max(1) as u32])? as u64) },
    "nDecodeBitmap(JLandroid/graphics/ImageDecoder;ZIILandroid/graphics/Rect;ZIZZZJZ)Landroid/graphics/Bitmap;" => |t, a| {
        let p = obj::<Pic>(a, 0);
        let (w, h, crop, mutable, alloc) = (a.i(4), a.i(5), a.r(6), a.b(7), a.i(8));
        let Some(mut b) = t.safe(|| p.decode(w, h, 5, !a.b(9))) else { return Err(new_error(t, 0)?) };
        if crop != 0 {
            let r = get_rect(t, crop)?;
            let mut o = Bm::new(r.width(), r.height(), 5, None, false);
            o.has_alpha = b.has_alpha;
            b.pixmap().read_pixels_to_pixmap(&mut o.pixmap(), (r.left, r.top));
            b = o;
        }
        b.mutable = mutable;
        if !mutable && alloc != 1 && alloc != 2 { b.config = HARDWARE; }
        let k = w as f32 / p.w as f32;
        let n = match p.nine.clone() { Some(mut n) => { stretch(&mut n, k); t.new_bytes(&n)? } None => 0 };
        let d = density(t)?;
        java(t, b, d, n)
    },
);
