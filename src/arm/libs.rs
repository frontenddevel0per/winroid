//! Системные библиотеки Android для нативного кода: liblog, libandroid, libjnigraphics, libz — у нас.
//! EGL и GL — `gles`. OpenSL пока отвечает «устройства нет»: приложения умеют жить без него.
use super::{add, elf::{library, Lib}, jni::{self, Va}, Guest};
use crate::{gles, natives::android::{os::log, res}, thread};
use miniz_oxide::{deflate::{core::{create_comp_flags_from_zip_params, CompressorOxide}, stream::deflate}, inflate::stream::{inflate, InflateState}, DataFormat, MZFlush};
use std::{collections::HashSet, sync::Mutex};

unsafe fn rd<T: Copy>(a: u64) -> T { unsafe { (a as *const T).read_unaligned() } }
unsafe fn wr<T>(a: u64, v: T) { unsafe { (a as *mut T).write_unaligned(v) } }
fn s(a: u64) -> String { if a == 0 { "(null)".into() } else { unsafe { super::sys::cstr(a) } } }

/// Текст по формату printf: считает vsnprintf из bionic.
fn vformat(g: &mut Guest, fmt: u64, list: u64) -> String {
    let mut b = vec![0u8; 4096]; let f = super::import("vsnprintf"); let n = g.call(f, &[b.as_mut_ptr() as u64, b.len() as u64, fmt, list], &[], &[]).0 as i32;
    b.truncate((n.max(0) as usize).min(4095)); String::from_utf8_lossy(&b).into_owned()
}
fn format(g: &mut Guest, fmt: u64, fixed: usize) -> String {
    let Va::Regs { sp, x, v, .. } = Va::dots(g, fixed) else { unreachable!() };
    let vr: [u128; 8] = v.map(|f| f as u128); // va_list: стек, конец целых, конец дробных, смещения
    let l: [u64; 4] = [sp, unsafe { x.as_ptr().add(8) } as u64, unsafe { vr.as_ptr().add(8) } as u64, (-((8 - fixed as i32) * 8)) as u32 as u64 | ((-128i32) as u32 as u64) << 32];
    vformat(g, fmt, l.as_ptr() as u64)
}

const LOG: &[(&str, super::Host)] = &[
    ("__android_log_write", |g| { let x = g.cpu.x; log(x[0] as i32, &s(x[1]), &s(x[2])); g.cpu.x[0] = 1 }),
    ("__android_log_buf_write", |g| { let x = g.cpu.x; log(x[1] as i32, &s(x[2]), &s(x[3])); g.cpu.x[0] = 1 }),
    ("__android_log_print", |g| { let x = g.cpu.x; let m = format(g, x[2], 3); log(x[0] as i32, &s(x[1]), &m); g.cpu.x[0] = 1 }),
    ("__android_log_vprint", |g| { let x = g.cpu.x; let m = vformat(g, x[2], x[3]); log(x[0] as i32, &s(x[1]), &m); g.cpu.x[0] = 1 }),
    ("__android_log_assert", |g| { let x = g.cpu.x; let m = if x[2] != 0 { format(g, x[2], 3) } else { s(x[0]) }; g.die(&format!("{}: {m}", s(x[1]))) }),
    ("__android_log_is_loggable", |g| g.cpu.x[0] = 1),
];

