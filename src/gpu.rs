//! Рисование видеокартой: свой поток с OpenGL, как RenderThread в Android. Всё, что живёт в видеокарте (поверхности окон, кадр окна),
//! не выходит за этот поток: контекст OpenGL и счётчики ссылок Skia чужих потоков не терпят. Приложение отдаёт сюда рисование и ждёт, пока
//! команды запишутся, — исполняет их видеокарта уже без него.
//! Нет видеокарты, драйвер упал в прошлый раз или контекст пропал — рисует процессор, как раньше (`Layer`, `window`).
//! `WR_GPU=0` — не пробовать; на маке — только `WR_GPU=1` (для проверки: контекст без окна, кадр читается обратно).
use crate::{fps, screen};
use skia_safe::{gpu::{self, direct_contexts, gl, surfaces as targets, Budgeted, DirectContext, SurfaceOrigin}, AlphaType, Canvas, Color, ColorType, Image, ImageInfo, Surface};
use std::{collections::HashMap, path::PathBuf, sync::{atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering::*}, mpsc, OnceLock}, time::{Duration, Instant}};

pub struct Gpu { maps: HashMap<u64, Surface>, frame: Option<(Surface, (i32, i32))>, ctx: DirectContext, screen: plat::Screen, shown: bool }
type Job = Box<dyn FnOnce(&mut Gpu) + Send>;
static JOBS: OnceLock<mpsc::Sender<Job>> = OnceLock::new();
static STATE: AtomicU8 = AtomicU8::new(0); // 1 — рисует видеокарта
/// Настройка «рисует процессор» (`gpu: false`).
pub static OFF: AtomicBool = AtomicBool::new(false);
/// Папка данных: в ней отметка «пробуем видеокарту», её стирает первый показанный кадр. Осталась два раза подряд — процесс падал
/// вместе с драйвером: неделю рисует процессор, потом пробуем снова (драйвер могли обновить). Один раз — не повод: окно могли закрыть сразу.
pub static HOME: OnceLock<PathBuf> = OnceLock::new();
const CACHE: usize = 96 << 20;

pub fn on() -> bool { STATE.load(Acquire) == 1 }
pub fn next_id() -> u64 { static N: AtomicU64 = AtomicU64::new(1); N.fetch_add(1, Relaxed) }
fn wanted() -> bool { match std::env::var("WR_GPU").as_deref() { Ok("0") => false, Ok(_) => true, _ => cfg!(windows) && !OFF.load(Relaxed) } }
fn mark() -> Option<PathBuf> { HOME.get().map(|h| h.join("gpu-try")) }

