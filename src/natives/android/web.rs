//! `WebView` внутри песочницы: строки посреднику и от него, картинка страницы из общей памяти. Сама страница — `web.rs`.
use super::*;
use crate::{host, jmethod, thread::text};
use serde_json::{json, Value};
use std::{collections::HashMap, sync::{Condvar, Mutex}, time::{Duration, Instant}};

struct Mem { p: usize, #[allow(dead_code)] h: usize, w: i32, hh: i32 }
#[derive(Default)]
struct Got { mem: HashMap<i64, Mem>, pic: HashMap<i64, skia_safe::Image>, ans: HashMap<i64, Option<String>> }
unsafe impl Send for Got {}
static GOT: Mutex<Option<Got>> = Mutex::new(None);
static CV: Condvar = Condvar::new();
fn with<T>(f: impl FnOnce(&mut Got) -> T) -> T { f(GOT.lock().unwrap().get_or_insert_with(Default::default)) }

#[cfg(windows)]
fn map(h: u64, n: usize) -> usize { let p = unsafe { windows_sys::Win32::System::Memory::MapViewOfFile(h as usize as _, windows_sys::Win32::System::Memory::FILE_MAP_READ, 0, 0, n) }; p.Value as usize }
#[cfg(windows)]
fn unmap(m: Mem) { unsafe { windows_sys::Win32::System::Memory::UnmapViewOfFile(windows_sys::Win32::System::Memory::MEMORY_MAPPED_VIEW_ADDRESS { Value: m.p as _ }); windows_sys::Win32::Foundation::CloseHandle(m.h as _); } }
#[cfg(not(windows))]
fn map(_: u64, _: usize) -> usize { 0 }
#[cfg(not(windows))]
fn unmap(_: Mem) {}

fn send(l: &str) { if host::on() { host::line(l) } else if let Ok(v) = serde_json::from_str::<Value>(l) { if v["op"] == "open" { come(json!({"id": v["id"], "ev": "none"})) } else if v["k"].is_i64() { come(json!({"id": v["id"], "ev": "res", "k": v["k"]})) } } }
/// Сообщение посредника (поток, читающий stdin).
pub fn come(v: Value) {
    let id = v["id"].as_i64().unwrap_or(0);
    match v["ev"].as_str().unwrap_or("") {
        "res" => { with(|g| if let Some(a) = g.ans.get_mut(&v["k"].as_i64().unwrap_or(0)) { *a = Some(v["v"].to_string()); }); CV.notify_all(); }
        "mem" => { let (w, h) = (v["w"].as_i64().unwrap_or(0) as i32, v["h2"].as_i64().unwrap_or(0) as i32); if !(1..=8192).contains(&w) || !(1..=8192).contains(&h) { return } let hd = v["h"].as_u64().unwrap_or(0); let p = map(hd, w as usize * h as usize * 8); let old = with(|g| if p == 0 { g.mem.remove(&id) } else { g.mem.insert(id, Mem { p, h: hd as usize, w, hh: h }) }); if let Some(o) = old { unmap(o) } }
        "frame" => {
            let n = v["n"].as_u64().unwrap_or(0) as usize; let ok = with(|g| { let Some(m) = g.mem.get(&id) else { return false }; let z = m.w as usize * m.hh as usize * 4; let b = unsafe { std::slice::from_raw_parts((m.p + (n & 1) * z) as *const u8, z) }; let i = skia_safe::ImageInfo::new((m.w, m.hh), skia_safe::ColorType::BGRA8888, skia_safe::AlphaType::Premul, None); if let Some(p) = skia_safe::images::raster_from_data(&i, skia_safe::Data::new_copy(b), m.w as usize * 4) { g.pic.insert(id, p); } true });
            send(&format!("{},\"id\":{id},\"op\":\"ack\"}}", crate::web::MARK)); if ok { crate::screen::on_main(move |t| { let m = jmethod!(t, "Ldroid/Web;", "frame", "(I)V"); t.call(m, &[id as u32]).map(|_| ()) }); }
        }
        _ => { let s = v.to_string(); crate::screen::on_main(move |t| { let s = t.string(&s)?; let m = jmethod!(t, "Ldroid/Web;", "come", "(ILjava/lang/String;)V"); t.call(m, &[id as u32, s]).map(|_| ()) }); }
    }
}
pub static WEB: Table = &[
    ("Ldroid/Web;->real(Ljava/lang/String;)Ljava/lang/String;", |t, a| { let p = crate::posix::host(&text(a.r(0))); Ok(t.string(&p.to_string_lossy())? as u64) }),
    ("Ldroid/Web;->send(Ljava/lang/String;)V", |_, a| { send(&text(a.r(0))); Ok(0) }),
    ("Ldroid/Web;->ask(Ljava/lang/String;II)Ljava/lang/String;", |t, a| {
        let (s, k, ms) = (text(a.r(0)), a.i(1) as i64, a.i(2).max(0) as u64); with(|g| g.ans.insert(k, None));
        let r = t.safe(|| { send(&s); let end = Instant::now() + Duration::from_millis(ms); let mut g = GOT.lock().unwrap(); loop { let left = end.saturating_duration_since(Instant::now()); let done = g.as_ref().and_then(|g| g.ans.get(&k)).is_none_or(|x| x.is_some()); if done || left.is_zero() { return g.as_mut().and_then(|g| g.ans.remove(&k)).flatten() } g = CV.wait_timeout(g, left).unwrap().0; } });
        match r { Some(r) => Ok(t.string(&r)? as u64), None => Ok(0) }
    }),
    ("Ldroid/Web;->drop(I)V", |_, a| { let m = with(|g| { g.pic.remove(&(a.i(0) as i64)); g.mem.remove(&(a.i(0) as i64)) }); if let Some(m) = m { unmap(m) } Ok(0) }),
    ("Ldroid/Web;->draw(JIII)V", |_, a| { let (id, w, h) = (a.i(2) as i64, a.i(3), a.i(4)); super::canvas::cv(a, 0).op(move |c| { let Some(i) = with(|g| g.pic.get(&id).cloned()) else { return }; c.save(); c.clip_rect(skia_safe::Rect::from_iwh(w, h), None, false); c.draw_image(&i, (0, 0), None); c.restore(); }); Ok(0) }),
];
