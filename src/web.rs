//! Страницы для `WebView`. Сам движок страниц — WebView2 (Edge) — живёт снаружи песочницы, у посредника: внутри запускать процессы нельзя.
//! Приложение просит строками `{"e":"web","id":…,"op":…}`, в ответ — `{"c":"web","id":…,"ev":…}`; картинка идёт через общую память.
//! Страница ходит в сеть только через прокси хозяина, на сам компьютер ей не попасть, файлов компьютера она не видит.
//! Приложению здесь не верим: открыть оно может лишь адреса `http(s)`, а папка профиля Edge ему недоступна.
use serde_json::{json, Value};

/// Первые буквы строки, по которым посредник узнаёт просьбу к страницам.
pub const MARK: &str = "{\"e\":\"web\"";
#[cfg(not(windows))]
pub struct Web(Box<dyn Fn(String) + Send>);
#[cfg(not(windows))]
impl Web {
    pub fn new(_: &Value, _: u32, say: Box<dyn Fn(String) + Send>) -> Web { Web(say) }
    pub fn ask(&self, l: String) { if let Ok(v) = serde_json::from_str::<Value>(&l) { if v["op"] == "open" { (self.0)(json!({"c": "web", "id": v["id"], "ev": "none"}).to_string()) } else if v["k"].is_i64() { (self.0)(json!({"c": "web", "id": v["id"], "ev": "res", "k": v["k"], "v": null}).to_string()) } } }
}
/// Адрес, который можно открыть.
pub fn may(u: &str) -> bool { let l = u.trim_start().to_ascii_lowercase(); u.len() < 1 << 21 && (l.starts_with("https://") || l.starts_with("http://") || l == "about:blank" || l.starts_with("about:blank#")) }
#[test]
fn only_web_pages_open() { for u in ["https://a.ru", "HTTP://b", "about:blank"] { assert!(may(u)) } for u in ["file:///c:/", "edge://settings", "data:text/html,x", "javascript:1", "view-source:https://a", ""] { assert!(!may(u), "{u}") } }

/// Путь файла приложения внутри папки клиента (рядом с папкой страниц `web`, но не в ней) — только по тексту, диска не касаясь.
#[cfg_attr(not(windows), allow(dead_code))]
fn inner(web: &std::path::Path, p: &str) -> Option<std::path::PathBuf> {
    use std::path::{Component::Normal, Path}; let data = web.parent()?; let r = Path::new(p).strip_prefix(data).ok()?; let mut c = r.components().peekable(); c.peek()?;
    // двоеточие — второй поток файла NTFS
    if !c.all(|x| matches!(x, Normal(n) if !n.to_string_lossy().contains([':', '\\']))) || r.components().next()?.as_os_str().eq_ignore_ascii_case(web.file_name()?) { return None } Some(r.into())
}
#[cfg(unix)]
#[test]
fn only_own_files_are_lent() {
    let w = std::path::Path::new("/c/data/web"); assert_eq!(inner(w, "/c/data/data/ru.a/cache/ф 1.jpg"), Some("data/ru.a/cache/ф 1.jpg".into()));
    for p in ["", "/c/data", "/c/data/web/keys.bin", "/c/data/WEB/keys.bin", "/c/data/a/../../x", "/c/data2/x", "//srv/share/x", r"\\srv\share\x", "/c/data/a/b:x", "data/x", "/etc/passwd"] { assert_eq!(inner(w, p), None, "{p}") }
}
#[cfg(windows)]
#[test]
fn only_own_files_are_lent() {
    let w = std::path::Path::new(r"C:\data\web"); assert_eq!(inner(w, r"C:\data\data/ru.a/cache/ф 1.jpg"), Some("data/ru.a/cache/ф 1.jpg".into()));
    for p in ["", r"C:\data", r"C:\data\web\keys.bin", r"C:\data\WEB\keys.bin", r"C:\data\a\..\..\x", r"\\srv\share\x", r"//srv/share/x", r"\\?\UNC\srv\share\x", r"\\.\pipe\x", r"D:\data\x", r"C:\data\a\b:x", r"\data\x"] { assert_eq!(inner(w, p), None, "{p}") }
}