struct Asset { b: &'static [u8], pos: usize }
unsafe fn asset(g: &Guest) -> &'static mut Asset { unsafe { &mut *(g.cpu.x[0] as *mut Asset) } }
const ANDROID: &[(&str, super::Host)] = &[
    ("AAssetManager_fromJava", |g| { let o = g.cpu.x[1]; let r = jni::with_ref(g, o, |t, r| if r == 0 { 0 } else { res::manager(t, r) }); g.cpu.x[0] = r }),
    ("AAssetManager_open", |g| { let x = g.cpu.x; g.cpu.x[0] = match res::asset_file(x[0], &s(x[1])) { Some(b) => Box::into_raw(Box::new(Asset { b, pos: 0 })) as u64, None => 0 } }),
    ("AAsset_close", |g| drop(unsafe { Box::from_raw(g.cpu.x[0] as *mut Asset) })),
    ("AAsset_getBuffer", |g| g.cpu.x[0] = unsafe { asset(g) }.b.as_ptr() as u64), ("AAsset_getLength", |g| g.cpu.x[0] = unsafe { asset(g) }.b.len() as u64), ("AAsset_getLength64", |g| g.cpu.x[0] = unsafe { asset(g) }.b.len() as u64),
    ("AAsset_getRemainingLength", |g| { let a = unsafe { asset(g) }; g.cpu.x[0] = (a.b.len() - a.pos) as u64 }), ("AAsset_getRemainingLength64", |g| { let a = unsafe { asset(g) }; g.cpu.x[0] = (a.b.len() - a.pos) as u64 }),
    ("AAsset_read", |g| { let a = unsafe { asset(g) }; let n = (g.cpu.x[2] as usize).min(a.b.len() - a.pos); unsafe { std::ptr::copy_nonoverlapping(a.b[a.pos..].as_ptr(), g.cpu.x[1] as *mut u8, n) } a.pos += n; g.cpu.x[0] = n as u64 }),
    ("AAsset_seek", |g| { let a = unsafe { asset(g) }; let o = g.cpu.x[1] as i64; let n = match g.cpu.x[2] as i32 { 0 => o, 1 => a.pos as i64 + o, _ => a.b.len() as i64 + o }; g.cpu.x[0] = if n < 0 || n as usize > a.b.len() { !0 } else { a.pos = n as usize; n as u64 } }),
];

const GRAPHICS: &[(&str, super::Host)] = &[
    ("AndroidBitmap_getInfo", |g| { let x = g.cpu.x; let b = jni::with_ref(g, x[1], |t, r| crate::natives::android::bitmap::of(t, r)); g.cpu.x[0] = match b { Some(b) => { let f = match b.config { 1 => 8, 3 => 4, 4 => 7, 6 => 9, _ => 1 }; unsafe { wr(x[2], [b.info.width() as u32, b.info.height() as u32, b.row as u32, f, if b.has_alpha { 0 } else { 1 }]) } 0 } None => -1i32 as u32 as u64 } }),
    ("AndroidBitmap_lockPixels", |g| { let x = g.cpu.x; let b = jni::with_ref(g, x[1], |t, r| crate::natives::android::bitmap::of(t, r)); g.cpu.x[0] = match b { Some(b) if !b.recycled => { if x[2] != 0 { unsafe { wr(x[2], b.pixels().as_ptr() as u64) } } 0 } _ => -1i32 as u32 as u64 } }),
    ("AndroidBitmap_unlockPixels", |g| { let x = g.cpu.x; if let Some(b) = jni::with_ref(g, x[1], |t, r| crate::natives::android::bitmap::of(t, r)) { b.touch() } g.cpu.x[0] = 0 }),
];

// ---- zlib ----
// z_stream: next_in 0, avail_in 8, total_in 16, next_out 24, avail_out 32, total_out 40, msg 48, state 56, adler 96
enum Z { In(Box<InflateState>), Out(Box<CompressorOxide>) }
fn z_init(g: &mut Guest, bits: i32, out: Option<(i32, i32)>) {
    let z = g.cpu.x[0]; if bits > 15 { log(6, "zlib", &format!("windowBits {bits} не поддерживается")); g.cpu.x[0] = -2i32 as u32 as u64; return }
    let st = match out { None => Z::In(InflateState::new_boxed(if bits < 0 { DataFormat::Raw } else { DataFormat::Zlib })), Some((level, strategy)) => Z::Out(Box::new(CompressorOxide::new(create_comp_flags_from_zip_params(if level < 0 { 6 } else { level }, bits, strategy)))) };
    unsafe { wr(z + 16, 0u64); wr(z + 40, 0u64); wr(z + 48, 0u64); wr(z + 56, Box::into_raw(Box::new(st)) as u64); wr(z + 96, 1u64) } g.cpu.x[0] = 0;
}
fn z_run(g: &mut Guest) {
    let (z, fl) = (g.cpu.x[0], g.cpu.x[1] as i32);
    unsafe {
        let p: u64 = rd(z + 56); if p == 0 { g.cpu.x[0] = -2i32 as u32 as u64; return }
        let (i, il, o, ol): (u64, u32, u64, u32) = (rd(z), rd(z + 8), rd(z + 24), rd(z + 32));
        let a: &[u8] = if il == 0 { &[] } else { std::slice::from_raw_parts(i as *const u8, il as usize) }; let b: &mut [u8] = if ol == 0 { &mut [] } else { std::slice::from_raw_parts_mut(o as *mut u8, ol as usize) };
        let f = match fl { 0 => MZFlush::None, 1 => MZFlush::Partial, 2 => MZFlush::Sync, 3 => MZFlush::Full, 4 => MZFlush::Finish, _ => MZFlush::None };
        let r = match &mut *(p as *mut Z) { Z::In(s) => { let r = inflate(s, a, b, if fl == 4 { MZFlush::Finish } else { MZFlush::None }); wr(z + 96, s.decompressor().adler32().unwrap_or(1) as u64); r } Z::Out(s) => { let r = deflate(s, a, b, f); wr(z + 96, s.adler32() as u64); r } };
        wr(z, i + r.bytes_consumed as u64); wr(z + 8, il - r.bytes_consumed as u32); wr(z + 16, rd::<u64>(z + 16) + r.bytes_consumed as u64); wr(z + 24, o + r.bytes_written as u64); wr(z + 32, ol - r.bytes_written as u32); wr(z + 40, rd::<u64>(z + 40) + r.bytes_written as u64);
        g.cpu.x[0] = match r.status { Ok(s) => s as i32, Err(e) => e as i32 } as u32 as u64;
    }
}
fn z_end(g: &mut Guest) { unsafe { let z = g.cpu.x[0]; let p: u64 = rd(z + 56); if p != 0 { drop(Box::from_raw(p as *mut Z)); wr(z + 56, 0u64); g.cpu.x[0] = 0 } else { g.cpu.x[0] = -2i32 as u32 as u64 } } }
const ZLIB: &[(&str, super::Host)] = &[
    ("inflateInit_", |g| z_init(g, 15, None)), ("inflateInit2_", |g| { let b = g.cpu.x[1] as i32; z_init(g, b, None) }), ("inflate", z_run), ("inflateEnd", z_end),
    ("deflateInit_", |g| { let l = g.cpu.x[1] as i32; z_init(g, 15, Some((l, 0))) }), ("deflateInit2_", |g| { let x = g.cpu.x; z_init(g, x[3] as i32, Some((x[1] as i32, x[5] as i32))) }), ("deflate", z_run), ("deflateEnd", z_end),
    ("crc32", |g| { let x = g.cpu.x; g.cpu.x[0] = if x[1] == 0 { 0 } else { crate::natives::zip::crc32(x[0] as u32, unsafe { std::slice::from_raw_parts(x[1] as *const u8, x[2] as u32 as usize) }) as u64 } }),
    ("zlibVersion", |g| g.cpu.x[0] = c"1.2.11".as_ptr() as u64), ("zError", |g| g.cpu.x[0] = c"zlib error".as_ptr() as u64),
];

// ---- поверхность для рисования ----
use crate::gfx::{Bm, Layer};
use std::sync::Arc;
unsafe fn layer(p: u64) -> &'static Layer { unsafe { &*(p as *const Layer) } }
/// Отдать нарисованное процессором.
pub fn post(l: &Layer) { let i = { let mut s = l.s.lock().unwrap(); s.canvas.as_mut().map(|b| b.copy(5, false).image()) }; if let Some(i) = i { l.show(i) } }
const WINDOW: &[(&str, super::Host)] = &[
    ("ANativeWindow_fromSurface", |g| { let o = g.cpu.x[1]; let l = jni::with_ref(g, o, |t, r| crate::natives::android::node::layer_of(t, r).ok().flatten()); g.cpu.x[0] = l.map_or(0, |l| Arc::into_raw(l) as u64) }),
    ("ANativeWindow_acquire", |g| unsafe { if g.cpu.x[0] != 0 { Arc::increment_strong_count(g.cpu.x[0] as *const Layer) } }), ("ANativeWindow_release", |g| unsafe { if g.cpu.x[0] != 0 { Arc::decrement_strong_count(g.cpu.x[0] as *const Layer) } }),
    ("ANativeWindow_getWidth", |g| g.cpu.x[0] = unsafe { layer(g.cpu.x[0]) }.s.lock().unwrap().w as u64), ("ANativeWindow_getHeight", |g| g.cpu.x[0] = unsafe { layer(g.cpu.x[0]) }.s.lock().unwrap().h as u64), ("ANativeWindow_getFormat", |g| g.cpu.x[0] = 1),
    ("ANativeWindow_setBuffersGeometry", |g| { let x = g.cpu.x; let mut s = unsafe { layer(x[0]) }.s.lock().unwrap(); s.buf = if x[1] as i32 > 0 && x[2] as i32 > 0 { Some((x[1] as i32, x[2] as i32)) } else { None }; if !matches!(x[3] as i32, 0..=2) { log(5, "droid", &format!("ANativeWindow: формат {} — не сделано", x[3])) } g.cpu.x[0] = 0 }),
    ("ANativeWindow_lock", |g| {
        let x = g.cpu.x; let mut s = unsafe { layer(x[0]) }.s.lock().unwrap(); let (w, h) = s.buf.unwrap_or((s.w, s.h)); if s.canvas.as_ref().is_none_or(|b| (b.info.width(), b.info.height()) != (w, h)) { s.canvas = Some(Box::new(Bm::new(w, h, 5, None, true))); }
        let b = s.canvas.as_mut().unwrap(); let row = b.row; let p = b.pixels().as_mut_ptr() as u64; unsafe { wr(x[1], [w, h, (row / 4) as i32, 1]); wr(x[1] + 16, p); } g.cpu.x[0] = 0
    }),
    ("ANativeWindow_unlockAndPost", |g| { post(unsafe { layer(g.cpu.x[0]) }); g.cpu.x[0] = 0 }),
];

/// Чего у нас нет: ответ 0 и строка в журнал, один раз на функцию.
fn absent(g: &mut Guest) {
    static SEEN: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None); let n = g.called_name();
    if SEEN.lock().unwrap().get_or_insert_with(HashSet::new).insert(n) { log(5, "droid", &format!("нативный код зовёт {n} — не сделано")); }
    g.cpu.x[0] = if n == "slCreateEngine" { 12 } else { 0 }; g.cpu.v[0] = 0;
}
const REST: &str = "AChoreographer_getInstance AChoreographer_postVsyncCallback AChoreographer_postFrameCallback AChoreographer_postFrameCallback64 AChoreographerFrameCallbackData_getFrameTimelineDeadlineNanos AChoreographerFrameCallbackData_getFrameTimelineExpectedPresentationTimeNanos AChoreographerFrameCallbackData_getFrameTimeNanos AChoreographerFrameCallbackData_getPreferredFrameTimelineIndex AHardwareBuffer_fromHardwareBuffer AHardwareBuffer_lockPlanes AHardwareBuffer_unlock ALooper_forThread ALooper_acquire ALooper_addFd ALooper_removeFd ALooper_pollOnce ALooper_prepare ALooper_release ALooper_wake APerformanceHint_closeSession APerformanceHint_createSession APerformanceHint_getManager APerformanceHint_getPreferredUpdateRateNanos APerformanceHint_reportActualWorkDuration APerformanceHint_updateTargetWorkDuration ASurfaceTexture_attachToGLContext ASurfaceTexture_detachFromGLContext ASurfaceTexture_fromSurfaceTexture ASurfaceTexture_getTimestamp ASurfaceTexture_getTransformMatrix ASurfaceTexture_release ASurfaceTexture_updateTexImage AConfiguration_new AConfiguration_delete AConfiguration_fromAssetManager ASensorManager_getInstance ASensorManager_getDefaultSensor ATrace_isEnabled ATrace_beginSection ATrace_endSection";
const SL: &[&str] = &["SL_IID_ANDROIDCONFIGURATION", "SL_IID_ANDROIDSIMPLEBUFFERQUEUE", "SL_IID_BUFFERQUEUE", "SL_IID_ENGINE", "SL_IID_PLAY", "SL_IID_RECORD", "SL_IID_VOLUME"];

