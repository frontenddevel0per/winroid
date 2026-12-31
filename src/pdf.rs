//! `PdfRenderer`: страницы PDF рисует система компьютера — Windows.Data.Pdf, на маке CoreGraphics.
use crate::{gfx::{sampling, Cv}, heap, joff, natives::{android::{bitmap::bm, opt}, Table, A}};
use skia_safe as sk;
use std::{collections::BTreeMap, sync::{Arc, Mutex}};

trait Doc: Send + Sync { fn count(&self) -> u32; /** Размер страницы в точках. */ fn size(&self, n: u32) -> Option<(f32, f32)>; /** Страница целиком, прозрачная там, где ничего нет. */ fn draw(&self, n: u32, w: i32, h: i32) -> Option<sk::Image>; }
static OPEN: Mutex<(u64, BTreeMap<u64, Arc<dyn Doc>>)> = Mutex::new((0, BTreeMap::new()));
fn doc(k: i64) -> Option<Arc<dyn Doc>> { OPEN.lock().unwrap().1.get(&(k as u64)).cloned() }

/// Документ, который приложение рисует само (`PdfDocument`): страницы записываем командами, файл собирает Skia.
#[derive(Default)]
struct Out { pages: Vec<(i32, i32, sk::Rect, crate::gfx::List)>, now: Option<(usize, i32, i32, sk::Rect)> }
fn out(a: A) -> &'static mut Out { crate::natives::android::obj(a, 1) }
fn whole(o: &Out) -> Vec<u8> {
    let mut b = vec![]; let m = sk::pdf::Metadata::default(); let mut d = sk::pdf::new_document(&mut b, Some(&m));
    for (w, h, r, l) in &o.pages { let mut p = d.begin_page((*w as f32, *h as f32), Some(r)); let c = p.canvas(); c.save(); c.translate((r.left, r.top)); crate::gfx::draw_list(c, l, &Default::default()); c.restore(); d = p.end_page(); } d.close(); b
}
pub static PDF: Table = &[
    ("Landroid/graphics/pdf/PdfDocument;->nativeCreateDocument()J", |_, _| crate::natives::android::boxed(Out::default())),
    ("Landroid/graphics/pdf/PdfDocument;->nativeClose(J)V", |_, a| { crate::natives::android::drop_box::<Out>(a.j(1) as usize); Ok(0) }),
    ("Landroid/graphics/pdf/PdfDocument;->nativeStartPage(JIIIIII)J", |_, a| { let r = sk::Rect::new(a.i(4) as f32, a.i(5) as f32, a.i(6) as f32, a.i(7) as f32); let c = Box::into_raw(Box::new(Cv::record(r.width() as i32, r.height() as i32))); crate::natives::android::obj::<Out>(a, 0).now = Some((c as usize, a.i(2), a.i(3), r)); Ok(c as u64) }),
    ("Landroid/graphics/pdf/PdfDocument;->nativeFinishPage(J)V", |_, a| { let o = out(a); if let Some((c, w, h, r)) = o.now.take() { let l = unsafe { &mut *(c as *mut Cv) }.finish(); o.pages.push((w, h, r, l)); } Ok(0) }),
    ("Landroid/graphics/pdf/PdfDocument;->nativeWriteTo(JLjava/io/OutputStream;[B)V", |t, a| { let o = out(a); let b = t.safe(|| whole(o)); crate::natives::android::bitmap::out_bytes(t, a.r(3), a.r(4), &b)?; Ok(0) }),
    ("Landroid/graphics/pdf/PdfRenderer;->nativeCreate(IJ)J", |t, a| {
        let n = a.j(1).max(0) as usize; if n > 512 << 20 { return Err(t.throw("Ljava/io/IOException;", "cannot create document. Error: 1")) } let mut b = vec![0u8; n]; let mut at = 0; while at < n { match crate::posix::pread(a.i(0), &mut b[at..], at as i64) { Ok(0) | Err(_) => break, Ok(k) => at += k } } b.truncate(at);
        match t.safe(|| sys::open(b)) { Some(d) => { let mut o = OPEN.lock().unwrap(); o.0 += 1; let k = o.0; o.1.insert(k, d); Ok(k) } None => Err(t.throw("Ljava/io/IOException;", "file not in PDF format or corrupted")) }
    }),
    ("Landroid/graphics/pdf/PdfRenderer;->nativeClose(J)V", |_, a| { OPEN.lock().unwrap().1.remove(&(a.j(0) as u64)); Ok(0) }),
    ("Landroid/graphics/pdf/PdfRenderer;->nativeGetPageCount(J)I", |_, a| Ok(doc(a.j(0)).map_or(0, |d| d.count()) as u64)),
    ("Landroid/graphics/pdf/PdfRenderer;->nativeScaleForPrinting(J)Z", |_, _| Ok(0)),
    ("Landroid/graphics/pdf/PdfRenderer;->nativeOpenPageAndGetSize(JILandroid/graphics/Point;)J", |t, a| {
        let n = a.i(2) as u32; let Some((w, h)) = doc(a.j(0)).and_then(|d| t.safe(|| d.size(n))) else { return Err(t.throw("Ljava/lang/IllegalStateException;", "cannot load page")) };
        heap::put(a.r(3), joff!(t, "Landroid/graphics/Point;", "x", "I"), w.round() as i32); heap::put(a.r(3), joff!(t, "Landroid/graphics/Point;", "y", "I"), h.round() as i32); Ok(n as u64 + 1)
    }),
    ("Landroid/graphics/pdf/PdfRenderer;->nativeClosePage(J)V", |_, _| Ok(0)),
    ("Landroid/graphics/pdf/PdfRenderer;->nativeRenderPage(JJJIIIIJI)V", |t, a| {
        let Some(d) = doc(a.j(0)) else { return Ok(0) }; let n = (a.j(2) - 1).max(0) as u32; let Some((w, h)) = t.safe(|| d.size(n)) else { return Ok(0) }; let b = bm(a, 4); let clip = sk::Rect::new(a.i(6) as f32, a.i(7) as f32, a.i(8) as f32, a.i(9) as f32);
        // без матрицы страница занимает весь вырез
        let m = opt::<sk::Matrix>(a, 10).copied().unwrap_or_else(|| { let mut m = sk::Matrix::scale((clip.width() / w, clip.height() / h)); m.post_translate((clip.left, clip.top)); m });
        let (kx, ky) = ((m.scale_x().hypot(m.skew_y())).clamp(0.01, 8192. / w), (m.skew_x().hypot(m.scale_y())).clamp(0.01, 8192. / h)); let (pw, ph) = ((w * kx).ceil().max(1.), (h * ky).ceil().max(1.)); let Some(i) = t.safe(|| d.draw(n, pw as i32, ph as i32)) else { return Ok(0) };
        Cv::bitmap(Some(b)).op(move |c| { c.save(); c.clip_rect(clip, None, false); c.concat(&m); c.draw_image_rect_with_sampling_options(&i, None, sk::Rect::from_wh(w, h), sampling(true), &sk::Paint::default()); c.restore(); }); Ok(0)
    }),
];

