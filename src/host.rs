//! Разговор с программой-хозяином: строка JSON — сообщение. От нас (stdout): `{"e":"link","url":…}`, `pick`, `saved`, `ready`, `closed`;
//! к нам (stdin): первая строка — настройки (`Setup`), дальше `{"c":"open","url":…}`, `picked`, `focus`, `close`.
//! Имя клиента и пароль прокси идут этой же дорогой: в аргументах и окружении процесса их увидели бы другие программы.
use crate::{jmethod, posix, screen};
use serde_json::{json, Value};
use std::{io::{BufRead, Write}, sync::atomic::{AtomicBool, AtomicU32, Ordering::*}};

static ON: AtomicBool = AtomicBool::new(false);
static NEXT: AtomicU32 = AtomicU32::new(1);
/// Нас запустил хозяин: stdout занят под разговор.
pub fn on() -> bool { ON.load(Relaxed) }
pub fn say(v: Value) {
    if !on() { eprintln!("наружу: {}", v["e"]); return }
    let mut o = std::io::stdout().lock(); let _ = writeln!(o, "{v}"); let _ = o.flush();
}
/// Готовая строка посреднику.
pub fn line(l: &str) { let mut o = std::io::stdout().lock(); let _ = writeln!(o, "{l}"); let _ = o.flush(); }
/// Первая строка stdin.
pub fn setup() -> Result<(String, Value), String> {
    let mut s = String::new(); std::io::stdin().lock().read_line(&mut s).map_err(|e| e.to_string())?; let v = serde_json::from_str(&s).map_err(|e| format!("настройки: {e}"))?; Ok((s, v))
}
/// Ключ хранилища ключей приложения (`droid.Keys`), 32 байта: его держит программа снаружи песочницы.
pub static VAULT: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
/// Дальше stdout — только для сообщений.
pub fn start() { ON.store(true, SeqCst) }
/// Слушать команды. Хозяин закрылся (stdin кончился) — закрываемся и мы.
pub fn listen() {
    std::thread::spawn(|| {
        for l in std::io::stdin().lock().lines() {
            let Ok(l) = l else { break }; let Ok(v) = serde_json::from_str::<Value>(&l) else { continue };
            match v["c"].as_str() { Some("open") => if let Some(u) = v["url"].as_str() { open(u.into()) }, Some("picked") => picked(v["id"].as_i64().unwrap_or(0) as i32, v["files"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect()), Some("socket") => crate::net::handed(v["n"].as_u64().unwrap_or(0) as u32, v["info"].as_str().unwrap_or("")), Some("web") => crate::natives::android::web::come(v), Some("focus") => crate::window::front(), Some("close") => crate::window::ask_close(), _ => {} }
        }
        crate::window::ask_close();
    });
}
/// Ссылка в приложение (например, возврат после входа через браузер).
fn open(url: String) { screen::on_main(move |t| { let u = t.string(&url)?; let m = jmethod!(t, "Ldroid/Host;", "come", "(Ljava/lang/String;)V"); t.call(m, &[u])?; Ok(()) }); crate::window::front(); }
/// Что можно открыть на компьютере. Проверка здесь, а не в Java: код приложения живёт в той же машине Java и позовёт `link` сам.
fn may_open(u: &str) -> bool { u.len() < 8192 && !u.chars().any(|c| c.is_control()) && u.split_once(':').is_some_and(|(s, _)| ["http", "https", "tel", "mailto"].contains(&s.to_ascii_lowercase().as_str())) }
#[test]
fn only_known_links_leave() {
    for u in ["https://login.example.org/x?a=1", "HTTP://a.ru", "tel:+7", "mailto:a@b.ru"] { assert!(may_open(u), "{u}") }
    for u in ["", "https", "FILE:///c:/x.exe", "ms-msdt:/id", "javascript:1", "intent:x", "https://a\nb", "search-ms:q"] { assert!(!may_open(u), "{u}") }
}
/// Выбранные файлы: приложение видит их как `/in/N/имя`, только для чтения. Пусто — передумали.
pub fn picked(id: i32, files: Vec<String>) {
    let v: Vec<String> = files.iter().filter_map(|f| { let p = std::path::Path::new(f); let n = p.file_name()?.to_string_lossy().into_owned(); if !p.is_file() { return None } let at = format!("/in/{}/{n}", NEXT.fetch_add(1, SeqCst)); posix::mount_ro(&at, p); Some(at) }).collect();
    screen::on_main(move |t| { let a = t.string_array(&v)?; let m = jmethod!(t, "Ldroid/Files;", "picked", "(I[Ljava/lang/String;)V"); t.call(m, &[id as u32, a])?; Ok(()) });
}
/// Приложение дописало файл в `/out`.
pub fn saved(path: &str) { let h = posix::host(path); if h.metadata().is_ok_and(|m| m.len() > 0) { say(json!({"e": "saved", "name": path.rsplit('/').next(), "path": h.to_string_lossy()})); tell("Файл сохраняется в «Загрузки» на компьютере") } }
/// Показать сообщение поверх окна приложения.
fn tell(s: &'static str) { crate::screen::on_main(move |t| { let s = t.string(s)?; let m = crate::jmethod!(t, "Ldroid/Toasts;", "say", "(Ljava/lang/String;)V"); t.call(m, &[s]).map(|_| ()) }); }
pub static HOST: crate::natives::Table = &[
    ("Ldroid/Keys;->secret()[B", |t, _| Ok(match VAULT.get() { Some(b) => t.new_bytes(b)? as u64, None => 0 })),
    ("Ldroid/Host;->link(Ljava/lang/String;)Z", |_, a| { let u = crate::thread::text(a.r(0)); let ok = may_open(&u); if ok { say(json!({"e": "link", "url": u})); screen::away() } Ok(ok as u64) }),
    ("Ldroid/Host;->schemes(Ljava/lang/String;)V", |_, a| { say(json!({"e": "schemes", "list": crate::thread::text(a.r(0))})); Ok(0) }),
    ("Ldroid/Files;->ask(ILjava/lang/String;Z)V", |_, a| { say(json!({"e": "pick", "id": a.i(0), "types": crate::thread::text(a.r(1)), "many": a.b(2)})); if let (false, Ok(f)) = (on(), std::env::var("WR_PICK")) { picked(a.i(0), f.split(';').map(Into::into).collect()) } Ok(0) }),
];