#[cfg(windows)]
pub use win::Web;
#[cfg(windows)]
mod win {
    use super::*;
    use std::time::{Duration, Instant};
    use std::{cell::RefCell, collections::{HashMap, VecDeque}, path::PathBuf, rc::Rc, sync::mpsc};
    use webview2_com::{take_pwstr, Microsoft::Web::WebView2::Win32::*, *};
    use windows::core::{Error, Result};
    use std::sync::{atomic::{AtomicU8, Ordering::SeqCst}, Arc};
    use windows::{core::*, Foundation::TypedEventHandler, Graphics::{Capture::*, DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat}, SizeInt32}, UI::Composition::{Compositor, ContainerVisual}, Win32::{Foundation::*, Graphics::{Direct3D::*, Direct3D11::*, Dxgi::IDXGIDevice}, System::{Com::*, Memory::*, Threading::*, WinRT::{Direct3D11::*, *}}, UI::{Shell::SHCreateMemStream, WindowsAndMessaging::*}}};
    use windows_numerics::Vector2;

    pub struct Web { tx: mpsc::Sender<String>, tid: u32 }
    impl Web {
        pub fn new(v: &Value, pid: u32, say: Box<dyn Fn(String) + Send>) -> Web {
            let (tx, rx) = mpsc::channel(); let (a, b) = mpsc::channel(); let v = v.clone();
            std::thread::Builder::new().name("web".into()).spawn(move || unsafe {
                // иначе при масштабе Windows 125–150 % Edge умножает на него и наш масштаб
                { use windows::Win32::UI::HiDpi::*; let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2); }
                let mut m = MSG::default(); let _ = PeekMessageW(&mut m, None, 0, 0, PM_NOREMOVE); let _ = a.send(GetCurrentThreadId()); let mut all: Option<Rc<All>> = None;
                while GetMessageW(&mut m, None, 0, 0).as_bool() {
                    if m.message == WM_APP && m.hwnd.is_invalid() { for l in rx.try_iter().collect::<Vec<String>>() { let Ok(j) = serde_json::from_str::<Value>(&l) else { continue }; all.get_or_insert_with(|| All::new(&v, pid)).clone().ask(j, &say); } }
                    else if m.message == WM_TIMER && m.hwnd.is_invalid() { let _ = KillTimer(None, m.wParam.0); }
                    else { let _ = TranslateMessage(&m); DispatchMessageW(&m); }
                    if let Some(a) = &all { let p: Vec<_> = a.pages.borrow().values().cloned().collect(); for p in p { p.settle(); p.look(a, false) } let q: Vec<Value> = a.out.borrow_mut().drain(..).collect(); for x in q { say(x.to_string()) } }
                }
            }).ok(); Web { tx, tid: b.recv().unwrap_or(0) }
        }
        pub fn ask(&self, l: String) { let _ = self.tx.send(l); unsafe { let _ = PostThreadMessageW(self.tid, WM_APP, WPARAM(0), LPARAM(0)); } }
    }
    /// Всё, что одно на приложение: окружение Edge, видеокарта, страницы.
    /// Как зовут приложение (заголовок окна) — в вопросы человеку: адрес страницы приложение может выдумать.
    static WHO: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    /// В чём человек отказал: до закрытия приложения больше не спрашиваем, с какой бы страницы ни просили.
    static DENIED: std::sync::Mutex<Vec<i32>> = std::sync::Mutex::new(vec![]);
    /// Вопрос на экране — один на все страницы: пачкой окон согласия не выпросить.
    static ASKING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    struct All { me: RefCell<std::rc::Weak<All>>, env: RefCell<Env>, out: RefCell<Vec<Value>>, pages: RefCell<HashMap<i64, Rc<Page>>>, dir: PathBuf, proxy: (u64, String, String), pid: u32, hwnd: HWND, gfx: RefCell<Option<Gfx>> }
    enum Env { No, Wait(Vec<Value>), Ok(ICoreWebView2Environment), Bad }
    #[derive(Clone)]
    struct Gfx { comp: Compositor, dev: ID3D11Device, ctx: ID3D11DeviceContext, rt: IDirect3DDevice, _q: windows::System::DispatcherQueueController }
    fn gfx() -> Result<Gfx> {
        unsafe {
            let q = CreateDispatcherQueueController(DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA })?;
            let (mut dev, mut ctx) = (None, None); let mut r = Ok(()); for k in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] { r = D3D11CreateDevice(None, k, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx)); if r.is_ok() { break } } r?;
            let dev = dev.unwrap(); let rt = CreateDirect3D11DeviceFromDXGIDevice(&dev.cast::<IDXGIDevice>()?)?.cast()?; Ok(Gfx { comp: Compositor::new()?, dev, ctx: ctx.unwrap(), rt, _q: q })
        }
    }
    unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT { unsafe { DefWindowProcW(h, m, w, l) } }
    /// Копия файла приложения для страницы. Приложению не верим: сетевым путём (`\\сервер\…`) оно заставило бы нас открыть чужой сервер и
    /// показать ему хеш пароля Windows, а ссылкой подсунуло бы любой файл компьютера. Поэтому путь сперва проверяем как текст (`inner`),
    /// потом идём по нему по одной папке, не переходя по ссылкам и не давая папки подменить, и смотрим, где лежит уже открытый файл.
    fn lend(web: &std::path::Path, p: &str) -> std::io::Result<String> {
        use std::{io::{Error, Read}, os::windows::{fs::{MetadataExt, OpenOptionsExt}, io::AsRawHandle}}; static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0); let no = |s: &str| Error::other(s.to_string());
        let rel = inner(web, p).ok_or_else(|| no("чужой файл"))?; let data = web.parent().ok_or_else(|| no("нет папки"))?;
        // FILE_FLAG_BACKUP_SEMANTICS (открыть папку) | FILE_FLAG_OPEN_REPARSE_POINT (саму ссылку, а не то, куда она ведёт)
        let open = |p: &std::path::Path, share: u32| -> std::io::Result<std::fs::File> { let f = std::fs::OpenOptions::new().read(true).share_mode(share).custom_flags(0x0200_0000 | 0x0020_0000).open(p)?; if f.metadata()?.file_attributes() & 0x400 != 0 { return Err(no("ссылка вместо файла")) } Ok(f) };
        let (mut at, mut held, n) = (data.to_path_buf(), vec![], rel.components().count()); let mut f = None;
        for (i, c) in rel.components().enumerate() { at.push(c); if i + 1 < n { held.push(open(&at, 1)?) } else { f = Some(open(&at, 7)?) } }
        let mut f = f.ok_or_else(|| no("нет файла"))?; let m = f.metadata()?; if !m.is_file() || m.len() > 300 << 20 { return Err(no("не файл или больше 300 МБ")) }
        let mut b = vec![0u16; 32768]; let n = unsafe { windows_sys::Win32::Storage::FileSystem::GetFinalPathNameByHandleW(f.as_raw_handle() as _, b.as_mut_ptr(), b.len() as u32, 0) } as usize; if n == 0 || n >= b.len() { return Err(Error::last_os_error()) }
        let real = PathBuf::from(String::from_utf16_lossy(&b[..n])); let own = std::fs::canonicalize(web)?; if !real.starts_with(own.parent().ok_or_else(|| no("нет папки"))?) || real.starts_with(&own) { return Err(no("чужой файл")) }
        let d = own.join("up").join(N.fetch_add(1, SeqCst).to_string()); std::fs::create_dir_all(&d)?; let to = d.join(real.file_name().ok_or_else(|| no("без имени"))?); let mut o = std::fs::File::create(&to)?; std::io::copy(&mut f.by_ref().take(300 << 20), &mut o)?;
        let s = to.to_string_lossy().into_owned(); Ok(s.strip_prefix(r"\\?\").map_or(s.clone(), Into::into))
    }
    impl All {
        fn new(v: &Value, pid: u32) -> Rc<All> {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); let c = WNDCLASSW { lpfnWndProc: Some(proc), lpszClassName: w!("WinroidWeb"), ..Default::default() }; RegisterClassW(&c);
                let hwnd = CreateWindowExW(WINDOW_EX_STYLE(0), w!("WinroidWeb"), w!(""), WS_OVERLAPPED, 0, 0, 100, 100, Some(HWND_MESSAGE), None, None, None).unwrap_or_default();
                if let Some(d) = v["data"].as_str() { let _ = std::fs::remove_dir_all(PathBuf::from(d).join("web").join("up")); } if let Some(x) = v["title"].as_str() { let _ = WHO.set(x.into()); } let g = gfx().inspect_err(|e| eprintln!("страницы: графика: {e}")).ok(); let s = |k: &str| v["proxy"][k].as_str().unwrap_or("").to_string();
                let a = Rc::new(All { me: Default::default(), env: RefCell::new(Env::No), out: Default::default(), pages: Default::default(), dir: v["data"].as_str().map(PathBuf::from).unwrap_or_default().join("web"), proxy: (v["proxy"]["port"].as_u64().unwrap_or(0), s("user"), s("pass")), pid, hwnd, gfx: RefCell::new(g) }); *a.me.borrow_mut() = Rc::downgrade(&a); a
            }
        }
        fn say(&self, id: i64, ev: &str, mut v: Value) { v["c"] = "web".into(); v["id"] = id.into(); v["ev"] = ev.into(); if ev != "frame" && std::env::var_os("WR_WEB").is_some() { eprintln!("страница: → {}", v.to_string().chars().take(300).collect::<String>()) } self.out.borrow_mut().push(v); unsafe { let _ = PostThreadMessageW(GetCurrentThreadId(), WM_NULL, WPARAM(0), LPARAM(0)); } }
        fn none(&self, v: &Value) { let id = v["id"].as_i64().unwrap_or(0); if v["op"] == "open" { self.say(id, "none", json!({})) } else if v["k"].is_i64() { self.say(id, "res", json!({"k": v["k"], "v": null})) } }
        fn ask(self: Rc<Self>, v: Value, _: &dyn Fn(String)) {
            let env = match &mut *self.env.borrow_mut() { Env::Ok(e) => Some(e.clone()), Env::Bad => { self.none(&v); return } Env::Wait(q) => { q.push(v); return } Env::No => None };
            if let Some(e) = env { self.run(&e, v); return }
            *self.env.borrow_mut() = Env::Wait(vec![v]); if self.gfx.borrow().is_none() { self.bad("нет графики"); return }
            // через прокси идёт всё, и адреса самого компьютера тоже: их прокси не пустит. UDP мимо прокси запрещён
            let o: ICoreWebView2EnvironmentOptions = { let o = CoreWebView2EnvironmentOptions::default(); unsafe { o.set_additional_browser_arguments(format!("{} --disable-quic --disable-auto-reload --force-webrtc-ip-handling-policy=disable_non_proxied_udp --disable-features=msSmartScreenProtection,HardwareMediaKeyHandling --autoplay-policy=no-user-gesture-required", if self.proxy.0 > 0 { format!("--proxy-server=http://127.0.0.1:{} --proxy-bypass-list=<-loopback>", self.proxy.0) } else { String::new() })); o.set_exclusive_user_data_folder_access(true); } o.into() };
            let me = self.clone(); let r = unsafe { CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &HSTRING::from(self.dir.as_os_str()), &o, &CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |r, e| {
                match (r, e) { (Ok(()), Some(e)) => { let q = std::mem::replace(&mut *me.env.borrow_mut(), Env::Ok(e.clone())); if let Env::Wait(q) = q { for v in q { me.run(&e, v) } } } (r, _) => me.bad(&format!("{r:?}")) } Ok(())
            }))) }; if let Err(e) = r { self.bad(&e.to_string()) }
        }
        fn bad(&self, why: &str) { eprintln!("страницы: WebView2 не запустился: {why}"); let q = std::mem::replace(&mut *self.env.borrow_mut(), Env::Bad); if let Env::Wait(q) = q { for v in q { self.none(&v) } } }
        fn run(self: &Rc<Self>, env: &ICoreWebView2Environment, v: Value) {
            let id = v["id"].as_i64().unwrap_or(0);
            if v["op"] == "open" { if let Err(e) = Page::open(self, env, id, &v) { eprintln!("страница: {e}"); self.none(&v) } return }
            let Some(p) = self.pages.borrow().get(&id).cloned() else { self.none(&v); return }; p.ask(self, v);
        }
    }

    /// Ответа приложения ждут: запрос страницы, диалог, сертификат, разрешение.
    enum Ask { Fetch(String), Dialog(ICoreWebView2ScriptDialogOpeningEventArgs, ICoreWebView2Deferral), Cert(ICoreWebView2ServerCertificateErrorDetectedEventArgs, ICoreWebView2Deferral), Perm(ICoreWebView2PermissionRequestedEventArgs, ICoreWebView2Deferral), Auth(ICoreWebView2BasicAuthenticationRequestedEventArgs, ICoreWebView2Deferral) }
    #[derive(Default)]
    struct St { ctl: Option<ICoreWebView2CompositionController>, web: Option<ICoreWebView2>, queue: VecDeque<Value>, busy: u32, asks: HashMap<i64, Ask>, next: i64, own: bool, html: Option<(String, String)>, every: bool, script: String, size: (i32, i32), scale: f64, /// видна ли страница: спрятанную не снимаем вовсе
        shown: bool, host: Option<ContainerVisual>, cap: Option<Cap>, closed: bool, main: String, /// прокси спросил пароль: тот же запрос сейчас придёт ещё раз, `was` — был ли он от самого приложения
        again: bool, was: bool, /// вопросы к человеку, на которые он ещё не ответил, и его отказы (адрес, что просили)
        human: Vec<(Ask, Arc<AtomicU8>)> }
    struct Cap { pool: Direct3D11CaptureFramePool, ses: GraphicsCaptureSession, size: (i32, i32), stage: Option<ID3D11Texture2D>, map: HANDLE, view: *mut u8, n: u32, away: bool, last: Option<Direct3D11CaptureFrame>, /// сколько подряд кадров ничем не отличались и до какого времени новых не смотреть
        same: u32, rest: Option<Instant> }
    impl Drop for Cap { fn drop(&mut self) { let _ = self.ses.Close(); let _ = self.pool.Close(); unsafe { let _ = UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.view as _ }); let _ = CloseHandle(self.map); } } }
    struct Page { id: i64, s: RefCell<St> }
    fn permit(e: &ICoreWebView2PermissionRequestedEventArgs, d: &ICoreWebView2Deferral, yes: bool) -> Result<()> { unsafe { if let Ok(x) = e.cast::<ICoreWebView2PermissionRequestedEventArgs3>() { let _ = x.SetSavesInProfile(false); } e.SetState(if yes { COREWEBVIEW2_PERMISSION_STATE_ALLOW } else { COREWEBVIEW2_PERMISSION_STATE_DENY })?; d.Complete() } }
    fn s(v: &Value) -> HSTRING { HSTRING::from(v.as_str().unwrap_or("")) }
    fn get(f: impl FnOnce(*mut PWSTR) -> Result<()>) -> String { let mut p = PWSTR::null(); if f(&mut p).is_ok() { take_pwstr(p) } else { String::new() } }
    fn nop() -> ICoreWebView2CallDevToolsProtocolMethodCompletedHandler { CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|r, _| { if let Err(e) = r { if std::env::var_os("WR_WEB").is_some() { eprintln!("страница: {e}") } } Ok(()) })) }
    const BASE: &str = r#"(()=>{const w=window.chrome&&chrome.webview;if(!w)return;const post=w.postMessage.bind(w);try{delete window.chrome.webview}catch(e){}