/// Все системные библиотеки: (имя файла, содержимое). Звать до `start`.
pub fn all() -> Vec<(String, Vec<u8>)> {
    let own = |v: &[(&'static str, super::Host)]| -> Vec<(&'static str, u32)> { v.iter().map(|(n, f)| (*n, add(n, *f))).collect() }; let none = |v: &'static str| -> Vec<(&'static str, u32)> { v.split(' ').map(|n| (n, add(n, absent))).collect() };
    let gl: Vec<(&'static str, u32)> = gles::names().map(|n| (n, add(n, gles::guest_gl))).collect(); let mut android = own(ANDROID); android.extend(own(WINDOW)); android.extend(none(REST)); let mut out = vec![];
    let mut put = |name: &str, funcs: Vec<(&str, u32)>, data: &[&str]| out.push((name.to_string(), library(&Lib { name, funcs, data: data.to_vec(), ..Default::default() })));
    put("liblog.so", own(LOG), &[]); put("libandroid.so", android, &[]); put("libjnigraphics.so", own(GRAPHICS), &[]); put("libz.so", own(ZLIB), &[]);
    put("libEGL.so", gles::EGL.split(' ').map(|n| (n, add(n, gles::guest_egl))).collect(), &[]); put("libGLESv2.so", gl.clone(), &[]); put("libGLESv3.so", gl, &[]); put("libOpenSLES.so", none("slCreateEngine"), SL); put("libstdc++.so", vec![], &[]);
    // клиент сетевой службы: libc спрашивает у него дорогу к DNS. Вторая функция стоит сразу за первой (по 8 байт), её адрес и отдаём
    put("libnetd_client.so", own(&[("netdClientInitDnsOpenProxy", |g| unsafe { *(g.cpu.x[0] as *mut u64) = g.cpu.pc + 4 }), ("droidDnsOpen", |g| g.cpu.x[0] = super::sys::dns() as i64 as u64)]), &[]);
    let _ = thread::attached; out
}
