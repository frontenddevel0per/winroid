//! Рисование: картинки, холсты и дерево узлов. Рисует Skia; список команд узла — свой, чтобы свойства узлов
//! (сдвиг, прозрачность, обрезка) читались в момент кадра, а не записи.
use skia_safe::{self as sk, canvas::SaveLayerRec, utils::shadow_utils, *};
use std::{cell::UnsafeCell, sync::{Arc, Mutex}};

pub mod font;
pub mod layout;
pub mod vector;

// ---- картинки ----

/// Пиксели лежат в памяти Skia со счётчиком ссылок: картинка и её Image смотрят на одно и то же.
pub struct Bm { pub info: ImageInfo, pub data: Data, pub row: usize, pub config: i32, pub mutable: bool, pub has_alpha: bool, pub gen: u32, image: Option<Image>, pub recycled: bool }
pub const HARDWARE: i32 = 7;
pub fn color_type(config: i32) -> ColorType { match config { 1 => ColorType::Alpha8, 3 => ColorType::RGB565, 4 => ColorType::ARGB4444, 6 => ColorType::RGBAF16, _ => ColorType::RGBA8888 } }
impl Bm {
    pub fn new(w: i32, h: i32, config: i32, cs: Option<ColorSpace>, mutable: bool) -> Bm {
        let ct = color_type(config);
        let info = ImageInfo::new((w, h), ct, if ct == ColorType::RGB565 { AlphaType::Opaque } else { AlphaType::Premul }, if ct == ColorType::Alpha8 { None } else { Some(cs.unwrap_or_else(ColorSpace::new_srgb)) });
        let row = info.min_row_bytes();
        Bm { data: Data::new_zero_initialized((row * h as usize).max(1)), info, row, config, mutable, has_alpha: ct != ColorType::RGB565, gen: 1, image: None, recycled: false }
    }
    /// Записывать может только владелец картинки: Android так же не защищает от гонок.
    #[allow(clippy::mut_from_ref)]
    pub fn pixels(&self) -> &mut [u8] { let b = self.data.as_bytes(); unsafe { std::slice::from_raw_parts_mut(b.as_ptr() as *mut u8, self.row * self.info.height() as usize) } }
    pub fn touch(&mut self) { self.gen = self.gen.wrapping_add(1); self.image = None; }
    pub fn draw_info(&self) -> ImageInfo { if self.has_alpha || self.info.color_type() == ColorType::RGB565 { self.info.clone() } else { self.info.with_alpha_type(AlphaType::Opaque) } }
    /// Картинка для рисования. У изменяемой пиксели общие, но для видеокарты каждая версия — новая.
    pub fn image(&mut self) -> Image {
        if self.mutable { self.image = None; }
        let i = self.draw_info();
        self.image.get_or_insert_with(|| images::raster_from_data(&i, self.data.clone(), self.row).expect("картинка")).clone()
    }
    pub fn pixmap(&self) -> Pixmap<'_> { Pixmap::new(&self.info, self.pixels(), self.row).expect("пиксели") }
    pub fn copy(&self, config: i32, mutable: bool) -> Bm {
        let mut b = Bm::new(self.info.width(), self.info.height(), config, self.info.color_space(), mutable);
        b.has_alpha = self.has_alpha && b.has_alpha;
        self.pixmap().read_pixels_to_pixmap(&mut b.pixmap(), (0, 0));
        b
    }
}
unsafe impl Send for Bm {}

// ---- список команд ----

pub enum Op { Do(Box<dyn Fn(&Canvas)>), Node(Arc<Node>), Reorder(bool) }
#[derive(Default)]
pub struct List { pub ops: Vec<Op>, pub pictures: usize }
unsafe impl Send for List {}
unsafe impl Sync for List {}