#[cfg(windows)]
mod sys {
    use super::*;
    use windows::{Data::Pdf::*, Storage::Streams::*};
    struct D(PdfDocument);
    unsafe impl Send for D {}
    unsafe impl Sync for D {}
    fn init() { unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); } }
    pub fn open(b: Vec<u8>) -> Option<Arc<dyn Doc>> {
        init(); (|| -> windows::core::Result<Arc<dyn Doc>> { let s = InMemoryRandomAccessStream::new()?; let w = DataWriter::CreateDataWriter(&s)?; w.WriteBytes(&b)?; w.StoreAsync()?.join()?; w.FlushAsync()?.join()?; w.DetachStream()?; s.Seek(0)?; Ok(Arc::new(D(PdfDocument::LoadFromStreamAsync(&s)?.join()?))) })().inspect_err(|e| eprintln!("PDF: {e}")).ok()
    }
    impl Doc for D {
        fn count(&self) -> u32 { self.0.PageCount().unwrap_or(0) }
        fn size(&self, n: u32) -> Option<(f32, f32)> { init(); let z = self.0.GetPage(n).ok()?.Size().ok()?; Some((z.Width * 0.75, z.Height * 0.75)) } // 1/96 дюйма → точки
        fn draw(&self, n: u32, w: i32, h: i32) -> Option<sk::Image> {
            init(); (|| -> windows::core::Result<Vec<u8>> {
                let p = self.0.GetPage(n)?; let o = PdfPageRenderOptions::new()?; o.SetDestinationWidth(w as u32)?; o.SetDestinationHeight(h as u32)?; o.SetBackgroundColor(windows::UI::Color { A: 0, R: 255, G: 255, B: 255 })?; let s = InMemoryRandomAccessStream::new()?; p.RenderWithOptionsToStreamAsync(&s, &o)?.join()?;
                let z = s.Size()? as u32; let r = DataReader::CreateDataReader(&s.GetInputStreamAt(0)?)?; r.LoadAsync(z)?.join()?; let mut b = vec![0u8; z as usize]; r.ReadBytes(&mut b)?; Ok(b)
            })().inspect_err(|e| eprintln!("PDF: {e}")).ok().and_then(|b| sk::Image::from_encoded(sk::Data::new_copy(&b)))
        }
    }
}
#[cfg(target_os = "macos")]
mod sys {
    use super::*;
    use std::ffi::c_void;
    type P = *const c_void;
    #[repr(C)] #[derive(Clone, Copy, Default)] struct R { x: f64, y: f64, w: f64, h: f64 }
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGDataProviderCreateWithData(i: P, d: *const u8, n: usize, f: P) -> P; fn CGPDFDocumentCreateWithProvider(p: P) -> P; fn CGPDFDocumentGetNumberOfPages(d: P) -> usize; fn CGPDFDocumentGetPage(d: P, n: usize) -> P; fn CGPDFPageGetBoxRect(p: P, b: i32) -> R; fn CGPDFPageGetRotationAngle(p: P) -> i32;
        fn CGColorSpaceCreateDeviceRGB() -> P; fn CGBitmapContextCreate(d: *mut u8, w: usize, h: usize, b: usize, r: usize, s: P, i: u32) -> P; fn CGContextScaleCTM(c: P, x: f64, y: f64); fn CGContextTranslateCTM(c: P, x: f64, y: f64); fn CGContextRotateCTM(c: P, a: f64); fn CGContextDrawPDFPage(c: P, p: P); fn CGContextRelease(c: P); fn CGColorSpaceRelease(c: P); fn CGPDFDocumentRelease(d: P); fn CGDataProviderRelease(p: P);
    }
    struct D { d: usize, p: usize, _b: Vec<u8> }
    impl Drop for D { fn drop(&mut self) { unsafe { CGPDFDocumentRelease(self.d as P); CGDataProviderRelease(self.p as P); } } }
    pub fn open(b: Vec<u8>) -> Option<Arc<dyn Doc>> { unsafe { let p = CGDataProviderCreateWithData(std::ptr::null(), b.as_ptr(), b.len(), std::ptr::null()); let d = CGPDFDocumentCreateWithProvider(p); if d.is_null() { CGDataProviderRelease(p); return None } Some(Arc::new(D { d: d as usize, p: p as usize, _b: b })) } }
    impl D { fn page(&self, n: u32) -> Option<(P, R, i32)> { unsafe { let p = CGPDFDocumentGetPage(self.d as P, n as usize + 1); if p.is_null() { return None } Some((p, CGPDFPageGetBoxRect(p, 1), CGPDFPageGetRotationAngle(p).rem_euclid(360))) } } }
    impl Doc for D {
        fn count(&self) -> u32 { unsafe { CGPDFDocumentGetNumberOfPages(self.d as P) as u32 } }
        fn size(&self, n: u32) -> Option<(f32, f32)> { let (_, r, a) = self.page(n)?; Some(if a % 180 == 0 { (r.w as f32, r.h as f32) } else { (r.h as f32, r.w as f32) }) }
        fn draw(&self, n: u32, w: i32, h: i32) -> Option<sk::Image> {
            let (p, r, a) = self.page(n)?; let mut b = vec![0u8; (w * h * 4) as usize]; let z = self.size(n)?;
            unsafe {
                let s = CGColorSpaceCreateDeviceRGB(); let c = CGBitmapContextCreate(b.as_mut_ptr(), w as usize, h as usize, 8, w as usize * 4, s, 1); CGColorSpaceRelease(s); if c.is_null() { return None } CGContextScaleCTM(c, w as f64 / z.0 as f64, h as f64 / z.1 as f64);
                match a { 90 => { CGContextTranslateCTM(c, 0., r.w) } 180 => CGContextTranslateCTM(c, r.w, r.h), 270 => CGContextTranslateCTM(c, r.h, 0.), _ => {} } CGContextRotateCTM(c, -(a as f64).to_radians()); CGContextTranslateCTM(c, -r.x, -r.y); CGContextDrawPDFPage(c, p); CGContextRelease(c);
            }
            sk::images::raster_from_data(&sk::ImageInfo::new((w, h), sk::ColorType::RGBA8888, sk::AlphaType::Premul, None), sk::Data::new_copy(&b), w as usize * 4)
        }
    }
}
#[cfg(not(any(windows, target_os = "macos")))]
mod sys { use super::*; pub fn open(_: Vec<u8>) -> Option<Arc<dyn Doc>> { None } }

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn pdf_draws() {
    let b = "%PDF-1.1\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 100]/Contents 4 0 R>>endobj\n4 0 obj<</Length 25>>stream\n1 0 0 rg 0 50 100 50 re f\nendstream endobj\n"; let x = b.len();
    let o: Vec<usize> = (1..5).map(|i| b.find(&format!("{i} 0 obj")).unwrap()).collect(); let s = format!("{b}xref\n0 5\n0000000000 65535 f \n{}trailer<</Size 5/Root 1 0 R>>\nstartxref\n{x}\n%%EOF", o.iter().map(|o| format!("{o:010} 00000 n \n")).collect::<String>());
    assert!(sys::open(b"not pdf".to_vec()).is_none()); let d = sys::open(s.into_bytes()).unwrap(); let z = d.size(0).unwrap(); assert!(d.count() == 1 && (z.0 - 200.).abs() < 0.01 && (z.1 - 100.).abs() < 0.01, "{z:?}"); let i = d.draw(0, 400, 200).unwrap(); let i = i.to_raster_image(None).unwrap(); let p = i.peek_pixels().unwrap();
    let c = p.get_color((50, 50)); assert!(c.r() > 240 && c.g() < 40 && c.a() == 255, "{c:?}"); assert_eq!(p.get_color((300, 150)).a(), 0);
}
