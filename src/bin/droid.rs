//! Приложение: `droid -apk приложение.apk` (`WR_ROOT` — папка системы, `WR_DATA` — данные, `WR_WINDOW` — заголовок окна, `WR_HEADLESS` — без окна).
//! Запуск программы Java из DEX: `droid -cp программа.jar Класс [аргументы]`. Системные классы — в `WR_BOOT`.
use winroid::{posix, vm};

fn main() {
    let mut a = std::env::args().skip(1).peekable();
    if a.peek().is_some_and(|x| x == "-apk") { return apk(&a.nth(1).expect("-apk файл")); }
    if a.peek().is_some_and(|x| x == "-forget") { return winroid::jail::forget(&a.nth(1).unwrap_or_default()) }
    if a.peek().is_some_and(|x| x == "-host" || x == "-jail") { return hosted(a.next().as_deref() == Some("-jail")); }
    if a.peek().is_some_and(|x| x == "-unpack") {
        a.next(); let (Some(z), Some(r)) = (a.next(), a.next()) else { eprintln!("droid -unpack архив папка"); std::process::exit(2) }; let mut last = 101;
        let r = winroid::image::unpack(&z, &r, &mut |p| if p != last { last = p; println!("{{\"e\":\"progress\",\"p\":{p}}}") }); if let Err(e) = r { eprintln!("{e}"); std::process::exit(1) } return;
    }
    let mut cp = String::new();
    while let Some(x) = a.peek() { if x == "-cp" { a.next(); cp = a.next().expect("-cp файл"); } else { break; } }
    let class = a.next().expect("droid -cp программа.jar Класс [аргументы]");
    let args: Vec<String> = a.collect();
    let boot = std::env::var("WR_BOOT").expect("WR_BOOT — папка с системными jar");
    // главный поток системы получает маленький стек: работаем на своём
    std::thread::Builder::new().stack_size(winroid::thread::NATIVE_STACK * 4).spawn(move || {
        posix::set_cwd(&std::env::current_dir().unwrap().to_string_lossy());
        match vm::start(vm::plain(&boot, &cp)) {
            Ok(t) => { let c = vm::run_main(t, &class, &args); vm::exit(c) }
            Err(e) => { eprintln!("{e}"); std::process::exit(2) }
        }
    }).unwrap().join().unwrap();
}

fn apk(file: &str) {
    let root = std::env::var("WR_ROOT").expect("WR_ROOT — папка с системой");
    let data = std::env::var("WR_DATA").unwrap_or_else(|_| std::env::temp_dir().join("droid-data").to_string_lossy().into_owned());
    let name = std::path::Path::new(file).file_stem().unwrap_or_default().to_string_lossy().into_owned();
    go(root, data, file.into(), if std::env::var_os("WR_HEADLESS").is_some() { None } else { Some(std::env::var("WR_WINDOW").unwrap_or(name)) }, false)
}
/// Из программы-хозяина: настройки — первой строкой stdin (`host.rs`).
fn hosted(inside: bool) {
    let (line, v) = match winroid::host::setup() { Ok(v) => v, Err(e) => { eprintln!("{e}"); std::process::exit(2) } };
    // снаружи — проверить APK, разложить и запустить себя же в песочнице (`jail.rs`)
    if !inside { if let Err(e) = winroid::jail::ready(&v) { eprintln!("{e}"); std::process::exit(4) } winroid::jail::run(&line, &v) }
    winroid::host::start(); winroid::net::JAILED.store(cfg!(windows), std::sync::atomic::Ordering::SeqCst);
    let s = |k: &str| v[k].as_str().map(String::from);
    let (Some(root), Some(data), Some(apk)) = (s("root"), s("data"), s("apk")) else { eprintln!("нет root, data или apk"); std::process::exit(2) };
    for (k, x) in v["props"].as_object().into_iter().flatten() { if let Some(x) = x.as_str() { vm::set_prop(k, x) } }
    if let (Some(p), Some(u), Some(w)) = (v["proxy"]["port"].as_u64(), v["proxy"]["user"].as_str(), v["proxy"]["pass"].as_str()) { winroid::net::set_proxy(p as u16, u, w) }
    if let Some(k) = v["vault"].as_str() { let _ = winroid::host::VAULT.set((0..k.len() / 2).filter_map(|i| u8::from_str_radix(k.get(i * 2..i * 2 + 2)?, 16).ok()).collect()); }
    if let (Some(x), Some(y), Some(h)) = (v["place"]["x"].as_f64(), v["place"]["y"].as_f64(), v["place"]["height"].as_f64()) { let _ = winroid::window::PLACE.set((x as f32, y as f32, h as f32)); }
    if v["gpu"] == false { winroid::gpu::OFF.store(true, std::sync::atomic::Ordering::SeqCst) }
    go(root, data, apk, Some(s("title").unwrap_or_default()), true)
}
fn go(root: String, data: String, file: String, title: Option<String>, hosted: bool) {
    // `Thread.sleep(1)` и `wait(5)` в Android — это 1 и 5 мс, а Windows по умолчанию ждёт шагами до 15,6
    #[cfg(windows)] unsafe { windows_sys::Win32::Media::timeBeginPeriod(1); }
    let file = if hosted { file } else { std::fs::canonicalize(&file).unwrap_or_else(|e| { eprintln!("{file}: {e}"); std::process::exit(2) }).to_string_lossy().into_owned() };
    let _ = winroid::gpu::HOME.set(data.clone().into());
    let vm = std::thread::Builder::new().stack_size(winroid::thread::NATIVE_STACK * 4).spawn(move || {
        match vm::android(&root, &data, &file).and_then(vm::start) {
            Ok(t) => {
                winroid::screen::test_mode(720, 1280); if hosted { winroid::host::listen(); }
                let c = vm::run_main(t, "droid.App", &["/data/app/current/base.apk".into(), "/data/app/current/lib/arm64".into(), "arm64-v8a".into()]); vm::exit(c)
            }
            Err(e) => { eprintln!("{e}"); std::process::exit(2) }
        }
    }).unwrap();
    // окно живёт на главном потоке: так требуют и Windows, и мак
    match title { Some(t) => winroid::window::run(&t, 720, 1280), None => vm.join().unwrap() }
}