/// Завести поток. `window` — окно, в которое он будет показывать.
pub fn start(window: isize) -> bool {
    if !wanted() || JOBS.get().is_some() { return on() }
    if let Some(m) = mark() {
        let old = m.metadata().and_then(|x| x.modified()).ok().and_then(|x| x.elapsed().ok()).is_some_and(|a| a > Duration::from_secs(7 * 86400));
        let fell = if old { 0 } else { std::fs::read_to_string(&m).ok().and_then(|s| s.trim().parse::<u32>().ok()).unwrap_or(0) };
        if fell >= 2 && std::env::var_os("WR_GPU").is_none() { eprintln!("видеокарта: дважды не показала ни кадра — рисует процессор"); return false }
        let _ = std::fs::write(&m, (fell + 1).to_string());
    }
    let (tx, rx) = mpsc::channel::<Job>(); let (ok, ready) = mpsc::channel();
    std::thread::Builder::new().name("gpu".into()).stack_size(8 << 20).spawn(move || {
        let mut g = match open(window) { Ok(g) => g, Err(e) => { let _ = ok.send(Err(e)); return } };
        let _ = ok.send(Ok(())); let lose = std::env::var("WR_GPU_LOSE").ok().and_then(|v| v.parse().ok()).map(|ms| Instant::now() + Duration::from_millis(ms)); // проверка потери
        loop {
            match rx.recv_timeout(Duration::from_secs(3)) {
                Ok(j) => {
                    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| j(&mut g))).is_ok();
                    if !ran || g.ctx.abandoned() || g.screen.lost() || lose.is_some_and(|t| Instant::now() > t) { break }
                }
                // картинка стоит — отдаём память, которой давно не пользовались
                Err(mpsc::RecvTimeoutError::Timeout) => { g.ctx.perform_deferred_cleanup(Duration::from_secs(5), None); }
                Err(_) => return,
            }
        }
        // сон, смена драйвера: содержимое поверхностей пропало. Дальше рисует процессор
        eprintln!("видеокарта: контекст потерян — рисует процессор"); STATE.store(0, Release);
        g.ctx.abandon(); drop(g); drop(rx); screen::repaint();
    }).expect("поток рисования");
    let r = ready.recv().unwrap_or_else(|_| Err("поток упал".into()));
    match &r { Ok(()) => { let _ = JOBS.set(tx); STATE.store(1, Release) } Err(e) => { eprintln!("видеокарта не завелась: {e} — рисует процессор"); worked() } }
    r.is_ok()
}
fn worked() { if let Some(m) = mark() { let _ = std::fs::remove_file(m); } }
fn open(window: isize) -> Result<Gpu, String> {
    let (i, screen) = plat::open(window)?; let mut ctx = direct_contexts::make_gl(i, None).ok_or("Skia не приняла OpenGL")?;
    ctx.set_resource_cache_limit(CACHE); Ok(Gpu { maps: HashMap::new(), frame: None, ctx, screen, shown: false })
}
fn post(f: impl FnOnce(&mut Gpu) + Send + 'static) -> bool { on() && JOBS.get().is_some_and(|j| j.send(Box::new(f)).is_ok()) }
/// Выполнить на потоке рисования и дождаться. None — видеокарты (уже) нет.
fn run<R: Send>(f: impl FnOnce(&mut Gpu) -> R) -> Option<R> {
    if !on() { return None }
    struct Pass<T>(T);
    unsafe impl<T> Send for Pass<T> {}
    impl<T> Pass<T> { fn take(self) -> T { self.0 } }
    let (tx, rx) = mpsc::channel(); let f = Pass((f, tx));
    // Замыкание ссылается на наш стек и на непотоковые объекты. Мы стоим, пока его не выполнят или не выбросят (тогда закроется `tx`)
    let j: Box<dyn FnOnce(&mut Gpu) + Send + '_> = Box::new(move |g| { let (f, tx) = f.take(); let r = f(g); let _ = tx.send(r); });
    let j: Job = unsafe { std::mem::transmute(j) };
    JOBS.get()?.send(j).ok()?; rx.recv().ok()
}

/// Нарисовать кадр поверхности. false — не вышло, рисовать процессором.
pub fn draw(id: u64, (w, h): (i32, i32), f: &dyn Fn(&Canvas)) -> bool {
    let asked = Instant::now();
    run(|g| {
        let begun = Instant::now();
        if g.maps.get(&id).is_none_or(|s| (s.width(), s.height()) != (w, h)) {
            g.maps.remove(&id); let i = ImageInfo::new((w, h), ColorType::RGBA8888, AlphaType::Premul, None);
            let Some(s) = targets::render_target(&mut g.ctx, Budgeted::No, &i, None, SurfaceOrigin::BottomLeft, None, true, None) else { return false }; g.maps.insert(id, s);
        }
        let s = g.maps.get_mut(&id).unwrap(); let c = s.canvas(); let n = c.save(); c.clear(Color::TRANSPARENT); f(c); c.restore_to_count(n); let written = Instant::now(); let _ = g.ctx.flush_and_submit();
        if fps::on() { let ms = |d: Duration| d.as_secs_f32() * 1000.; crate::prof::gpu([ms(begun - asked), ms(written - begun), ms(written.elapsed())]) } true
    }).unwrap_or(false)
}
pub fn free(id: u64) { post(move |g| { g.maps.remove(&id); }); }
/// Картинка поверхности в обычной памяти: снимки экрана и копии.
pub fn image(id: u64) -> Option<Image> { run(|g| { let i = g.maps.get_mut(&id)?.image_snapshot(); i.make_raster_image(&mut g.ctx, None) }).flatten() }

fn compose(g: &mut Gpu, size: (i32, i32), (k, x, y): (f32, f32, f32), phone: (i32, i32)) -> bool {
    if g.frame.as_ref().is_none_or(|f| f.1 != size) { g.frame = None; let Some(s) = g.screen.frame(&mut g.ctx, size) else { return false }; g.frame = Some((s, size)); }
    let (f, maps) = (&mut g.frame.as_mut().unwrap().0, &mut g.maps); let c = f.canvas(); let n = c.save();
    c.clear(Color::BLACK); c.translate((x, y)); c.scale((k, k));
    screen::compose_with(c, phone.0, phone.1, &mut |c, l, at, s| { if let Some(m) = maps.get_mut(&l.id) { m.draw(c, at, s, None) } });
    c.restore_to_count(n); let _ = g.ctx.flush_and_submit(); true
}
/// Показать кадр в окне. `begin` — задание началось: следующую перерисовку можно просить.
pub fn present(size: (i32, i32), place: (f32, f32, f32), phone: (i32, i32), begin: fn(), done: fn(String)) -> bool {
    post(move |g| {
        begin(); let t = Instant::now(); if !compose(g, size, place, phone) { return }
        if let Some(f) = std::env::var_os("WR_WINSHOT") { let i = g.frame.as_mut().unwrap().0.image_snapshot(); if let Some(d) = i.encode(&mut g.ctx, skia_safe::EncodedImageFormat::PNG, None) { let _ = std::fs::write(&f, d.as_bytes()); } }
        g.screen.show(); if !g.shown { g.shown = true; worked() }
        if let Some(s) = fps::painted(t) { done(s) }
    })
}
/// То же, но в память (`px` — BGRA, строка за строкой): где контекст без окна.
pub fn pixels(size: (i32, i32), place: (f32, f32, f32), phone: (i32, i32), px: &mut [u8]) -> bool {
    run(|g| { let i = ImageInfo::new(size, ColorType::BGRA8888, AlphaType::Premul, None); let ok = compose(g, size, place, phone) && g.frame.as_mut().unwrap().0.read_pixels(&i, px, size.0 as usize * 4, (0, 0)); if ok && !g.shown { g.shown = true; worked() } ok }).unwrap_or(false)
}

#[cfg(windows)]
mod plat {
    use super::*;
    use std::ffi::{c_void, CStr, CString};
    use windows_sys::Win32::{Foundation::HWND, Graphics::{Gdi::{GetDC, HDC}, OpenGL::*}, System::LibraryLoader::{GetProcAddress, LoadLibraryA}};
    pub struct Screen { dc: HDC, reset: Option<unsafe extern "system" fn() -> u32> }
    fn load(n: &CStr) -> *const c_void {
        unsafe {
            let p = wglGetProcAddress(n.as_ptr().cast()).map_or(std::ptr::null(), |f| f as *const c_void);
            // отказ — не только ноль; старые функции лежат в самой opengl32
            if !matches!(p as isize, -1..=3) { return p }
            GetProcAddress(LoadLibraryA(c"opengl32.dll".as_ptr().cast()), n.as_ptr().cast()).map_or(std::ptr::null(), |f| f as *const c_void)
        }
    }
    pub fn open(window: isize) -> Result<(gl::Interface, Screen), String> {
        unsafe {
            let dc = GetDC(window as HWND); if dc.is_null() { return Err("нет DC окна".into()) }
            let p = PIXELFORMATDESCRIPTOR { nSize: size_of::<PIXELFORMATDESCRIPTOR>() as u16, nVersion: 1, dwFlags: PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | PFD_DOUBLEBUFFER, iPixelType: PFD_TYPE_RGBA, cColorBits: 24, cStencilBits: 8, ..std::mem::zeroed() };
            let f = ChoosePixelFormat(dc, &p); if f == 0 || SetPixelFormat(dc, f, &p) == 0 { return Err("нет формата пикселей".into()) }
            let first = wglCreateContext(dc); if first.is_null() || wglMakeCurrent(dc, first) == 0 { return Err(format!("нет контекста: {}", std::io::Error::last_os_error())) }
            // «сообщить о потере»: без этого после сна или обновления драйвера окно молча осталось бы чёрным
            let make = load(c"wglCreateContextAttribsARB");
            if !make.is_null() {
                let make: unsafe extern "system" fn(HDC, HGLRC, *const i32) -> HGLRC = std::mem::transmute(make);
                let c = make(dc, std::ptr::null_mut(), [0x2091, 3, 0x2092, 2, 0x9126, 2, 0x2094, 4, 0x8256, 0x8252, 0].as_ptr());
                if !c.is_null() && wglMakeCurrent(dc, c) != 0 { wglDeleteContext(first); } else { wglMakeCurrent(dc, first); }
            }
            let text = |n| { let p = glGetString(n); if p.is_null() { String::new() } else { CStr::from_ptr(p.cast()).to_string_lossy().into_owned() } };
            let (card, version) = (text(GL_RENDERER), text(GL_VERSION));
            if card.contains("GDI Generic") || version.split('.').next().and_then(|v| v.trim().parse::<u32>().ok()).is_none_or(|v| v < 3) { return Err(format!("OpenGL {version} на «{card}» не годится")) }
            let swap = load(c"wglSwapIntervalEXT"); if !swap.is_null() { std::mem::transmute::<*const c_void, unsafe extern "system" fn(i32) -> i32>(swap)(0); }
            let reset = load(c"glGetGraphicsResetStatus"); let reset = if reset.is_null() { load(c"glGetGraphicsResetStatusARB") } else { reset };
            let i = gl::Interface::new_load_with(|n| CString::new(n).map_or(std::ptr::null(), |n| load(&n))).ok_or("нет функций OpenGL")?;
            eprintln!("видеокарта: {card}, OpenGL {version}");
            Ok((i, Screen { dc, reset: (!reset.is_null()).then(|| std::mem::transmute(reset)) }))
        }
    }
    impl Screen {
        pub fn frame(&self, c: &mut DirectContext, size: (i32, i32)) -> Option<Surface> {
            let t = gpu::backend_render_targets::make_gl(size, 0, 8, gl::FramebufferInfo { fboid: 0, format: 0x8058, ..Default::default() });
            targets::wrap_backend_render_target(c, &t, SurfaceOrigin::BottomLeft, ColorType::RGBA8888, None, None)
        }
        pub fn show(&self) { unsafe { SwapBuffers(self.dc); } }
        pub fn lost(&self) -> bool { self.reset.is_some_and(|f| unsafe { f() } != 0) }
    }
    #[link(name = "gdi32")]
    unsafe extern "system" { fn SwapBuffers(dc: HDC) -> i32; }
}
#[cfg(not(windows))]
mod plat {
    use super::*;
    pub struct Screen;
    #[cfg(target_os = "macos")]
    pub fn open(_: isize) -> Result<(gl::Interface, Screen), String> {
        use std::{ffi::c_void, ptr::null_mut};
        #[link(name = "OpenGL", kind = "framework")]
        unsafe extern "C" { fn CGLChoosePixelFormat(a: *const u32, p: *mut *mut c_void, n: *mut i32) -> i32; fn CGLCreateContext(p: *mut c_void, s: *mut c_void, c: *mut *mut c_void) -> i32; fn CGLSetCurrentContext(c: *mut c_void) -> i32; }
        let (mut p, mut c, mut n) = (null_mut(), null_mut(), 0);
        let ok = unsafe { CGLChoosePixelFormat([73, 99, 0x3200, 8, 24, 0].as_ptr(), &mut p, &mut n) == 0 && CGLCreateContext(p, null_mut(), &mut c) == 0 && CGLSetCurrentContext(c) == 0 };
        if !ok { return Err("нет контекста".into()) } eprintln!("видеокарта: мак, без окна"); Ok((gl::Interface::new_native().ok_or("нет функций OpenGL")?, Screen))
    }
    #[cfg(not(target_os = "macos"))]
    pub fn open(_: isize) -> Result<(gl::Interface, Screen), String> { Err("не сделано".into()) }
    impl Screen {
        pub fn frame(&self, c: &mut DirectContext, size: (i32, i32)) -> Option<Surface> { targets::render_target(c, Budgeted::No, &ImageInfo::new(size, ColorType::RGBA8888, AlphaType::Premul, None), None, SurfaceOrigin::BottomLeft, None, None, None) }
        pub fn show(&self) {}
        pub fn lost(&self) -> bool { false }
    }
}