const ed=e=>!!e&&(e.isContentEditable||e.tagName=='TEXTAREA'||e.tagName=='INPUT'&&!/^(button|submit|checkbox|radio|file|image|reset|range|color)$/i.test(e.type));let was=null;const foc=()=>{let e=document.activeElement;while(e&&e.shadowRoot&&e.shadowRoot.activeElement)e=e.shadowRoot.activeElement;const f=ed(e);if(f!==was){was=f;post({f:f,t:f?e.type||'':''})}};addEventListener('focusin',foc,true);addEventListener('focusout',()=>setTimeout(foc,0),true);
if(window===top){let q=0;const sc=()=>{q=0;const e=document.scrollingElement;if(e)post({x:e.scrollLeft,y:e.scrollTop,w:e.scrollWidth,h:e.scrollHeight})};const go=()=>{if(!q){q=1;requestAnimationFrame(sc)}};addEventListener('scroll',go,true);addEventListener('load',go);addEventListener('DOMContentLoaded',go);addEventListener('resize',go)}"#;
    impl Page {
        fn open(all: &Rc<All>, env: &ICoreWebView2Environment, id: i64, v: &Value) -> Result<()> {
            let p = Rc::new(Page { id, s: RefCell::new(St { busy: 1, size: (v["w"].as_i64().unwrap_or(1) as i32, v["h"].as_i64().unwrap_or(1) as i32), scale: v["scale"].as_f64().unwrap_or(2.), ..Default::default() }) }); all.pages.borrow_mut().insert(id, p.clone());
            let e3: ICoreWebView2Environment3 = env.cast()?; let (a, ua) = (all.clone(), v["ua"].as_str().unwrap_or("").to_string());
            unsafe { e3.CreateCoreWebView2CompositionController(all.hwnd, &CreateCoreWebView2CompositionControllerCompletedHandler::create(Box::new(move |r, c| { let r = r.and_then(|_| p.setup(&a, c.ok_or(Error::from(E_FAIL))?, &ua)); if let Err(e) = r { eprintln!("страница: {e}"); a.pages.borrow_mut().remove(&p.id); a.say(p.id, "none", json!({})) } Ok(()) }))) }
        }
        fn cdp(&self, m: &str, v: Value) { let Some(w) = self.s.borrow().web.clone() else { return }; if let Err(e) = unsafe { w.CallDevToolsProtocolMethod(&HSTRING::from(m), &HSTRING::from(v.to_string()), &nop()) } { eprintln!("страница: {m}: {e}") } }
        /// Команда с ответом под номером `k`.
        fn cdp_ask(self: &Rc<Self>, all: &Rc<All>, m: &str, v: Value, k: Value, f: impl Fn(Value) -> Value + 'static) { let (a, id) = (all.clone(), self.id); let Some(w) = self.s.borrow().web.clone() else { return }; let k2 = k.clone(); if unsafe { w.CallDevToolsProtocolMethod(&HSTRING::from(m), &HSTRING::from(v.to_string()), &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |r, j| { let v = if r.is_ok() { f(serde_json::from_str(&j).unwrap_or(Value::Null)) } else { Value::Null }; if k.is_i64() { a.say(id, "res", json!({"k": k, "v": v})) } else if !v.is_null() { a.say(id, "info", v) } Ok(()) }))) }.is_err() && k2.is_i64() { all.say(id, "res", json!({"k": k2, "v": null})) } }
        fn keep(&self, a: Ask) -> i64 { let mut s = self.s.borrow_mut(); s.next += 1; let k = s.next; s.asks.insert(k, a); k }
        fn setup(self: &Rc<Self>, all: &Rc<All>, c: ICoreWebView2CompositionController, ua: &str) -> Result<()> {
            unsafe {
                let ctl: ICoreWebView2Controller = c.cast()?; let w = ctl.CoreWebView2()?; let set = w.Settings()?; let g = all.gfx.borrow().clone().ok_or(Error::from(E_FAIL))?; let mut t = 0i64;
                set.SetAreDevToolsEnabled(false)?; set.SetIsScriptEnabled(false)?; set.SetAreDefaultContextMenusEnabled(false)?; set.SetAreDefaultScriptDialogsEnabled(false)?; set.SetIsStatusBarEnabled(false)?; set.SetIsBuiltInErrorPageEnabled(false)?; set.SetIsZoomControlEnabled(false)?;
                if let Ok(x) = set.cast::<ICoreWebView2Settings3>() { let _ = x.SetAreBrowserAcceleratorKeysEnabled(false); } if let Ok(x) = set.cast::<ICoreWebView2Settings4>() { let _ = x.SetIsPasswordAutosaveEnabled(false); let _ = x.SetIsGeneralAutofillEnabled(false); } if let Ok(x) = set.cast::<ICoreWebView2Settings8>() { let _ = x.SetIsReputationCheckingRequired(false); }
                let c3: ICoreWebView2Controller3 = ctl.cast()?; c3.SetShouldDetectMonitorScaleChanges(false)?; c3.SetBoundsMode(COREWEBVIEW2_BOUNDS_MODE_USE_RAW_PIXELS)?;
                let v = g.comp.CreateContainerVisual()?; c.SetRootVisualTarget(&v)?; { let mut s = self.s.borrow_mut(); s.ctl = Some(c.clone()); s.web = Some(w.clone()); s.host = Some(v); }
                self.size(all)?; ctl.SetIsVisible(false)?; // пока вид не на экране, рисовать нечего
                self.cdp("Emulation.setDeviceMetricsOverride", json!({"width": 0, "height": 0, "deviceScaleFactor": 0, "mobile": false})); self.cdp("Emulation.setScrollbarsHidden", json!({"hidden": true})); self.cdp("Emulation.setEmulatedMedia", json!({"features": [{"name": "prefers-color-scheme", "value": "light"}]})); self.cdp("Emulation.setTouchEmulationEnabled", json!({"enabled": true, "maxTouchPoints": 5})); self.cdp("Emulation.setFocusEmulationEnabled", json!({"enabled": true})); if !ua.is_empty() { self.ua(ua) } self.fetch(false);

                // «прикрепить файл»: выбор показывает приложение, а не Edge
                self.cdp("Page.enable", json!({})); self.cdp("Page.setInterceptFileChooserDialog", json!({"enabled": true}));
                let (p, a) = (self.clone(), all.clone()); w.GetDevToolsProtocolEventReceiver(w!("Page.fileChooserOpened"))?.add_DevToolsProtocolEventReceived(&DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_, e| { let Some(e) = e else { return Ok(()) }; if let Ok(v) = serde_json::from_str::<Value>(&get(|x| e.ParameterObjectAsJson(x))) { p.wants(&a, v) } Ok(()) })), &mut t)?;
                // запрос документа: приложение решает, пускать ли (`shouldOverrideUrlLoading`, `shouldInterceptRequest`)
                let (p, a) = (self.clone(), all.clone()); w.GetDevToolsProtocolEventReceiver(w!("Fetch.requestPaused"))?.add_DevToolsProtocolEventReceived(&DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_, e| { let Some(e) = e else { return Ok(()) }; if let Ok(v) = serde_json::from_str::<Value>(&get(|x| e.ParameterObjectAsJson(x))) { p.paused(&a, v) } Ok(()) })), &mut t)?;
                let (p, a) = (self.clone(), all.clone()); w.add_NavigationStarting(&NavigationStartingEventHandler::create(Box::new(move |_, e| { let Some(e) = e else { return Ok(()) }; let u = get(|x| e.Uri(x)); if !may(&u) && !u.starts_with("data:") && !u.starts_with("blob:") { e.SetCancel(true)?; a.say(p.id, "alien", json!({"url": u})) } else { a.say(p.id, "progress", json!({"p": 10})) } Ok(()) })), &mut t)?;
                let (p, a) = (self.clone(), all.clone()); w.add_ContentLoading(&ContentLoadingEventHandler::create(Box::new(move |w, _| { let u = w.map(|w| get(|x| w.Source(x))).unwrap_or_default(); a.say(p.id, "start", json!({"url": u})); Ok(()) })), &mut t)?;
                let (p, a) = (self.clone(), all.clone()); w.add_SourceChanged(&SourceChangedEventHandler::create(Box::new(move |w, _| { let u = w.map(|w| get(|x| w.Source(x))).unwrap_or_default(); a.say(p.id, "url", json!({"url": u})); Ok(()) })), &mut t)?;
                let (p, a) = (self.clone(), all.clone()); w.add_HistoryChanged(&HistoryChangedEventHandler::create(Box::new(move |_, _| { p.cdp_ask(&a, "Page.getNavigationHistory", json!({}), Value::Null, |v| json!({"at": v["currentIndex"], "list": v["entries"].as_array().into_iter().flatten().map(|e| json!([e["url"], e["title"], e["id"]])).collect::<Vec<_>>()})); Ok(()) })), &mut t)?;
                let (p, a) = (self.clone(), all.clone()); w.add_DocumentTitleChanged(&DocumentTitleChangedEventHandler::create(Box::new(move |w, _| { let u = w.map(|w| get(|x| w.DocumentTitle(x))).unwrap_or_default(); a.say(p.id, "title", json!({"title": u})); Ok(()) })), &mut t)?;
                let (p, a) = (self.clone(), all.clone()); w.add_NavigationCompleted(&NavigationCompletedEventHandler::create(Box::new(move |w, e| { let (Some(w), Some(e)) = (w, e) else { return Ok(()) }; let mut ok = BOOL(0); e.IsSuccess(&mut ok)?; let mut st = COREWEBVIEW2_WEB_ERROR_STATUS(0); e.WebErrorStatus(&mut st)?; let mut http = 0; if let Ok(x) = e.cast::<ICoreWebView2NavigationCompletedEventArgs2>() { let _ = x.HttpStatusCode(&mut http); } if http == 407 { return Ok(()) } p.s.borrow_mut().own = false; a.say(p.id, "done", json!({"url": get(|x| w.Source(x)), "ok": ok.as_bool(), "why": st.0, "http": http, "asked": p.s.borrow().main})); Ok(()) })), &mut t)?;
                if let Ok(w2) = w.cast::<ICoreWebView2_2>() { let (p, a) = (self.clone(), all.clone()); w2.add_DOMContentLoaded(&DOMContentLoadedEventHandler::create(Box::new(move |_, _| { a.say(p.id, "progress", json!({"p": 70})); Ok(()) })), &mut t)?; }
                let (p, a) = (self.clone(), all.clone()); w.add_WebMessageReceived(&WebMessageReceivedEventHandler::create(Box::new(move |_, e| { let Some(e) = e else { return Ok(()) }; if let Ok(v) = serde_json::from_str::<Value>(&get(|x| e.WebMessageAsJson(x))) { if v.is_object() { a.say(p.id, "page", json!({"v": v})) } } Ok(()) })), &mut t)?;
                let (p, a) = (self.clone(), all.clone()); w.add_ScriptDialogOpening(&ScriptDialogOpeningEventHandler::create(Box::new(move |_, e| {
                    let Some(e) = e else { return Ok(()) }; let mut k = COREWEBVIEW2_SCRIPT_DIALOG_KIND(0); e.Kind(&mut k)?; let (m, d, u) = (get(|x| e.Message(x)), get(|x| e.DefaultText(x)), get(|x| e.Uri(x))); let n = p.keep(Ask::Dialog(e.clone(), e.GetDeferral()?));
                    if k == COREWEBVIEW2_SCRIPT_DIALOG_KIND_PROMPT && m == "\u{1}droid" { a.say(p.id, "call", json!({"k": n, "a": d})) } else { a.say(p.id, "dialog", json!({"k": n, "kind": k.0, "text": m, "def": d, "url": u})) } Ok(())
                })), &mut t)?;
                let (p, a) = (self.clone(), all.clone()); w.add_PermissionRequested(&PermissionRequestedEventHandler::create(Box::new(move |_, e| { let Some(e) = e else { return Ok(()) }; let mut k = COREWEBVIEW2_PERMISSION_KIND(0); e.PermissionKind(&mut k)?; let d = e.GetDeferral()?; let u = get(|x| e.Uri(x)); let n = p.keep(Ask::Perm(e.clone(), d)); a.say(p.id, "perm", json!({"k": n, "kind": k.0, "url": u})); Ok(()) })), &mut t)?;
                let (p, a) = (self.clone(), all.clone()); w.add_NewWindowRequested(&NewWindowRequestedEventHandler::create(Box::new(move |_, e| { let Some(e) = e else { return Ok(()) }; e.SetHandled(true)?; let mut b = BOOL(0); e.IsUserInitiated(&mut b)?; a.say(p.id, "popup", json!({"url": get(|x| e.Uri(x)), "user": b.as_bool()})); Ok(()) })), &mut t)?;
                let (p, a) = (self.clone(), all.clone()); w.add_WindowCloseRequested(&WindowCloseRequestedEventHandler::create(Box::new(move |_, _| { a.say(p.id, "bye", json!({})); Ok(()) })), &mut t)?;
                let (p, a) = (self.clone(), all.clone()); w.add_ProcessFailed(&ProcessFailedEventHandler::create(Box::new(move |_, e| { let mut k = COREWEBVIEW2_PROCESS_FAILED_KIND(0); if let Some(e) = e { e.ProcessFailedKind(&mut k)?; } eprintln!("страница: процесс Edge упал ({})", k.0); if k == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED || k == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED { a.say(p.id, "gone", json!({})) } Ok(()) })), &mut t)?;
                if let Ok(x) = w.cast::<ICoreWebView2_4>() { let (p, a) = (self.clone(), all.clone()); x.add_DownloadStarting(&DownloadStartingEventHandler::create(Box::new(move |_, e| { let Some(e) = e else { return Ok(()) }; e.SetCancel(true)?; e.SetHandled(true)?; let d = e.DownloadOperation()?; let mut n = 0i64; let _ = d.TotalBytesToReceive(&mut n); a.say(p.id, "load", json!({"url": get(|x| d.Uri(x)), "mime": get(|x| d.MimeType(x)), "disp": get(|x| d.ContentDisposition(x)), "size": n})); Ok(()) })), &mut t)?; }
                if let Ok(x) = w.cast::<ICoreWebView2_10>() { let (p, a) = (self.clone(), all.clone()); x.add_BasicAuthenticationRequested(&BasicAuthenticationRequestedEventHandler::create(Box::new(move |_, e| {
                    let Some(e) = e else { return Ok(()) }; let u = get(|x| e.Uri(x)); let ch = get(|x| e.Challenge(x));
                    // пароль прокси знает только посредник: приложению и странице его не говорим
                    if a.proxy.0 > 0 && u.strip_suffix('/').unwrap_or(&u) == format!("http://127.0.0.1:{}", a.proxy.0) { let r = e.Response()?; r.SetUserName(&HSTRING::from(&a.proxy.1))?; r.SetPassword(&HSTRING::from(&a.proxy.2))?; p.s.borrow_mut().again = true; return Ok(()) }
                    let d = e.GetDeferral()?; let n = p.keep(Ask::Auth(e.clone(), d)); a.say(p.id, "auth", json!({"k": n, "url": u, "ask": ch})); Ok(())
                })), &mut t)?; }
                if let Ok(x) = w.cast::<ICoreWebView2_14>() { let (p, a) = (self.clone(), all.clone()); x.add_ServerCertificateErrorDetected(&ServerCertificateErrorDetectedEventHandler::create(Box::new(move |_, e| {
                    let Some(e) = e else { return Ok(()) }; let c = e.ServerCertificate()?; let mut st = COREWEBVIEW2_WEB_ERROR_STATUS(0); e.ErrorStatus(&mut st)?; let mut v = vec![get(|x| c.ToPemEncoding(x))]; if let Ok(l) = c.PemEncodedIssuerCertificateChain() { let mut n = 0; l.Count(&mut n)?; for i in 0..n { v.push(get(|x| l.GetValueAtIndex(i, x))) } }
                    let u = get(|x| e.RequestUri(x)); let d = e.GetDeferral()?; let n = p.keep(Ask::Cert(e.clone(), d)); a.say(p.id, "cert", json!({"k": n, "url": u, "why": st.0, "chain": v})); Ok(())
                })), &mut t)?; }
                if let Ok(x) = w.cast::<ICoreWebView2_18>() { let (p, a) = (self.clone(), all.clone()); x.add_LaunchingExternalUriScheme(&LaunchingExternalUriSchemeEventHandler::create(Box::new(move |_, e| { let Some(e) = e else { return Ok(()) }; e.SetCancel(true)?; a.say(p.id, "alien", json!({"url": get(|x| e.Uri(x))})); Ok(()) })), &mut t)?; }
                self.script(all, ""); let q = { let mut s = self.s.borrow_mut(); s.busy -= 1; s.busy == 0 }; if q { self.go(all) } Ok(())
            }
        }
        fn ua(&self, ua: &str) {
            let v = ua.split("Chrome/").nth(1).and_then(|x| x.split([' ', '.']).next()).unwrap_or("120"); let model = ua.split("; ").nth(2).and_then(|x| x.split([')', ';']).next()).map(|x| x.split(" Build").next().unwrap_or(x)).unwrap_or("");
            self.cdp("Emulation.setUserAgentOverride", json!({"userAgent": ua, "acceptLanguage": "ru-RU,ru;q=0.9,en;q=0.8", "platform": "Linux armv8l", "userAgentMetadata": {"platform": "Android", "platformVersion": "11", "architecture": "", "model": model, "mobile": true, "brands": [{"brand": "Android WebView", "version": v}, {"brand": "Chromium", "version": v}, {"brand": "Not?A_Brand", "version": "24"}]}}));
        }
        fn fetch(&self, all: bool) { self.s.borrow_mut().every = all; self.cdp("Fetch.enable", json!({"patterns": if all { json!([{"urlPattern": "*"}]) } else { json!([{"urlPattern": "*", "resourceType": "Document"}]) }})) }
        /// Сценарий, который страница получает до своих: сообщения о прокрутке и методы приложения. Пока не встал — страницы не открываем.
        fn script(self: &Rc<Self>, all: &Rc<All>, more: &str) {
            let Some(w) = ({ let mut s = self.s.borrow_mut(); s.busy += 1; s.web.clone() }) else { return }; let old = std::mem::take(&mut self.s.borrow_mut().script); if !old.is_empty() { unsafe { let _ = w.RemoveScriptToExecuteOnDocumentCreated(&HSTRING::from(old)); } }
            let (p, a) = (self.clone(), all.clone()); let r = unsafe { w.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(format!("{BASE}\n{more}}})()")), &AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(move |_, id| { let go = { let mut s = p.s.borrow_mut(); s.script = id; s.busy -= 1; s.busy == 0 }; if go { p.go(&a) } Ok(()) }))) }; if r.is_err() { self.s.borrow_mut().busy -= 1; }
        }
        fn size(self: &Rc<Self>, all: &Rc<All>) -> Result<()> {
            let (ctl, v, (w, h), k) = { let s = self.s.borrow(); let (Some(c), Some(v)) = (s.ctl.clone(), s.host.clone()) else { return Ok(()) }; (c, v, (s.size.0.clamp(1, 8192), s.size.1.clamp(1, 8192)), s.scale) };
            unsafe { ctl.cast::<ICoreWebView2Controller3>()?.SetRasterizationScale(k)?; ctl.cast::<ICoreWebView2Controller>()?.SetBounds(RECT { left: 0, top: 0, right: w, bottom: h })?; v.SetSize(Vector2 { X: w as f32, Y: h as f32 })?; }
            if self.s.borrow().cap.as_ref().is_some_and(|c| c.size == (w, h)) { return Ok(()) } self.s.borrow_mut().cap = None; if !self.s.borrow().shown { return Ok(()) }
            let g = all.gfx.borrow().clone().ok_or(Error::from(E_FAIL))?; let item = GraphicsCaptureItem::CreateFromVisual(&v)?; let pool = Direct3D11CaptureFramePool::Create(&g.rt, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, SizeInt32 { Width: w, Height: h })?;
            let (p, a) = (Rc::downgrade(self), Rc::downgrade(all)); let f = Same((p, a)); pool.FrameArrived(&TypedEventHandler::new(move |q: Ref<Direct3D11CaptureFramePool>, _| { let f = &f; if let (Some(p), Some(a), Some(q)) = (f.0.0.upgrade(), f.0.1.upgrade(), q.as_ref()) { if let Ok(x) = q.TryGetNextFrame() { p.frame(&a, x) } } Ok(()) }))?;
            let ses = pool.CreateCaptureSession(&item)?; let _ = ses.SetIsCursorCaptureEnabled(false); let n = (w * h * 4) as usize * 2;
            unsafe {
                let map = CreateFileMappingW(INVALID_HANDLE_VALUE, None, PAGE_READWRITE, 0, n as u32, None)?; let view = MapViewOfFile(map, FILE_MAP_ALL_ACCESS, 0, 0, n).Value as *mut u8; if view.is_null() { let _ = CloseHandle(map); return Err(Error::from_thread()) }
                let mut his = HANDLE::default(); if all.pid != 0 { let pr = OpenProcess(PROCESS_DUP_HANDLE, false, all.pid)?; let r = DuplicateHandle(GetCurrentProcess(), map, pr, &mut his, FILE_MAP_READ.0, false, DUPLICATE_HANDLE_OPTIONS(0)); let _ = CloseHandle(pr); r?; }
                self.s.borrow_mut().cap = Some(Cap { pool, ses: ses.clone(), size: (w, h), stage: None, map, view, n: 0, away: false, last: None, same: 0, rest: None }); all.say(self.id, "mem", json!({"h": his.0 as u64, "w": w, "h2": h}));
            } ses.StartCapture()
        }
        /// Кадр готов. Прошлый ещё не забрали — подождёт, показываем всегда самый свежий.
        fn frame(&self, all: &Rc<All>, f: Direct3D11CaptureFrame) {
            let mut s = self.s.borrow_mut(); let Some(c) = &mut s.cap else { return }; if c.away || c.rest.is_some() { c.last = Some(f); return } let Some(g) = all.gfx.borrow().clone() else { return };
            let r = (|| -> Result<bool> { unsafe {
                let z = f.ContentSize()?; let t: ID3D11Texture2D = f.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?.GetInterface()?; let mut d = D3D11_TEXTURE2D_DESC::default(); t.GetDesc(&mut d); if (z.Width, z.Height) != c.size || (d.Width as i32, d.Height as i32) != c.size { return Ok(false) }
                if c.stage.is_none() { d.Usage = D3D11_USAGE_STAGING; d.BindFlags = 0; d.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32; d.MiscFlags = 0; g.dev.CreateTexture2D(&d, None, Some(&mut c.stage))?; } let st = c.stage.as_ref().unwrap(); g.ctx.CopyResource(st, &t);
                let mut m = D3D11_MAPPED_SUBRESOURCE::default(); g.ctx.Map(st, 0, D3D11_MAP_READ, 0, Some(&mut m))?; let row = c.size.0 as usize * 4; let (a, b) = (c.n as usize & 1, c.n as usize + 1 & 1); let half = row * c.size.1 as usize;
                let line = |y: usize| std::slice::from_raw_parts((m.pData as *const u8).add(y * m.RowPitch as usize), row); let same = c.n > 0 && (0..c.size.1 as usize).all(|y| line(y) == std::slice::from_raw_parts(c.view.add(a * half + y * row), row));
                if !same { c.n += 1; for y in 0..c.size.1 as usize { std::ptr::copy_nonoverlapping(line(y).as_ptr(), c.view.add(b * half + y * row), row) } } g.ctx.Unmap(st, 0);
                // Edge шлёт кадры с частотой монитора и тогда, когда на странице ничего не меняется: чем дольше покой, тем реже смотрим
                if same { c.same += 1; if c.same > 2 { let ms = (4u32 << c.same.min(6) >> 1).min(40); c.rest = Some(Instant::now() + Duration::from_millis(ms as u64)); SetTimer(None, 0, ms, None); } } else { c.same = 0 } Ok(!same)
            } })(); let _ = f.Close();
            match r { Ok(true) => { c.away = true; let n = c.n; drop(s); all.say(self.id, "frame", json!({"n": n})) } Ok(false) => {} Err(e) => eprintln!("страница: кадр: {e}") }
        }
        /// Время покоя вышло (`now` — не ждать: человек что-то делает) — посмотреть последний кадр.
        fn look(&self, all: &Rc<All>, now: bool) { let f = { let mut s = self.s.borrow_mut(); let Some(c) = &mut s.cap else { return }; if now { c.same = 0 } let Some(t) = c.rest else { return }; if !now && t > Instant::now() { return } c.rest = None; if c.away { return } c.last.take() }; if let Some(f) = f { self.frame(all, f) } }
        fn paused(self: &Rc<Self>, all: &Rc<All>, v: Value) {
            let rid = v["requestId"].as_str().unwrap_or("").to_string(); let doc = v["resourceType"] == "Document"; let r = &v["request"]; let url = r["url"].as_str().unwrap_or(""); let mut s = self.s.borrow_mut(); let first = v["redirectedRequestId"].is_null();
            if doc && first { if let Some((u, h)) = s.html.take_if(|h| url.trim_end_matches('/') == h.0.trim_end_matches('/')) { drop(s); let _ = u; self.cdp("Fetch.fulfillRequest", json!({"requestId": rid, "responseCode": 200, "responseHeaders": [{"name": "Content-Type", "value": "text/html; charset=utf-8"}], "body": b64(h.as_bytes())})); return } }
            let mut own = doc && first && std::mem::take(&mut s.own); if doc && std::mem::take(&mut s.again) && s.main == url { own = s.was } if doc { s.was = own; s.main = url.into(); } let every = s.every; if !doc && !every { drop(s); self.cdp("Fetch.continueRequest", json!({"requestId": rid})); return }
            s.next += 1; let k = s.next; s.asks.insert(k, Ask::Fetch(rid)); drop(s); all.say(self.id, "fetch", json!({"k": k, "url": url, "method": r["method"], "headers": r["headers"], "doc": doc, "own": own, "again": !first, "frame": v["frameId"]}));
        }
        fn go(self: &Rc<Self>, all: &Rc<All>) { loop { let v = { let mut s = self.s.borrow_mut(); if s.busy > 0 { return } match s.queue.pop_front() { Some(v) => v, None => return } }; self.make(all, v) } }
        fn ask(self: &Rc<Self>, all: &Rc<All>, v: Value) {
            // ответы и ввод не ждут очереди: за ними стоит сама страница
            match v["op"].as_str().unwrap_or("") {
                "reply" => self.reply(v),
                "ack" => { let l = { let mut s = self.s.borrow_mut(); s.cap.as_mut().and_then(|c| { c.away = false; if c.rest.is_some() { None } else { c.last.take() } }) }; if let Some(f) = l { self.frame(all, f) } }
                "close" => { let (c, asks) = { let mut s = self.s.borrow_mut(); s.closed = true; s.cap = None; s.web = None; s.host = None; (s.ctl.take(), std::mem::take(&mut s.asks)) }; drop(asks); if let Some(c) = c.and_then(|c| c.cast::<ICoreWebView2Controller>().ok()) { unsafe { let _ = c.Close(); } } all.pages.borrow_mut().remove(&self.id); }
                _ => { self.look(all, true); self.s.borrow_mut().queue.push_back(v); self.go(all) }
            }
        }
        /// Приложение согласно пустить страницу к камере, микрофону или месту. Последнее слово — за человеком: спрашивает его сама
        /// программа, вне песочницы. Остальное (буфер обмена, уведомления, шрифты…) страницам не даём вовсе.
        fn person(&self, e: ICoreWebView2PermissionRequestedEventArgs, d: ICoreWebView2Deferral) -> Result<()> {
            let mut k = COREWEBVIEW2_PERMISSION_KIND(0); unsafe { e.PermissionKind(&mut k)?; } let u = get(|x| unsafe { e.Uri(x) }); let host = u.split('/').nth(2).unwrap_or("").to_string();
            let what = match k { COREWEBVIEW2_PERMISSION_KIND_CAMERA => "камере", COREWEBVIEW2_PERMISSION_KIND_MICROPHONE => "микрофону", COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION => "местоположению", _ => return permit(&e, &d, false) }; let key = k.0;
            let mut s = self.s.borrow_mut(); if host.is_empty() || DENIED.lock().unwrap().contains(&key) || ASKING.swap(true, SeqCst) { drop(s); return permit(&e, &d, false) }
            let (got, tid) = (Arc::new(AtomicU8::new(0)), unsafe { GetCurrentThreadId() }); s.human.push((Ask::Perm(e, d), got.clone()));
            std::thread::spawn(move || unsafe { let r = MessageBoxW(None, &HSTRING::from(format!("{} просит доступ к {what} этого компьютера.\n\nПросьба пришла со страницы {host}, но показывает её и может изменить само приложение.\n\nРазрешить?", WHO.get().map_or("Приложение", |x| x))), w!("Доступ для страницы"), MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2 | MB_TOPMOST | MB_SETFOREGROUND); if r != IDYES { DENIED.lock().unwrap().push(key) } ASKING.store(false, SeqCst); got.store(if r == IDYES { 1 } else { 2 }, SeqCst); let _ = PostThreadMessageW(tid, WM_NULL, WPARAM(0), LPARAM(0)); }); Ok(())
        }
        /// Раздать ответы человека.
        fn settle(&self) {
            loop { let mut s = self.s.borrow_mut(); let Some(i) = s.human.iter().position(|x| x.1.load(SeqCst) > 0) else { return }; let (a, got) = s.human.remove(i); let yes = got.load(SeqCst) == 1; drop(s); if let Ask::Perm(e, d) = a { let _ = permit(&e, &d, yes); } }
        }
        fn reply(&self, v: Value) {
            let Some(a) = self.s.borrow_mut().asks.remove(&v["k"].as_i64().unwrap_or(0)) else { return }; let yes = v["ok"] == true;
            let r = (|| -> Result<()> { unsafe { match a {
                Ask::Fetch(id) => { match v["do"].as_str() {
                    Some("fail") => self.cdp("Fetch.failRequest", json!({"requestId": id, "errorReason": "Aborted"})),
                    Some("give") => self.cdp("Fetch.fulfillRequest", json!({"requestId": id, "responseCode": v["code"].as_i64().unwrap_or(200), "responseHeaders": v["headers"].as_object().into_iter().flatten().map(|(k, x)| json!({"name": k, "value": x})).collect::<Vec<_>>(), "body": v["body"]})),
                    _ => self.cdp("Fetch.continueRequest", json!({"requestId": id})) } }
                Ask::Dialog(e, d) => { if let Some(t) = v["text"].as_str() { e.SetResultText(&HSTRING::from(t))?; } if yes { e.Accept()?; } d.Complete()?; }
                Ask::Cert(e, d) => { e.SetAction(if yes { COREWEBVIEW2_SERVER_CERTIFICATE_ERROR_ACTION_ALWAYS_ALLOW } else { COREWEBVIEW2_SERVER_CERTIFICATE_ERROR_ACTION_CANCEL })?; d.Complete()?; }
                Ask::Perm(e, d) => { if yes { self.person(e, d)? } else { permit(&e, &d, false)? } }
                Ask::Auth(e, d) => { if yes { let r = e.Response()?; r.SetUserName(&s(&v["user"]))?; r.SetPassword(&s(&v["pass"]))?; } else { e.SetCancel(true)?; } d.Complete()?; }
            } } Ok(()) })(); if let Err(e) = r { eprintln!("страница: ответ: {e}") }
        }
        /// Странице нужен файл: спросить у неё, какой (`accept`), и сказать приложению.
        fn wants(self: &Rc<Self>, all: &Rc<All>, v: Value) {
            let Some(node) = v["backendNodeId"].as_i64() else { return }; let many = v["mode"] == "selectMultiple"; let Some(w) = self.s.borrow().web.clone() else { return }; let (a, id) = (all.clone(), self.id);
            let r = unsafe { w.CallDevToolsProtocolMethod(w!("DOM.describeNode"), &HSTRING::from(json!({"backendNodeId": node}).to_string()), &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |_, j| {
                let j: Value = serde_json::from_str(&j).unwrap_or(Value::Null); let l: Vec<&str> = j["node"]["attributes"].as_array().into_iter().flatten().filter_map(|x| x.as_str()).collect(); let at = |n: &str| l.chunks(2).find(|c| c[0] == n).map(|c| c.get(1).copied().unwrap_or(""));
                a.say(id, "files", json!({"node": node, "many": many, "accept": at("accept").unwrap_or(""), "capture": at("capture").is_some()})); Ok(())
            }))) }; if let Err(e) = r { eprintln!("страница: файл: {e}") }
        }
        fn make(self: &Rc<Self>, all: &Rc<All>, v: Value) {
            let op = v["op"].as_str().unwrap_or("").to_string(); let r = (|| -> Result<()> { unsafe {
                let Some(w) = self.s.borrow().web.clone() else { return Ok(()) }; let ctl = || -> Result<ICoreWebView2Controller> { self.s.borrow().ctl.as_ref().ok_or(Error::from(E_FAIL))?.cast() };
                match op.as_str() {
                    "url" | "post" => {
                        let u = v["url"].as_str().unwrap_or(""); if !may(u) { all.say(self.id, "done", json!({"url": u, "asked": u, "ok": false, "why": 0, "http": 0})); return Ok(()) } self.s.borrow_mut().own = v["own"] != false; let head: String = v["headers"].as_object().into_iter().flatten().filter_map(|(k, x)| { let x = x.as_str()?; (!k.contains(['\r', '\n', ':']) && !x.contains(['\r', '\n'])).then(|| format!("{k}: {x}\r\n")) }).collect();
                        if op == "url" && head.is_empty() { w.Navigate(&HSTRING::from(u))? } else { let e: ICoreWebView2Environment2 = match &*all.env.borrow() { Env::Ok(e) => e.cast()?, _ => return Ok(()) }; let b = unb64(v["body"].as_str().unwrap_or("")); let st = if op == "post" { SHCreateMemStream(Some(&b)) } else { None }; let q = e.CreateWebResourceRequest(&HSTRING::from(u), if op == "post" { w!("POST") } else { w!("GET") }, st.as_ref(), &HSTRING::from(head))?; w.cast::<ICoreWebView2_2>()?.NavigateWithWebResourceRequest(&q)? }
                    }
                    "html" => { let (b, h) = (v["base"].as_str().unwrap_or(""), v["data"].as_str().unwrap_or("")); if b.starts_with("http") && may(b) { { let mut s = self.s.borrow_mut(); s.html = Some((b.split('#').next().unwrap_or(b).into(), h.into())); } w.Navigate(&HSTRING::from(b))? } else { w.NavigateToString(&HSTRING::from(h))? } }
                    "js" => { let (a, id, k) = (all.clone(), self.id, v["k"].clone()); w.ExecuteScript(&s(&v["code"]), &ExecuteScriptCompletedHandler::create(Box::new(move |_, r| { if k.is_i64() { a.say(id, "js", json!({"k": k, "v": r})) } Ok(()) })))? }
                    "iface" => self.script(all, v["code"].as_str().unwrap_or("")),
                    "size" => { { let mut s = self.s.borrow_mut(); s.size = (v["w"].as_i64().unwrap_or(1) as i32, v["h"].as_i64().unwrap_or(1) as i32); s.scale = v["scale"].as_f64().unwrap_or(2.); } self.size(all)? }
                    "show" => { let on = v["on"] == true; { let mut s = self.s.borrow_mut(); s.shown = on; if !on { s.cap = None } } ctl()?.SetIsVisible(on)?; if on { self.size(all)? } if let Ok(x) = w.cast::<ICoreWebView2_3>() { if on { let _ = x.Resume(); } } }
                    "scripts" => w.Settings()?.SetIsScriptEnabled(v["on"] == true)?, "wide" => self.cdp("Emulation.setDeviceMetricsOverride", json!({"width": 0, "height": 0, "deviceScaleFactor": 0, "mobile": v["on"] == true})), "every" => self.fetch(v["on"] == true), "ua" => self.ua(v["ua"].as_str().unwrap_or("")),
                    "touch" => self.cdp("Input.dispatchTouchEvent", json!({"type": v["type"], "touchPoints": v["pts"]})), "wheel" => self.cdp("Input.dispatchMouseEvent", json!({"type": "mouseWheel", "x": v["x"], "y": v["y"], "deltaX": v["dx"], "deltaY": v["dy"]})),
                    "files" => { let l: Vec<String> = v["paths"].as_array().into_iter().flatten().filter_map(|p| lend(&all.dir, p.as_str()?).inspect_err(|e| eprintln!("страница: файл: {e}")).ok()).collect(); if !l.is_empty() { self.cdp("DOM.setFileInputFiles", json!({"files": l, "backendNodeId": v["node"]})) } }
                    "text" => self.cdp("Input.insertText", json!({"text": v["text"]})),
                    "key" => for t in ["rawKeyDown", "char", "keyUp"] { if t == "char" && v["text"].is_null() { continue } let mut k = json!({"type": if t == "rawKeyDown" && !v["text"].is_null() { "keyDown" } else { t }, "key": v["key"], "code": v["key"], "windowsVirtualKeyCode": v["vk"], "modifiers": v["mod"].as_i64().unwrap_or(0)}); if t == "char" { continue } if t == "rawKeyDown" && !v["text"].is_null() { k["text"] = v["text"].clone(); } self.cdp("Input.dispatchKeyEvent", k) },
                    "back" => { self.s.borrow_mut().own = true; self.cdp("Page.navigateToHistoryEntry", json!({"entryId": v["entry"]})) } "clear" => self.cdp("Page.resetNavigationHistory", json!({})),
                    "reload" => { self.s.borrow_mut().own = true; w.Reload()? } "stop" => w.Stop()?, "cache" => self.cdp("Network.clearBrowserCache", json!({})), "focus" => ctl()?.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC)?,
                    "cookies" => self.cdp_ask(all, "Network.getCookies", json!({"urls": [v["url"]]}), v["k"].clone(), |v| v["cookies"].clone()), "cookie" => self.cdp_ask(all, "Network.setCookie", v["v"].clone(), v["k"].clone(), |v| v["success"].clone()), "uncookie" => self.cdp_ask(all, "Network.clearBrowserCookies", json!({}), v["k"].clone(), |_| true.into()),
                    "wipe" => self.cdp("Storage.clearDataForOrigin", json!({"origin": v["origin"].as_str().unwrap_or("*"), "storageTypes": "local_storage,indexeddb,websql,cache_storage,service_workers"})),
                    "bg" => { let c = v["color"].as_i64().unwrap_or(-1) as u32; let a = (c >> 24) as u8; ctl()?.cast::<ICoreWebView2Controller2>()?.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR { A: if a == 0 { 0 } else { 255 }, R: (c >> 16) as u8, G: (c >> 8) as u8, B: c as u8 })? }
                    _ => {}
                } } Ok(()) })(); if let Err(e) = r { eprintln!("страница: {op}: {e}"); if v["k"].is_i64() { all.say(self.id, "res", json!({"k": v["k"], "v": null})) } }
        }
    }
    /// Обработчик кадров зовётся на том же потоке (очередь у него своя), а `Send` требует только сигнатура.
    struct Same<T>(T); unsafe impl<T> Send for Same<T> {}
    fn b64(b: &[u8]) -> String { const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"; let mut o = String::with_capacity(b.len() * 4 / 3 + 4); for c in b.chunks(3) { let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32; for i in 0..4 { o.push(if i <= c.len() { T[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' }) } } o }
    fn unb64(s: &str) -> Vec<u8> { let (mut o, mut n, mut k) = (vec![], 0u32, 0); for c in s.bytes() { let v = match c { b'A'..=b'Z' => c - b'A', b'a'..=b'z' => c - b'a' + 26, b'0'..=b'9' => c - b'0' + 52, b'+' => 62, b'/' => 63, _ => continue }; n = n << 6 | v as u32; k += 6; if k >= 8 { k -= 8; o.push((n >> k) as u8) } } o }
}