/// Холст Java: рисует в картинку сразу или записывает команды.
pub struct Cv { to: To, pub w: i32, pub h: i32, st: Vec<(Matrix, Rect)>, pub opaque: bool }
enum To { Direct(OwnedCanvas<'static>, #[allow(dead_code)] Data), Borrowed(*const Canvas), Record(List), Nothing }
impl Cv {
    fn with(to: To, w: i32, h: i32) -> Cv { Cv { to, w, h, st: vec![(Matrix::new_identity(), Rect::from_iwh(w, h))], opaque: false } }
    pub fn bitmap(b: Option<&mut Bm>) -> Cv {
        let Some(b) = b else { return Cv::with(To::Nothing, 0, 0) };
        b.touch();
        let (w, h) = (b.info.width(), b.info.height());
        let px: &'static mut [u8] = unsafe { std::mem::transmute(b.pixels()) };
        let mut c = Canvas::from_raster_direct(&b.draw_info(), px, b.row, None).map_or(Cv::with(To::Nothing, w, h), |c| Cv::with(To::Direct(c, b.data.clone()), w, h));
        c.opaque = !b.has_alpha;
        c
    }
    pub fn borrowed(c: &Canvas, w: i32, h: i32) -> Cv { let mut v = Cv::with(To::Borrowed(c), w, h); v.st[0].0 = c.local_to_device_as_3x3(); v }
    pub fn record(w: i32, h: i32) -> Cv { Cv::with(To::Record(List::default()), w, h) }
    pub fn finish(&mut self) -> List { match std::mem::replace(&mut self.to, To::Nothing) { To::Record(l) => l, _ => List::default() } }
    pub fn recording(&self) -> bool { matches!(self.to, To::Record(_)) }
    pub fn op(&mut self, f: impl Fn(&Canvas) + 'static) {
        match &mut self.to { To::Direct(c, _) => f(c), To::Borrowed(c) => f(unsafe { &**c }), To::Record(l) => l.ops.push(Op::Do(Box::new(f))), To::Nothing => {} }
    }
    pub fn push(&mut self, o: Op) { match &mut self.to { To::Record(l) => l.ops.push(o), To::Direct(c, _) => if let Op::Node(n) = o { draw_node(c, &n, &Light::default()); }, _ => {} } }

    // ---- состояние: ведём сами, чтобы запись не держала настоящий холст ----
    pub fn matrix(&self) -> Matrix { self.st.last().unwrap().0 }
    pub fn depth(&self) -> i32 { self.st.len() as i32 }
    pub fn save(&mut self) -> i32 { let s = *self.st.last().unwrap(); self.st.push(s); self.op(|c| { c.save(); }); self.st.len() as i32 - 1 }
    pub fn save_layer(&mut self, b: Option<Rect>, p: Option<Paint>) -> i32 {
        let s = *self.st.last().unwrap();
        self.st.push(s);
        self.op(move |c| { let mut r = SaveLayerRec::default(); if let Some(b) = &b { r = r.bounds(b); } if let Some(p) = &p { r = r.paint(p); } c.save_layer(&r); });
        self.st.len() as i32 - 1
    }
    pub fn restore(&mut self) -> bool { if self.st.len() < 2 { return false; } self.st.pop(); self.op(|c| { c.restore(); }); true }
    pub fn restore_to(&mut self, n: i32) { while self.st.len() as i32 > n.max(1) { self.restore(); } }
    pub fn concat(&mut self, m: Matrix) { let s = self.st.last_mut().unwrap(); s.0.pre_concat(&m); self.op(move |c| { c.concat(&m); }); }
    pub fn set_matrix(&mut self, m: Matrix) {
        let old = self.st.last().unwrap().0;
        self.st.last_mut().unwrap().0 = m;
        // в записи холст узла начинается не с нуля экрана: заменяем через разницу
        if self.recording() { if let Some(i) = old.invert() { let d = Matrix::concat(&i, &m); self.op(move |c| { c.concat(&d); }); } } else { self.op(move |c| { c.set_matrix(&M44::from(m)); }); }
    }
    fn cut(&mut self, r: Rect, intersect: bool) -> bool {
        let s = self.st.last_mut().unwrap();
        if intersect { let d = s.0.map_rect(r).0; if !s.1.intersect(d) { s.1 = Rect::default(); } }
        !s.1.is_empty()
    }
    pub fn clip_rect(&mut self, r: Rect, op: ClipOp) -> bool { self.op(move |c| { c.clip_rect(r, op, false); }); self.cut(r, op == ClipOp::Intersect) }
    pub fn clip_path(&mut self, p: Path, op: ClipOp) -> bool { let b = *p.bounds(); self.op(move |c| { c.clip_path(&p, op, true); }); self.cut(b, op == ClipOp::Intersect) }
    pub fn clip_bounds(&self) -> IRect { let s = self.st.last().unwrap(); s.0.invert().filter(|_| !s.1.is_empty()).map_or(IRect::default(), |i| i.map_rect(s.1).0.round_out()) }
    pub fn reject(&self, r: Rect) -> bool { let s = self.st.last().unwrap(); let mut d = s.0.map_rect(r.with_outset((1.0, 1.0))).0; !d.intersect(s.1) }
}

// ---- узлы ----

#[derive(Clone, Default)]
pub enum Outline { #[default] None, Empty, Round(Rect, f32, f32), Path(Path, f32) }
#[derive(Clone)]
pub struct Props {
    pub l: i32, pub t: i32, pub r: i32, pub b: i32, pub alpha: f32, pub tx: f32, pub ty: f32, pub tz: f32, pub elevation: f32, pub rot: f32, pub rx: f32, pub ry: f32, pub sx: f32, pub sy: f32, pub px: f32, pub py: f32, pub pivot: bool, pub camera: f32,
    pub clip_bounds: bool, pub clip: Option<IRect>, pub clip_outline: bool, pub outline: Outline, pub reveal: Option<(f32, f32, f32)>, pub overlap: bool, pub layer: i32, pub paint: Option<Paint>, pub ambient: u32, pub spot: u32, pub fixed: Option<Matrix>, pub anim: Option<Matrix>, pub backwards: bool, pub receiver: bool, pub dark: bool,
}
impl Default for Props {
    fn default() -> Props { Props { l: 0, t: 0, r: 0, b: 0, alpha: 1., tx: 0., ty: 0., tz: 0., elevation: 0., rot: 0., rx: 0., ry: 0., sx: 1., sy: 1., px: 0., py: 0., pivot: false, camera: 0., clip_bounds: true, clip: None, clip_outline: false, outline: Outline::None, reveal: None, overlap: true, layer: 0, paint: None, ambient: 0xff000000, spot: 0xff000000, fixed: None, anim: None, backwards: false, receiver: false, dark: true } }
}
impl Props {
    pub fn w(&self) -> f32 { (self.r - self.l) as f32 }
    pub fn h(&self) -> f32 { (self.b - self.t) as f32 }
    pub fn z(&self) -> f32 { self.elevation + self.tz }
    pub fn pivot(&self) -> Point { if self.pivot { Point::new(self.px, self.py) } else { Point::new(self.w() / 2., self.h() / 2.) } }
    /// Преобразование без сдвига left/top.
    pub fn matrix(&self) -> Matrix {
        let p = self.pivot();
        if self.rx == 0. && self.ry == 0. {
            let mut m = Matrix::translate((self.tx, self.ty));
            if self.rot != 0. { m.pre_rotate(self.rot, p); }
            if self.sx != 1. || self.sy != 1. { m.pre_scale((self.sx, self.sy), p); }
            return m;
        }
        // Sk3DView: камера на расстоянии |camera| дюймов по 72 точки
        let z = if self.camera == 0. { 8. } else { self.camera.abs() } * 72.;
        let r = |a: f32, x: f32, y: f32, z: f32| M44::rotate(V3 { x, y, z }, a.to_radians());
        let mut view = M44::new_identity();
        view.pre_concat(&r(self.rx, 1., 0., 0.)).pre_concat(&r(self.ry, 0., 1., 0.)).pre_concat(&r(self.rot, 0., 0., 1.));
        let mut m = persp(&view, z);
        m.pre_scale((self.sx, self.sy), None).pre_translate((-p.x, -p.y)).post_translate((p.x + self.tx, p.y + self.ty));
        m
    }
}
/// Проекция повёрнутой плоскости z = 0 на экран с расстояния d.
pub fn persp(m: &M44, d: f32) -> Matrix {
    let g = |r: usize, c: usize| m.rc(r, c);
    Matrix::new_all(g(0, 0), g(0, 1), g(0, 3), g(1, 0), g(1, 1), g(1, 3), -g(2, 0) / d, -g(2, 1) / d, 1. - g(2, 3) / d)
}
pub struct Node(UnsafeCell<Inner>);
#[derive(Default)]
pub struct Inner { pub p: Props, pub list: Option<List>, pub name: String, pub anims: Vec<Arc<super::natives::android::node::Anim>>, pub watcher: u32 }
// узлы меняет и рисует один поток — главный поток приложения
unsafe impl Send for Node {}
unsafe impl Sync for Node {}
impl Node {
    pub fn new(name: String) -> Arc<Node> { Arc::new(Node(UnsafeCell::new(Inner { name, ..Default::default() }))) }
    #[allow(clippy::mut_from_ref)]
    pub fn get(&self) -> &mut Inner { unsafe { &mut *self.0.get() } }
}
pub struct Light { pub at: Point3, pub radius: f32, pub ambient: f32, pub spot: f32 }
impl Default for Light { fn default() -> Light { Light { at: Point3::new(360., 0., 1200.), radius: 1600., ambient: 0.039, spot: 0.19 } } }

fn shadow(c: &Canvas, n: &Inner, l: &Light) {
    let p = &n.p;
    let (path, a) = match &p.outline { Outline::Round(r, rad, a) => (Path::rrect(RRect::new_rect_xy(r, *rad, *rad), None), *a), Outline::Path(p, a) => (p.clone(), *a), _ => return };
    let a = a * p.alpha;
    if a <= 0. || p.z() <= 0. { return; }
    c.save();
    c.translate((p.l as f32, p.t as f32));
    if let Some(m) = &p.fixed { c.concat(m); }
    if let Some(m) = &p.anim { c.concat(m); }
    c.concat(&p.matrix());
    let path = match p.reveal { Some((x, y, r)) => path.op(&Path::circle((x, y), r, None), PathOp::Intersect).unwrap_or(path), None => path };
    let k = |c: u32, s: f32| Color::new(c & 0xffffff | ((a * s * ((c >> 24) as f32)).round() as u32) << 24);
    shadow_utils::draw_shadow(c, &path, (0., 0., p.z()), l.at, l.radius, k(p.ambient, l.ambient), k(p.spot, l.spot), if a < 1. { Some(shadow_utils::ShadowFlags::TRANSPARENT_OCCLUDER) } else { None });
    c.restore();
}
/// Где на экране оказались узлы, за местом которых следит Java (`SurfaceView` двигает за собой свой слой).
pub static PLACES: Mutex<Vec<(u32, IRect)>> = Mutex::new(vec![]);
pub fn draw_node(c: &Canvas, n: &Node, l: &Light) {
    let i = n.get();
    let p = &i.p;
    let Some(list) = &i.list else { return };
    if p.alpha <= 0. || p.sx == 0. || p.sy == 0. { return; }
    let depth = c.save();
    c.translate((p.l as f32, p.t as f32));
    if let Some(m) = &p.fixed { c.concat(m); }
    if let Some(m) = &p.anim { c.concat(m); }
    c.concat(&p.matrix());
    let all = Rect::from_wh(p.w(), p.h());
    if i.watcher != 0 { PLACES.lock().unwrap().push((i.watcher, c.local_to_device_as_3x3().map_rect(all).0.round())); }
    if p.layer != 0 {
        let mut q = p.paint.clone().unwrap_or_default();
        q.set_alpha_f(q.alpha_f() * p.alpha);
        if p.w() <= 0. || p.h() <= 0. { c.restore_to_count(depth); return; }
        c.clip_rect(all, None, false);
        c.save_layer(&SaveLayerRec::default().bounds(&all).paint(&q));
    } else if p.alpha < 1. { c.save_layer_alpha_f(if p.clip_bounds { Some(all) } else { None }, p.alpha); }
    if p.clip_bounds { c.clip_rect(all, None, false); }
    if let Some(r) = &p.clip { c.clip_irect(r, None); }
    if p.clip_outline { match &p.outline { Outline::Round(r, a, _) => { c.clip_rrect(RRect::new_rect_xy(r, *a, *a), None, true); } Outline::Path(q, _) => { c.clip_path(q, None, true); } Outline::Empty => { c.clip_rect(Rect::default(), None, false); } _ => {} } }
    if let Some((x, y, r)) = p.reveal { c.clip_path(&Path::circle((x, y), r, None), None, true); }
    draw_list(c, list, l);
    c.restore_to_count(depth);
}
pub fn draw_list(c: &Canvas, list: &List, l: &Light) {
    let mut sorting = false;
    let mut later: Vec<(f32, &Arc<Node>, M44)> = vec![];
    let flush = |later: &mut Vec<(f32, &Arc<Node>, M44)>| {
        later.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, n, m) in later.drain(..) { c.save(); c.set_matrix(&m); shadow(c, n.get(), l); draw_node(c, n, l); c.restore(); }
    };
    for (k, o) in list.ops.iter().enumerate() {
        match o {
            Op::Do(f) => f(c),
            Op::Reorder(on) => {
                flush(&mut later);
                sorting = *on;
                if sorting {
                    // с отрицательной высотой — под всеми
                    let mut under: Vec<_> = list.ops[k + 1..].iter().take_while(|o| !matches!(o, Op::Reorder(_))).filter_map(|o| if let Op::Node(n) = o { (n.get().p.z() < 0.).then_some(n) } else { None }).collect();
                    under.sort_by(|a, b| a.get().p.z().total_cmp(&b.get().p.z()));
                    for n in under { draw_node(c, n, l); }
                }
            }
            Op::Node(n) => {
                let z = n.get().p.z();
                if sorting && z > 0. { later.push((z, n, c.local_to_device())); } else if !sorting || z == 0. { draw_node(c, n, l); }
            }
        }
    }
    flush(&mut later);
}

// ---- поверхности и экран ----

/// Поверхность окна: приложение рисует в свой кадр, экран показывает последний готовый.
pub struct Layer { pub s: Mutex<Frame>, pub name: String, pub id: u64, pub kids: Mutex<Vec<Arc<Layer>>>, pub geo: Mutex<Geo>, /// номер `SurfaceTexture`, которой нужны кадры; 0 — слой на экране
    pub tex: std::sync::atomic::AtomicU32 }
/// Место дочернего слоя (`SurfaceView`) в окне: `z` меньше нуля — под окном, оно оставляет для него дыру.
pub struct Geo { pub at: (f32, f32), pub m: [f32; 4], pub z: i32, pub hidden: bool, pub crop: Option<IRect>, pub alpha: f32, pub up: std::sync::Weak<Layer> }
impl Default for Geo { fn default() -> Geo { Geo { at: (0., 0.), m: [1., 0., 0., 1.], z: 0, hidden: false, crop: None, alpha: 1., up: Default::default() } } }
/// `gpu` — последний кадр лежит в видеокарте (`gpu.rs`, под номером поверхности), а не в `shown`.
#[derive(Default)]
pub struct Frame { pub w: i32, pub h: i32, pub back: Option<Surface>, pub shown: Option<Image>, pub gpu: bool, pub frames: u64, pub dead: bool, pub canvas: Option<Box<Bm>>, /// размер картинки, если он задан отдельно от размера слоя
    pub buf: Option<(i32, i32)> }
unsafe impl Send for Frame {}
impl Layer {
    pub fn new(name: String, w: i32, h: i32) -> Arc<Layer> { Arc::new(Layer { s: Mutex::new(Frame { w, h, ..Default::default() }), name, id: crate::gpu::next_id(), kids: Default::default(), geo: Default::default(), tex: Default::default() }) }
    /// Сделать дочерним слоя `up` (`None` — ничьим).
    pub fn attach(self: &Arc<Layer>, up: Option<&Arc<Layer>>) {
        let old = std::mem::take(&mut self.geo.lock().unwrap().up).upgrade(); if let Some(o) = old { o.kids.lock().unwrap().retain(|k| !Arc::ptr_eq(k, self)); }
        if let Some(u) = up { if Arc::ptr_eq(u, self) { return } self.geo.lock().unwrap().up = Arc::downgrade(u); u.kids.lock().unwrap().push(self.clone()); }
    }
    /// Показать готовую картинку.
    pub fn show(&self, i: Image) {
        { let mut s = self.s.lock().unwrap(); if s.dead { return } s.shown = Some(i); s.gpu = false; s.frames += 1; }
        match self.tex.load(std::sync::atomic::Ordering::Relaxed) { 0 => crate::screen::changed(), id => crate::natives::android::soft::arrived(id) }
    }
    /// Нарисовать кадр и показать.
    pub fn draw(&self, f: impl Fn(&Canvas)) {
        let size = { let s = self.s.lock().unwrap(); if s.dead || s.w <= 0 || s.h <= 0 { return } (s.w, s.h) };
        // без замка: поток видеокарты берёт его, когда складывает окна в кадр
        if crate::gpu::draw(self.id, size, &f) {
            let mut s = self.s.lock().unwrap(); s.gpu = true; s.shown = None; s.back = None; s.frames += 1; drop(s);
            crate::screen::changed(); return
        }
        let mut s = self.s.lock().unwrap();
        s.shown = None; // иначе Skia скопировала бы прошлый кадр, прежде чем его стереть
        if s.back.as_ref().is_none_or(|b| (b.image_info().width(), b.image_info().height()) != size) { s.back = surfaces::raster_n32_premul(size); }
        let Some(b) = &mut s.back else { return };
        b.canvas().clear(Color::TRANSPARENT);
        f(b.canvas());
        let i = b.image_snapshot();
        s.shown = Some(i);
        s.gpu = false;
        s.frames += 1;
        drop(s);
        crate::screen::changed();
    }
    /// Последний кадр в обычной памяти.
    pub fn image(&self) -> Option<Image> { let g = { let s = self.s.lock().unwrap(); if !s.gpu { return s.shown.clone() } self.id }; crate::gpu::image(g) }
}
impl Drop for Layer { fn drop(&mut self) { if self.s.get_mut().is_ok_and(|s| s.gpu) { crate::gpu::free(self.id) } } }
pub fn sampling(filter: bool) -> SamplingOptions { if filter { SamplingOptions::new(FilterMode::Linear, MipmapMode::None) } else { SamplingOptions::default() } }
pub fn rect(l: f32, t: f32, r: f32, b: f32) -> Rect { sk::Rect::new(l, t, r, b) }
