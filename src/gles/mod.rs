//! OpenGL ES и EGL для приложений: карты, видео и эффекты рисует настоящая видеокарта.
//!
//! Команды уходят в драйвер как есть — указатели у нас и у приложения одни и те же. Контексты свои, со Skia (`gpu.rs`) не пересекаются.
//! Поверхность EGL — кадровый буфер, который подставляется вместо «нулевого»; `eglSwapBuffers` забирает из него готовую картинку в слой
//! экрана или в `SurfaceTexture`. Настройка «рисует процессор» касается только окна: карты без OpenGL не живут совсем. Драйвера нет — `eglGetDisplay` отвечает «нет экрана».
use crate::{arm::{self, Guest}, class::Method, dex, gfx::Layer, heap::{self, Ref}, joff, natives::{android::os::log, Table, A}, thread::*};
use skia_safe::{images, AlphaType, ColorType, Data, ImageInfo};
use std::{cell::{Cell, RefCell}, collections::HashMap, ffi::{c_void, CStr, CString}, sync::{atomic::{AtomicPtr, Ordering::*}, Arc, Mutex, OnceLock}, time::Duration};

pub type Raw = unsafe fn(*const c_void, &[u64]) -> u64;
macro_rules! ty { (i) => { i32 }; (f) => { f32 }; (p) => { u64 }; (v) => { () }; (b) => { u8 }; }
macro_rules! take { (f $k:ident) => { f32::from_bits(*$k.next().unwrap() as u32) }; (i $k:ident) => { *$k.next().unwrap() as i32 }; (p $k:ident) => { *$k.next().unwrap() }; }
macro_rules! back { (v $e:expr) => { { $e; 0 } }; (i $e:expr) => { $e as u32 as u64 }; ($r:ident $e:expr) => { $e as u64 }; }
macro_rules! f {
    ($n:literal $r:ident $($t:ident)*) => { ($n, concat!(stringify!($r), $(stringify!($t)),*), {
        #[allow(unused_mut, unused_variables)]
        unsafe fn go(p: *const std::ffi::c_void, a: &[u64]) -> u64 { unsafe { let mut k = a.iter(); let f: extern "system" fn($(ty!($t)),*) -> ty!($r) = std::mem::transmute(p); back!($r f($(take!($t k)),*)) } }
        go as Raw
    }) };
}
mod table;
use table::ALL;

// ---- состояние ----
struct Config { id: i32, rgba: [i32; 4], depth: i32, stencil: i32 }
const CONFIGS: [Config; 6] = [
    Config { id: 1, rgba: [8, 8, 8, 8], depth: 24, stencil: 8 }, Config { id: 2, rgba: [8, 8, 8, 0], depth: 24, stencil: 8 }, Config { id: 3, rgba: [8, 8, 8, 8], depth: 0, stencil: 0 },
    Config { id: 4, rgba: [8, 8, 8, 0], depth: 0, stencil: 0 }, Config { id: 5, rgba: [5, 6, 5, 0], depth: 24, stencil: 8 }, Config { id: 6, rgba: [5, 6, 5, 0], depth: 0, stencil: 0 },
];
pub struct Ctx { h: plat::Handle, version: i32, config: i32, fresh: Mutex<bool> }
pub struct Surf { layer: Option<Arc<Layer>>, size: Mutex<(i32, i32)>, config: i32 }
/// Что привязано к потоку: контекст, поверхность и буферы, в которые она рисует: (кадровый буфер, цвет, глубина, размер).
struct Now { ctx: Arc<Ctx>, surf: Option<Arc<Surf>>, fbo: u32, color: u32, depth: u32, size: (i32, i32) }
thread_local!(static NOW: RefCell<Option<Now>> = const { RefCell::new(None) }; static FBO: Cell<u32> = const { Cell::new(0) }; static ERR: Cell<u64> = const { Cell::new(0x3000) }; static STEP: Cell<i32> = const { Cell::new(1) });
/// Живые ручки, отданные приложению: по чужому или старому числу ходить нельзя.
static CTXS: Mutex<Vec<Arc<Ctx>>> = Mutex::new(vec![]);
static SURFS: Mutex<Vec<Arc<Surf>>> = Mutex::new(vec![]);
fn ctx(h: u64) -> Option<Arc<Ctx>> { CTXS.lock().unwrap().iter().find(|c| Arc::as_ptr(c) as u64 == h).cloned() }
fn surf(h: u64) -> Option<Arc<Surf>> { SURFS.lock().unwrap().iter().find(|c| Arc::as_ptr(c) as u64 == h).cloned() }

fn index() -> &'static HashMap<&'static str, usize> { static I: OnceLock<HashMap<&'static str, usize>> = OnceLock::new(); I.get_or_init(|| ALL.iter().enumerate().map(|(i, x)| (x.0, i)).collect()) }
fn host(i: usize) -> *const c_void {
    static P: [AtomicPtr<c_void>; 600] = [const { AtomicPtr::new(std::ptr::null_mut()) }; 600];
    let p = P[i].load(Relaxed); if !p.is_null() { return if p as usize == 1 { std::ptr::null() } else { p } }
    let n = ALL[i].0; let mut q = plat::load(&CString::new(n).unwrap());
    // расширение драйвер мог принять в основной набор: тогда имя без хвоста
    if q.is_null() { for s in ["OES", "EXT", "ANGLE", "KHR"] { if let Some(b) = n.strip_suffix(s) { q = plat::load(&CString::new(b).unwrap()) } } }
    if q.is_null() { log(5, "droid", &format!("видеокарта не знает {n}")) }
    P[i].store(if q.is_null() { 1 as *mut c_void } else { q as *mut c_void }, Relaxed); q
}
/// Вызвать функцию драйвера.
fn gl(n: &str, a: &[u64]) -> u64 { let i = index()[n]; let p = host(i); if p.is_null() { 0 } else { unsafe { ALL[i].2(p, a) } } }
fn get(p: u32) -> i32 { let mut v = [0i32; 16]; gl("glGetIntegerv", &[p as u64, v.as_mut_ptr() as u64]); v[0] }

/// Шейдер телефона — на языке настольного OpenGL (профиля ES у драйвера нет). Первая строка остаётся первой: номера строк в ошибках те же.
fn desktop(s: &str, pixel: bool) -> String {
    let v = s.trim_start().strip_prefix("#version").map(|r| r.split_once('\n').unwrap_or((r, ""))); let (new, body) = match v { Some((n, b)) => (n.contains("300") || n.contains("31"), b), None => (false, s) };
    let head = if new { "" } else if pixel { "#define varying in\n#define texture2D texture\n#define textureCube texture\n#define texture2DProj textureProj\n#define gl_FragColor droid_color\nout vec4 droid_color;\n" } else { "#define attribute in\n#define varying out\n#define texture2D texture\n" };
    let body: String = body.lines().filter(|l| !(l.trim_start().starts_with("#extension") && l.contains("GL_OES_"))).map(|l| format!("{l}\n")).collect(); format!("#version 410\n{head}#line 1\n{body}")
}
/// Команда приложения.
fn command(i: usize, a: &mut [u64]) -> u64 {
    let own = FBO.get(); if NOW.with_borrow(|n| n.is_none()) { return 0 }
    let n = ALL[i].0; let at = |p: u64, k: u64| (p + k * 4) as *mut u32;
    match n {
        "glBindFramebuffer" if a[1] as u32 == 0 => a[1] = own as u64,
        "glInvalidateFramebuffer" | "glInvalidateSubFramebuffer" | "glDiscardFramebufferEXT" => return 0, // подсказка драйверу; имена вложений у «нулевого» буфера другие
        "glDrawBuffers" | "glDrawBuffersEXT" => { let v: Vec<u32> = (0..a[0]).map(|k| unsafe { *at(a[1], k) }).map(|b| if b == 0x405 { 0x8ce0 } else { b }).collect(); a[1] = v.as_ptr() as u64; return unsafe { ALL[i].2(host(i), a) } }
        "glShaderSource" if !plat::es() => {
            let mut k = 0i32; gl("glGetShaderiv", &[a[0], 0x8b4f, &mut k as *mut i32 as u64]); let mut t = String::new();
            for j in 0..a[1] { unsafe { let p = *((a[2] + j * 8) as *const *const u8); let z = if a[3] == 0 { -1 } else { *at(a[3], j) as i32 }; let b = if z < 0 { CStr::from_ptr(p.cast()).to_bytes() } else { std::slice::from_raw_parts(p, z as usize) }; t += &String::from_utf8_lossy(b); } }
            let c = CString::new(desktop(&t, k == 0x8b30).replace('\0', "")).unwrap(); let q = [c.as_ptr()]; return unsafe { ALL[i].2(host(i), &[a[0], 1, q.as_ptr() as u64, 0]) }
        }
        "glReadBuffer" if a[0] as u32 == 0x405 => a[0] = 0x8ce0,
        "glGetFramebufferAttachmentParameteriv" => a[1] = match a[1] as u32 { 0x405 => 0x8ce0, 0x1801 => 0x8d00, 0x1802 => 0x8d20, x => x } as u64,
        "glGetString" => match a[0] as u32 {
            0x1f02 if !plat::es() => return c"OpenGL ES 3.0".as_ptr() as u64, 0x8b8c if !plat::es() => return c"OpenGL ES GLSL ES 3.00".as_ptr() as u64, _ => {}
        },
        _ => {}
    }
    let p = host(i); if p.is_null() { return 0 } let r = unsafe { ALL[i].2(p, a) };
    if n == "glGetIntegerv" && own != 0 && matches!(a[0] as u32, 0x8ca6 | 0x8caa) { unsafe { let v = at(a[1], 0); if *v == own { *v = 0 } } }
    r
}

/// Буферы поверхности под нужный размер. Звать, когда контекст уже привязан.
fn buffers(n: &mut Now) {
    let Some(s) = &n.surf else { return }; let size = match &s.layer { Some(l) => { let f = l.s.lock().unwrap(); (f.w.max(1), f.h.max(1)) } None => *s.size.lock().unwrap() }; *s.size.lock().unwrap() = size;
    if n.fbo != 0 && n.size == size { return } n.size = size; let old = get(0x8ca7);
    let make = |f: &str| { let mut v = 0u32; gl(f, &[1, &mut v as *mut u32 as u64]); v as u64 }; let (w, h) = (size.0 as u64, size.1 as u64);
    if n.fbo == 0 { n.fbo = make("glGenFramebuffers") as u32; n.color = make("glGenRenderbuffers") as u32; n.depth = make("glGenRenderbuffers") as u32; FBO.set(n.fbo); }
    let bound = (get(0x8ca6), get(0x8caa)); gl("glBindFramebuffer", &[0x8d40, n.fbo as u64]);
    gl("glBindRenderbuffer", &[0x8d41, n.color as u64]); gl("glRenderbufferStorage", &[0x8d41, 0x8058, w, h]); gl("glFramebufferRenderbuffer", &[0x8d40, 0x8ce0, 0x8d41, n.color as u64]);
    if CONFIGS[s.config as usize - 1].depth > 0 { gl("glBindRenderbuffer", &[0x8d41, n.depth as u64]); gl("glRenderbufferStorage", &[0x8d41, 0x88f0, w, h]); for k in [0x8d00, 0x8d20] { gl("glFramebufferRenderbuffer", &[0x8d40, k, 0x8d41, n.depth as u64]); } }
    let back = |b: i32| if b == 0 { n.fbo } else { b as u32 } as u64; gl("glBindFramebuffer", &[0x8ca9, back(bound.0)]); gl("glBindFramebuffer", &[0x8ca8, back(bound.1)]); gl("glBindRenderbuffer", &[0x8d41, old as u64]);
}
/// Отвязать контекст от потока.
fn leave() {
    if let Some(n) = NOW.take() {
        if n.fbo != 0 { gl("glDeleteFramebuffers", &[1, &n.fbo as *const u32 as u64]); let v = [n.color, n.depth]; gl("glDeleteRenderbuffers", &[2, v.as_ptr() as u64]); }
        gl("glFlush", &[]); plat::current(None); FBO.set(0);
    }
}
fn bind(c: Arc<Ctx>, s: Option<Arc<Surf>>) -> bool {
    if NOW.with_borrow(|n| n.as_ref().is_some_and(|n| Arc::ptr_eq(&n.ctx, &c) && match (&n.surf, &s) { (None, None) => true, (Some(a), Some(b)) => Arc::ptr_eq(a, b), _ => false })) { return true }
    leave(); if !plat::current(Some(&c.h)) { return false }
    let first = std::mem::take(&mut *c.fresh.lock().unwrap()); if first { plat::prepare(); }
    let mut n = Now { ctx: c, surf: s, fbo: 0, color: 0, depth: 0, size: (0, 0) }; buffers(&mut n);
    if first && n.fbo != 0 { let (w, h) = (n.size.0 as u64, n.size.1 as u64); gl("glViewport", &[0, 0, w, h]); gl("glScissor", &[0, 0, w, h]); }
    NOW.set(Some(n)); true
}
/// Готовый кадр — на экран.
fn swap() -> bool {
    let shot = NOW.with_borrow_mut(|n| {
        let n = n.as_mut()?; let s = n.surf.clone()?; let l = s.layer.clone()?; let (w, h) = n.size;
        const PACK: [u32; 4] = [0xd05, 0xd02, 0xd03, 0xd04]; let (keep, buf, read) = (PACK.map(get), get(0x88ed), get(0x8caa)); let row = w as usize * 4; let mut v = vec![0u8; row * h as usize];
        gl("glBindFramebuffer", &[0x8ca8, n.fbo as u64]); if buf != 0 { gl("glBindBuffer", &[0x88eb, 0]); } for (p, x) in PACK.iter().zip([4u64, 0, 0, 0]) { gl("glPixelStorei", &[*p as u64, x]); }
        gl("glReadPixels", &[0, 0, w as u64, h as u64, 0x1908, 0x1401, v.as_mut_ptr() as u64]);
        for (p, x) in PACK.iter().zip(keep) { gl("glPixelStorei", &[*p as u64, x as u64]); } if buf != 0 { gl("glBindBuffer", &[0x88eb, buf as u64]); } if read as u32 != n.fbo { gl("glBindFramebuffer", &[0x8ca8, read as u64]); }
        // OpenGL считает строки снизу
        let mut up = vec![0u8; v.len()]; for (a, b) in up.chunks_exact_mut(row).zip(v.chunks_exact(row).rev()) { a.copy_from_slice(b) }
        let alpha = if CONFIGS[s.config as usize - 1].rgba[3] == 0 { AlphaType::Opaque } else { AlphaType::Premul };
        let i = images::raster_from_data(&ImageInfo::new((w, h), ColorType::RGBA8888, alpha, None), Data::new_copy(&up), row)?; buffers(n); Some((l, i))
    });
    let Some((l, i)) = shot else { return NOW.with_borrow(|n| n.as_ref().is_some_and(|n| n.surf.is_some())) }; l.show(i);
    // темп задаёт экран
    if STEP.get() > 0 { let (now, tick) = (crate::natives::android::os::now_nanos() as u64, crate::fps::tick().max(8_000_000)); std::thread::sleep(Duration::from_nanos(tick - now % tick)); }
    true
}

// ---- EGL ----
fn attrs(p: u64) -> Vec<(i32, i32)> { let mut v = vec![]; if p != 0 { let mut p = p as *const i32; unsafe { while *p != 0x3038 { v.push((*p, *p.add(1))); p = p.add(2); } } } v }
fn attr(c: &Config, a: i32) -> Option<i32> {
    let [r, g, b, al] = c.rgba;
    Some(match a {
        0x3020 => r + g + b + al, 0x3021 => al, 0x3022 => b, 0x3023 => g, 0x3024 => r, 0x3025 => c.depth, 0x3026 => c.stencil, 0x3027 | 0x3034 => 0x3038, 0x3028 => c.id, 0x302a | 0x302c => 8192, 0x302b => 8192 * 8192, 0x302d | 0x3142 | 0x3101 | 0x303c => 1,
        0x302e => if r == 5 { 4 } else if al == 0 { 2 } else { 1 }, 0x303f => 0x308e, 0x3033 => 0x405, 0x3040 | 0x3042 => 0x44, 0x3029 | 0x302f | 0x3031 | 0x3032 | 0x3035..=0x303b | 0x303d | 0x303e => 0, _ => return None,
    })
}
fn choose(want: &[(i32, i32)]) -> Vec<i32> {
    CONFIGS.iter().filter(|c| want.iter().all(|&(a, v)| {
        if v == -1 { return true } let Some(x) = attr(c, a) else { return true };
        match a { 0x3020..=0x3026 | 0x3031 | 0x3032 | 0x303d | 0x303e | 0x302a..=0x302c => x >= v, 0x3033 | 0x3040 | 0x3042 => x & v == v, 0x3039 | 0x303a | 0x303b | 0x303c => true, _ => x == v }
    })).map(|c| c.id).collect()
}
fn err(e: u64) -> u64 { ERR.set(e); 0 }
fn put(p: u64, v: i32) { if p != 0 { unsafe { *(p as *mut i32) = v } } }
fn cfg(h: u64) -> Option<&'static Config> { CONFIGS.get((h as usize).wrapping_sub(1)) }
/// `a` — аргументы как в C; окно — указатель на `Layer`. Ответ — значение C.
fn egl(n: &str, a: &[u64; 8]) -> u64 {
    if n == "eglGetError" { return ERR.replace(0x3000) }
    if !matches!(n, "eglGetDisplay" | "eglGetCurrentContext" | "eglGetCurrentSurface" | "eglGetCurrentDisplay" | "eglQueryString" | "eglBindAPI" | "eglQueryAPI" | "eglReleaseThread" | "eglWaitGL" | "eglWaitClient" | "eglWaitNative") && a[0] != 1 { return err(0x3008) }
    let list = |v: Vec<i32>, out: u64, size: u64, num: u64| { let k = if out == 0 { v.len() } else { v.len().min(size as i32 as usize) }; if out != 0 { for (i, c) in v[..k].iter().enumerate() { unsafe { *((out + i as u64 * 8) as *mut u64) = *c as u64 } } } put(num, k as i32); 1 };
    match n {
        "eglGetDisplay" => plat::ready() as u64, "eglInitialize" => { put(a[1], 1); put(a[2], 4); 1 } "eglTerminate" | "eglBindAPI" => 1, "eglQueryAPI" => 0x30a0, "eglWaitGL" | "eglWaitClient" | "eglWaitNative" => { if FBO.get() != 0 { gl("glFinish", &[]); } 1 }
        "eglQueryString" => match a[1] as i32 { 0x3053 => c"Android", 0x3054 => c"1.4 Android META-EGL", 0x3055 => c"EGL_KHR_get_all_proc_addresses EGL_KHR_create_context EGL_KHR_surfaceless_context EGL_ANDROID_presentation_time EGL_ANDROID_recordable", 0x308d => c"OpenGL_ES", _ => return err(0x300c) }.as_ptr() as u64,
        "eglChooseConfig" => list(choose(&attrs(a[1])), a[2], a[3], a[4]), "eglGetConfigs" => list(CONFIGS.iter().map(|c| c.id).collect(), a[1], a[2], a[3]),
        "eglGetConfigAttrib" => { let Some(c) = cfg(a[1]) else { return err(0x3005) }; let Some(v) = attr(c, a[2] as i32) else { return err(0x3004) }; put(a[3], v); 1 }
        "eglCreateContext" => {
            let at = attrs(a[3]); let v = at.iter().find(|x| x.0 == 0x3098).map_or(1, |x| x.1); let minor = at.iter().find(|x| x.0 == 0x30fb).map_or(0, |x| x.1);
            if v > 3 || v == 3 && minor > 1 { return err(0x3005) } let share = if a[2] == 0 { None } else { let Some(c) = ctx(a[2]) else { return err(0x3006) }; Some(c) };
            // драйвер не даёт делиться, пока общий контекст занят этим же потоком
            let Some(h) = plat::create(v, share.as_ref().map(|c| &c.h)) else { return err(0x3003) }; let c = Arc::new(Ctx { h, version: v, config: a[1] as i32, fresh: Mutex::new(true) }); let r = Arc::as_ptr(&c) as u64; CTXS.lock().unwrap().push(c); r
        }
        "eglDestroyContext" => { let mut g = CTXS.lock().unwrap(); let k = g.len(); g.retain(|c| Arc::as_ptr(c) as u64 != a[1]); if g.len() == k { return err(0x3006) } 1 }
        "eglCreateWindowSurface" | "eglCreatePbufferSurface" => {
            let Some(c) = cfg(a[1]) else { return err(0x3005) }; let win = n == "eglCreateWindowSurface"; if win && a[2] == 0 { return err(0x300b) }
            let layer = win.then(|| unsafe { let p = a[2] as *const Layer; Arc::increment_strong_count(p); Arc::from_raw(p) }); let at = attrs(if win { a[3] } else { a[2] }); let z = |k| at.iter().find(|x| x.0 == k).map_or(1, |x| x.1.clamp(1, 8192));
            let s = Arc::new(Surf { size: Mutex::new(layer.as_ref().map_or((z(0x3057), z(0x3056)), |l| { let f = l.s.lock().unwrap(); (f.w, f.h) })), layer, config: c.id }); let r = Arc::as_ptr(&s) as u64; SURFS.lock().unwrap().push(s); r
        }
        "eglDestroySurface" => { let mut g = SURFS.lock().unwrap(); let k = g.len(); g.retain(|c| Arc::as_ptr(c) as u64 != a[1]); if g.len() == k { return err(0x300d) } 1 }
        "eglQuerySurface" => { let Some(s) = surf(a[1]) else { return err(0x300d) }; let z = match &s.layer { Some(l) => { let f = l.s.lock().unwrap(); (f.w, f.h) } None => *s.size.lock().unwrap() }; put(a[3], match a[2] as i32 { 0x3057 => z.0, 0x3056 => z.1, 0x3028 => s.config, 0x3086 => 0x3084, 0x3093 => 0x3095, _ => 0 }); 1 }
        "eglQueryContext" => { let Some(c) = ctx(a[1]) else { return err(0x3006) }; put(a[3], match a[2] as i32 { 0x3098 => c.version, 0x3028 => c.config, 0x3097 => 0x30a0, 0x3086 => 0x3084, _ => 0 }); 1 }
        "eglMakeCurrent" => {
            if a[3] == 0 { leave(); return 1 } let Some(c) = ctx(a[3]) else { return err(0x3006) }; let s = if a[1] == 0 { None } else { let Some(s) = surf(a[1]) else { return err(0x300d) }; Some(s) };
            if bind(c, s) { 1 } else { err(0x3002) }
        }
        "eglReleaseThread" => { leave(); 1 } "eglGetCurrentContext" => NOW.with_borrow(|n| n.as_ref().map_or(0, |n| Arc::as_ptr(&n.ctx) as u64)), "eglGetCurrentSurface" => NOW.with_borrow(|n| n.as_ref().and_then(|n| n.surf.as_ref()).map_or(0, |s| Arc::as_ptr(s) as u64)),
        "eglGetCurrentDisplay" => NOW.with_borrow(|n| n.is_some()) as u64, "eglSwapInterval" => { STEP.set(a[1] as i32); 1 } "eglSurfaceAttrib" | "eglPresentationTimeANDROID" => 1,
        "eglSwapBuffers" => { if surf(a[1]).is_none() { return err(0x300d) } if swap() { 1 } else { err(0x300d) } }
        _ => { log(5, "droid", &format!("EGL: {n} — не сделано")); err(0x3004) }
    }
}

// ---- вызовы из нативного кода ----
pub const EGL: &str = "eglBindAPI eglChooseConfig eglClientWaitSyncKHR eglCreateContext eglCreatePbufferSurface eglCreateWindowSurface eglDestroyContext eglDestroySurface eglGetConfigAttrib eglGetConfigs eglGetCurrentContext eglGetCurrentDisplay eglGetCurrentSurface eglGetDisplay eglGetError eglGetProcAddress eglInitialize eglMakeCurrent eglQueryAPI eglQueryContext eglQueryString eglQuerySurface eglReleaseThread eglSurfaceAttrib eglSwapBuffers eglSwapInterval eglTerminate eglWaitGL eglWaitClient eglWaitNative eglPresentationTimeANDROID";
pub fn names() -> impl Iterator<Item = &'static str> { ALL.iter().map(|x| x.0) }
pub fn guest_egl(g: &mut Guest) {
    let n = g.called_name(); let a: [u64; 8] = g.cpu.x[..8].try_into().unwrap();
    g.cpu.x[0] = if n == "eglGetProcAddress" { let s = unsafe { arm::sys::cstr(a[0]) }; if !index().contains_key(s.as_str()) && !EGL.split(' ').any(|e| e == s) { 0 } else { arm::system_symbol(if s.starts_with("egl") { "libEGL.so" } else { "libGLESv3.so" }, &s) } } else { egl(n, &a) };
}
pub fn guest_gl(g: &mut Guest) {
    let i = index()[g.called_name()]; let sig = &ALL[i].1.as_bytes()[1..]; let mut a = [0u64; 20]; let (mut x, mut v, mut s) = (0, 0, 0);
    for (k, c) in sig.iter().enumerate() {
        let r = if *c == b'f' { &mut v } else { &mut x };
        a[k] = if *r < 8 { *r += 1; if *c == b'f' { g.cpu.v[v - 1] as u64 } else { g.cpu.x[x - 1] } } else { s += 1; unsafe { *((g.cpu.x[31] + (s - 1) * 8) as *const u64) } };
    }
    g.cpu.x[0] = command(i, &mut a[..sig.len()]);
}

// ---- вызовы из Java ----
fn buffer(t: &mut Thread, o: Ref) -> R<u64> {
    if o == 0 { return Ok(0) }
    let (at, pos, sh): (i64, i32, i32) = (heap::get(o, joff!(t, "Ljava/nio/Buffer;", "address", "J")), heap::get(o, joff!(t, "Ljava/nio/Buffer;", "position", "I")), heap::get(o, joff!(t, "Ljava/nio/Buffer;", "_elementSizeShift", "I")));
    if at != 0 { return Ok(at as u64 + ((pos as u64) << sh)) }
    macro_rules! hb { ($c:literal, $a:literal) => { (heap::get::<Ref>(o, joff!(t, $c, "hb", $a)), heap::get::<i32>(o, joff!(t, $c, "offset", "I"))) }; }
    let mut c = Some(crate::class::class_of(o)); let mut r = (0, 0);
    while let Some(k) = c { r = match k.desc { b"Ljava/nio/ByteBuffer;" => hb!("Ljava/nio/ByteBuffer;", "[B"), b"Ljava/nio/FloatBuffer;" => hb!("Ljava/nio/FloatBuffer;", "[F"), b"Ljava/nio/IntBuffer;" => hb!("Ljava/nio/IntBuffer;", "[I"), b"Ljava/nio/ShortBuffer;" => hb!("Ljava/nio/ShortBuffer;", "[S"), _ => { c = k.sup; continue } }; break }
    if r.0 == 0 { return Ok(0) } Ok(heap::base() as u64 + r.0 as u64 + ARRAY_DATA as u64 + (((r.1 + pos) as u64) << sh))
}
/// Методы `GLES20`, `GLES30`, `GLES31` и старого `GL10`: имена те же, что в C.
pub fn java(t: &mut Thread, m: &'static Method, a: A) -> Option<R<u64>> {
    if !m.class().desc.starts_with(b"Landroid/opengl/GLES") && m.class().desc != b"Lcom/google/android/gles_jni/GLImpl;" { return None }
    let name = m.name_str(); let name = name.as_str(); let Some(&i) = index().get(name.strip_suffix("Bounds").unwrap_or(name)) else { return Some(Ok(0)) };
    let sig = crate::class::sym_name(m.sig); let (mut k, mut v, mut keep, mut arr) = (!m.is_static() as usize, [0u64; 24], vec![], None); let mut n = 0; let mut p = 1;
    while sig[p] != b')' {
        let s = p; while sig[p] == b'[' { p += 1 } p = if sig[p] == b'L' { p + sig[p..].iter().position(|&c| c == b';').unwrap() + 1 } else { p + 1 }; let d = &sig[s..p];
        match d {
            b"J" | b"D" => { v[n] = a.j(k) as u64; k += 1; n += 1 }
            b"Ljava/lang/String;" => { let c = CString::new(if a.r(k) == 0 { String::new() } else { text(a.r(k)) }.replace('\0', "")).unwrap(); v[n] = c.as_ptr() as u64; keep.push(c); n += 1 }
            b"[Ljava/lang/String;" => { let c: Vec<CString> = array::<Ref>(a.r(k)).iter().map(|&r| CString::new(text(r).replace('\0', "")).unwrap()).collect(); arr = Some(c.iter().map(|c| c.as_ptr() as u64).collect::<Vec<_>>()); keep.extend(c); v[n] = arr.as_ref().unwrap().as_ptr() as u64; n += 1 }
            _ if d[0] == b'[' => { // массив и начало в нём
                let (o, at) = (a.r(k), a.i(k + 1)); let sh = match d[1] { b'B' | b'Z' => 0, b'S' | b'C' => 1, b'J' | b'D' => 3, _ => 2 };
                if o != 0 { if at < 0 || at > array_len(o) as i32 { return Some(Err(t.throw("Ljava/lang/IllegalArgumentException;", "offset out of bounds"))) } v[n] = heap::base() as u64 + o as u64 + ARRAY_DATA as u64 + ((at as u64) << sh); }
                k += 1; if sig[p] == b'I' { p += 1 } n += 1
            }
            _ if d[0] == b'L' => { v[n] = match buffer(t, a.r(k)) { Ok(p) => p, Err(e) => return Some(Err(e)) }; n += 1 }
            _ => { v[n] = a.r(k) as u64; n += 1 }
        }
        k += 1;
    }
    let ret = &sig[p + 1..]; let c = ALL[i].1.len() - 1; let int = |v: &mut i32| v as *mut i32 as u64;
    Some(Ok(match (name, ret) {
        ("glShaderSource", _) => { let (s, z) = ([v[1]], [-1i32]); command(i, &mut [v[0], 1, s.as_ptr() as u64, z.as_ptr() as u64]) }
        ("glGetProgramInfoLog" | "glGetShaderInfoLog" | "glGetShaderSource", b"Ljava/lang/String;") => { let mut b = vec![0u8; 32768]; let mut l = 0; command(i, &mut [v[0], b.len() as u64, int(&mut l), b.as_mut_ptr() as u64]); let s = String::from_utf8_lossy(&b[..l.clamp(0, 32768) as usize]).into_owned(); return Some(t.string(&s).map(|r| r as u64)) }
        ("glGetActiveAttrib" | "glGetActiveUniform" | "glGetTransformFeedbackVarying", b"Ljava/lang/String;") => { let mut b = [0u8; 1024]; let mut l = 0; command(i, &mut [v[0], v[1], 1024, int(&mut l), v[2], v[3], b.as_mut_ptr() as u64]); let s = String::from_utf8_lossy(&b[..l.clamp(0, 1024) as usize]).into_owned(); return Some(t.string(&s).map(|r| r as u64)) }
        ("glGetActiveUniformBlockName", b"Ljava/lang/String;") => { let mut b = [0u8; 1024]; let mut l = 0; command(i, &mut [v[0], v[1], 1024, int(&mut l), b.as_mut_ptr() as u64]); let s = String::from_utf8_lossy(&b[..l.clamp(0, 1024) as usize]).into_owned(); return Some(t.string(&s).map(|r| r as u64)) }
        ("glGetUniformIndices", _) => { let l = arr.as_ref().map_or(0, |x| x.len()) as u64; command(i, &mut [v[0], l, v[1], v[2]]) } ("glTransformFeedbackVaryings", _) => { let l = arr.as_ref().map_or(0, |x| x.len()) as u64; command(i, &mut [v[0], l, v[1], v[2]]) }
        (_, b"Ljava/lang/String;") => { let r = command(i, &mut v[..c]); if r == 0 { return Some(Ok(0)) } let s = unsafe { CStr::from_ptr(r as _) }.to_string_lossy().into_owned(); return Some(t.string(&s).map(|r| r as u64)) }
        ("glMapBufferRange", _) => { let r = command(i, &mut v[..c]); if r == 0 { return Some(Ok(0)) } return Some(crate::arm::jni::direct(t, r, v[2]).map(|r| r as u64)) }
        ("glCompileShader" | "glLinkProgram" | "glFinish" | "glReadPixels" | "glClientWaitSync", _) => t.safe(|| command(i, &mut v[..c])),
        _ => { let r = command(i, &mut v[..c]); if ret == b"Z" { (r != 0) as u64 } else { r } }
    }))
}

fn slice(a: A, i: usize) -> u64 { if a.r(i) == 0 { 0 } else { heap::base() as u64 + a.r(i) as u64 + ARRAY_DATA as u64 } }
fn j(a: A, i: usize) -> u64 { a.j(i) as u64 }
/// То, на чём держатся `droid.android.opengl.EGL14` и `EGLImpl`.
pub static JAVA: Table = &[
    ("Ldroid/Gl;->egl(Ljava/lang/String;JJJJ[I[I)J", |t, a| { let n = text(a.r(0)); let v = [j(a, 1), j(a, 3), j(a, 5), j(a, 7)]; let (p, q) = (slice(a, 9), slice(a, 10)); Ok(t.safe(|| match n.as_str() {
        "eglInitialize" => egl(&n, &[v[0], p, if p == 0 { 0 } else { p + 4 }, 0, 0, 0, 0, 0]), "eglGetConfigAttrib" | "eglQuerySurface" | "eglQueryContext" => egl(&n, &[v[0], v[1], v[2], p, 0, 0, 0, 0]),
        "eglCreateContext" => egl(&n, &[v[0], v[1], v[2], p, 0, 0, 0, 0]), "eglCreatePbufferSurface" => egl(&n, &[v[0], v[1], p, 0, 0, 0, 0, 0]), "eglCreateWindowSurface" => egl(&n, &[v[0], v[1], v[2], p, 0, 0, 0, 0]),
        "eglChooseConfig" | "eglGetConfigs" => { // номера настроек → в `q`, число — в ответе; −1 — ошибка
            let mut c = [0u64; 16]; let mut k = 0i32; let (o, z) = (if q == 0 { 0 } else { c.as_mut_ptr() as u64 }, if q == 0 { 0 } else { v[1].min(16) }); let at = &mut k as *mut i32 as u64;
            let ok = if n == "eglChooseConfig" { egl(&n, &[v[0], p, o, z, at, 0, 0, 0]) } else { egl(&n, &[v[0], o, z, at, 0, 0, 0, 0]) }; if ok == 0 { return !0 }
            if q != 0 { for i in 0..k as usize { put(q + i as u64 * 4, c[i] as i32) } } k as u64
        }
        _ => egl(&n, &[v[0], v[1], v[2], v[3], 0, 0, 0, 0]),
    })) }),
    ("Ldroid/Gl;->layer(Landroid/view/Surface;)J", |t, a| Ok(heap::get::<i64>(a.r(0), joff!(t, "Landroid/view/Surface;", "mNativeObject", "J")) as u64)),
    ("Ldroid/Gl;->text(I)Ljava/lang/String;", |t, a| { let r = egl("eglQueryString", &[1, a.i(0) as u64, 0, 0, 0, 0, 0, 0]); if r == 0 { return Ok(0) } let s = unsafe { CStr::from_ptr(r as _) }.to_string_lossy().into_owned(); Ok(t.string(&s)? as u64) }),
    ("Landroid/opengl/GLUtils;->native_getInternalFormat(Landroid/graphics/Bitmap;)I", |t, a| Ok(bitmap(t, a.r(0)).map_or(0, |b| b.0 as u64))), ("Landroid/opengl/GLUtils;->native_getType(Landroid/graphics/Bitmap;)I", |t, a| Ok(bitmap(t, a.r(0)).map_or(0, |b| b.1 as u64))),
    ("Landroid/opengl/GLUtils;->native_texImage2D(IIILandroid/graphics/Bitmap;II)I", |t, a| {
        let Some((f, ty, w, h, px, row, bpp)) = bitmap(t, a.r(3)) else { return Ok(-1i32 as u32 as u64) }; let ty = if a.i(4) < 0 { ty as u64 } else { a.i(4) as u32 as u64 }; let inner = if a.i(2) < 0 { f as u64 } else { a.i(2) as u64 };
        upload(row / bpp, || gl("glTexImage2D", &[a.i(0) as u64, a.i(1) as u64, inner, w as u64, h as u64, a.i(5) as u64, f as u64, ty, px])); Ok(0)
    }),
    ("Landroid/opengl/GLUtils;->native_texSubImage2D(IIIILandroid/graphics/Bitmap;II)I", |t, a| {
        let Some((f, ty, w, h, px, row, bpp)) = bitmap(t, a.r(4)) else { return Ok(-1i32 as u32 as u64) }; let (f, ty) = (if a.i(5) < 0 { f as u64 } else { a.i(5) as u32 as u64 }, if a.i(6) < 0 { ty as u64 } else { a.i(6) as u32 as u64 });
        upload(row / bpp, || gl("glTexSubImage2D", &[a.i(0) as u64, a.i(1) as u64, a.i(2) as u64, a.i(3) as u64, w as u64, h as u64, f, ty, px])); Ok(0)
    }),
];
/// (формат, тип, ширина, высота, точки, байт в строке, байт на точку)
fn bitmap(t: &mut Thread, r: Ref) -> Option<(i32, i32, i32, i32, u64, usize, usize)> {
    if r == 0 { return None } let b = crate::natives::android::bitmap::of(t, r)?; if b.recycled { return None }
    let (f, ty, n) = match b.config { 1 => (0x1906, 0x1401, 1), 3 => (0x1907, 0x8363, 2), 4 => (0x1908, 0x8033, 2), 6 => (0x1908, 0x140b, 8), _ => (0x1908, 0x1401, 4) }; let (w, h, row) = (b.info.width(), b.info.height(), b.row); Some((f, ty, w, h, b.pixels().as_ptr() as u64, row, n))
}
fn upload(row: usize, f: impl FnOnce() -> u64) { if FBO.get() == 0 && NOW.with_borrow(|n| n.is_none()) { return } let k = (get(0xcf5), get(0xcf2)); gl("glPixelStorei", &[0xcf5, 1]); gl("glPixelStorei", &[0xcf2, row as u64]); f(); gl("glPixelStorei", &[0xcf5, k.0 as u64]); gl("glPixelStorei", &[0xcf2, k.1 as u64]); }
const _: () = assert!(ALL.len() <= 600 && dex::NO_INDEX != 0);

#[cfg(windows)]
mod plat {
    use super::*;
    use std::sync::atomic::AtomicBool;
    use windows_sys::Win32::{Graphics::{Gdi::{GetDC, HDC}, OpenGL::*}, System::LibraryLoader::*, UI::WindowsAndMessaging::*};
    pub struct Handle(HGLRC);
    unsafe impl Send for Handle {}
    unsafe impl Sync for Handle {}
    impl Drop for Handle { fn drop(&mut self) { unsafe { wglDeleteContext(self.0); } } }
    type Make = unsafe extern "system" fn(HDC, HGLRC, *const i32) -> HGLRC;
    struct Base { dc: usize, make: Option<Make> }
    static ES: AtomicBool = AtomicBool::new(true);
    pub fn es() -> bool { ES.load(Relaxed) }
    /// Невидимое окно на весь срок работы: без него контекст не создать. Живёт в своём потоке — окно умирает вместе с потоком.
    fn base() -> Option<&'static Base> {
        static B: OnceLock<Option<Base>> = OnceLock::new();
        B.get_or_init(|| {
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::Builder::new().name("gles".into()).spawn(move || unsafe {
                let class: Vec<u16> = "STATIC\0".encode_utf16().collect(); let w = CreateWindowExW(0, class.as_ptr(), class.as_ptr(), WS_POPUP, 0, 0, 1, 1, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null()); let dc = GetDC(w);
                let p = PIXELFORMATDESCRIPTOR { nSize: size_of::<PIXELFORMATDESCRIPTOR>() as u16, nVersion: 1, dwFlags: PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | PFD_DOUBLEBUFFER, iPixelType: PFD_TYPE_RGBA, cColorBits: 24, cStencilBits: 8, ..std::mem::zeroed() };
                let f = ChoosePixelFormat(dc, &p); let ok = !dc.is_null() && f != 0 && SetPixelFormat(dc, f, &p) != 0; let c = if ok { wglCreateContext(dc) } else { std::ptr::null_mut() };
                if c.is_null() || wglMakeCurrent(dc, c) == 0 { let _ = tx.send(None); return }
                let m = load(c"wglCreateContextAttribsARB"); let make = (!m.is_null()).then(|| std::mem::transmute::<*const c_void, Make>(m)); wglMakeCurrent(dc, std::ptr::null_mut()); wglDeleteContext(c);
                let _ = tx.send(Some(Base { dc: dc as usize, make })); let mut m = std::mem::zeroed(); while GetMessageW(&mut m, std::ptr::null_mut(), 0, 0) > 0 { DispatchMessageW(&m); }
            }).ok()?; rx.recv().ok().flatten()
        }).as_ref()
    }
    pub fn ready() -> bool { base().is_some() }
    pub fn load(n: &CStr) -> *const c_void {
        unsafe { let p = wglGetProcAddress(n.as_ptr().cast()).map_or(std::ptr::null(), |f| f as *const c_void); if !matches!(p as isize, -1..=3) { return p } GetProcAddress(LoadLibraryA(c"opengl32.dll".as_ptr().cast()), n.as_ptr().cast()).map_or(std::ptr::null(), |f| f as *const c_void) }
    }
    pub fn create(v: i32, share: Option<&Handle>) -> Option<Handle> {
        let b = base()?; let dc = b.dc as HDC; let s = share.map_or(std::ptr::null_mut(), |h| h.0);
        unsafe {
            if let Some(m) = b.make {
                // профиль ES: шейдеры телефона драйвер понимает без переделки
                if es() { let c = m(dc, s, [0x2091, v.max(2), 0x2092, 0, 0x9126, 4, 0].as_ptr()); if !c.is_null() { return Some(Handle(c)) } }
                let c = m(dc, s, [0x2091, 4, 0x2092, 3, 0x9126, 2, 0].as_ptr()); if !c.is_null() { if ES.swap(false, Relaxed) { eprintln!("видеокарта: профиля ES нет, приложениям — OpenGL 4.3"); } return Some(Handle(c)) }
            }
            eprintln!("видеокарта: контекст для приложения не создан: {}", std::io::Error::last_os_error()); None
        }
    }
    pub fn current(h: Option<&Handle>) -> bool { let Some(b) = base() else { return false }; unsafe { wglMakeCurrent(if h.is_some() { b.dc as HDC } else { std::ptr::null_mut() }, h.map_or(std::ptr::null_mut(), |h| h.0)) != 0 } }
    pub fn prepare() {}
}
#[cfg(target_os = "macos")]
mod plat {
    use super::*;
    use std::ptr::null_mut;
    #[link(name = "OpenGL", kind = "framework")]
    unsafe extern "C" { fn CGLChoosePixelFormat(a: *const u32, p: *mut *mut c_void, n: *mut i32) -> i32; fn CGLCreateContext(p: *mut c_void, s: *mut c_void, c: *mut *mut c_void) -> i32; fn CGLSetCurrentContext(c: *mut c_void) -> i32; fn CGLDestroyContext(c: *mut c_void) -> i32; }
    pub struct Handle(*mut c_void);
    unsafe impl Send for Handle {}
    unsafe impl Sync for Handle {}
    impl Drop for Handle { fn drop(&mut self) { unsafe { CGLDestroyContext(self.0); } } }
    pub fn es() -> bool { false }
    pub fn ready() -> bool { true }
    pub fn load(n: &CStr) -> *const c_void { unsafe { libc::dlsym(libc::RTLD_DEFAULT, n.as_ptr()) } }
    pub fn create(_: i32, share: Option<&Handle>) -> Option<Handle> { let (mut p, mut c, mut n) = (null_mut(), null_mut(), 0); let ok = unsafe { CGLChoosePixelFormat([73, 99, 0x4100, 8, 24, 0].as_ptr(), &mut p, &mut n) == 0 && CGLCreateContext(p, share.map_or(null_mut(), |s| s.0), &mut c) == 0 }; ok.then_some(Handle(c)) }
    pub fn current(h: Option<&Handle>) -> bool { unsafe { CGLSetCurrentContext(h.map_or(null_mut(), |h| h.0)) == 0 } }
    pub fn prepare() { let mut v = 0u32; gl("glGenVertexArrays", &[1, &mut v as *mut u32 as u64]); gl("glBindVertexArray", &[v as u64]); }
}
#[cfg(not(any(windows, target_os = "macos")))]
mod plat {
    use super::*;
    pub struct Handle;
    pub fn es() -> bool { true } pub fn ready() -> bool { false } pub fn load(_: &CStr) -> *const c_void { std::ptr::null() } pub fn create(_: i32, _: Option<&Handle>) -> Option<Handle> { None } pub fn current(_: Option<&Handle>) -> bool { false } pub fn prepare() {}
}
