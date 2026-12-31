//! Настройки машины и запуск.
use crate::{class, gc, heap, interp, jmethod, natives, posix, thread::*};
use std::sync::OnceLock;

pub struct Config {
    /// Файлы системных классов на компьютере и их имена внутри Android.
    pub boot: Vec<String>,
    pub boot_names: Vec<String>,
    pub class_path: String,
    pub lib_path: String,
    pub env: Vec<(String, String)>,
    pub properties: Vec<String>,
    pub uid: u32,
    pub max_heap: u64,
}
static CONFIG: OnceLock<Config> = OnceLock::new();
pub fn config() -> &'static Config { CONFIG.get().expect("машина не запущена") }

/// Файлы /proc, которые читают библиотеки Java и приложения.
pub fn proc_file(p: &str) -> Option<Vec<u8>> {
    let rest = p.strip_prefix("/proc/")?;
    let rest = rest.strip_prefix("self/").or_else(|| rest.strip_prefix(&format!("{}/", std::process::id()))).unwrap_or(rest);
    Some(match rest {
        "cmdline" => b"app_process64\0".to_vec(),
        "meminfo" => b"MemTotal:        4038920 kB\nMemFree:          812344 kB\nMemAvailable:    2212344 kB\nBuffers:            4096 kB\nCached:          1200000 kB\n".to_vec(),
        "maps" => crate::arm::mem::maps().into_bytes(),
        "stat" => b"cpu  0 0 0 0 0 0 0 0 0 0\n".to_vec(),
        "status" => format!("Name:\tapp_process64\nState:\tR (running)\nPid:\t{}\nTracerPid:\t0\nThreads:\t{}\n", std::process::id(), threads().len()).into_bytes(),
        _ => return None,
    })
}

pub fn exit(code: i32) -> ! {
    use std::io::Write;
    let _ = std::io::stdout().flush();
    if std::env::var_os("WR_STATS").is_some() { stats(); }
    std::process::exit(code)
}
pub fn stats() {
    crate::jit::stats();
    let (mut n, mut m) = (0, 0);
    class::each_class(|c| { n += 1; m += c.methods.len(); });
    eprintln!("память {} МБ (пик), куча жива {} КБ + новое {} КБ, классов {n}, методов {m}, сборок {} за {} мс", crate::os::rss() >> 20, heap::LIVE.load(std::sync::atomic::Ordering::Relaxed) >> 10, heap::SINCE_GC.load(std::sync::atomic::Ordering::Relaxed) >> 10,
        gc::COUNT.load(std::sync::atomic::Ordering::Relaxed), gc::NANOS.load(std::sync::atomic::Ordering::Relaxed) / 1_000_000);
}

/// Папка с linker64 и bionic; APK приложения.
static APK: OnceLock<String> = OnceLock::new();
const LIBS: &str = "/data/app/current/lib/arm64";
/// Библиотеки из APK лежат рядом с ним распакованными: одни на всех клиентов, для каждой версии свои.
pub fn app_libs(apk: &str) -> Option<std::path::PathBuf> {
    let z = crate::zip::Zip::open(apk).ok()?;
    // версия — по содержимому архива: имена, размеры и контрольные суммы
    let mut h = 0xcbf29ce484222325u64; for (n, e) in &z.entries { for b in n.iter().copied().chain(e.crc.to_le_bytes()).chain((e.size as u64).to_le_bytes()) { h = (h ^ b as u64).wrapping_mul(0x100000001b3); } }
    let dir = std::path::PathBuf::from(format!("{apk}.lib-{h:016x}")); if dir.is_dir() { return Some(dir) } let tmp = std::path::PathBuf::from(format!("{}.{}", dir.display(), std::process::id())); std::fs::create_dir_all(&tmp).ok()?;
    for (n, e) in &z.entries { if let Some(f) = std::str::from_utf8(n).ok().and_then(|n| n.strip_prefix("lib/arm64-v8a/")) { if !f.contains(['/', '\\', ':']) && f.ends_with(".so") { std::fs::write(tmp.join(f), z.read(e).ok()?).ok()?; } } }
    if std::fs::rename(&tmp, &dir).is_err() { let _ = std::fs::remove_dir_all(&tmp); } Some(dir)
}
/// Запустить bionic — при первой библиотеке приложения.
fn native() -> Result<(), String> {
    static R: OnceLock<Result<(), String>> = OnceLock::new();
    R.get_or_init(|| {
        let mut env = config().env.clone(); env.push(("LD_LIBRARY_PATH".into(), LIBS.into())); env.push(("PATH".into(), "/system/bin".into()));
        crate::arm::start(crate::arm::libs::all(), &natives::android::os::props(), &env)
    }).clone()
}
/// Нативные библиотеки приложения; системные уже встроены в движок.
pub fn load_library(t: &mut Thread, path: &str, loader: heap::Ref) -> Result<(), String> {
    let n = path.rsplit('/').next().unwrap_or(path);
    if matches!(n, "libjavacore.so" | "libopenjdk.so" | "libicu_jni.so" | "libandroid_runtime.so" | "libjavacrypto.so" | "libandroid.so" | "libmedia_jni.so" | "libstats_jni.so" | "libframework-connectivity-jni.so" | "libwebviewchromium_loader.so" | "libsoundpool.so" | "libexif_jni.so" | "librs_jni.so" | "libsqlite.so") { return Ok(()); }
    if APK.get().is_none() { return Err(format!("dlopen failed: library \"{n}\" not found")) }
    t.safe(native)?;
    crate::arm::jni::load(t, path, loader)
}

/// Поднять машину и сделать текущий поток главным.
pub fn start(c: Config) -> Result<&'static mut Thread, String> {
    let _ = CONFIG.set(c);
    if let Some(d) = APK.get().and_then(|a| app_libs(a)) { posix::mount_ro(LIBS, d); }
    heap::init();
    crate::jit::init();
    for b in &config().boot { class::add_boot(class::DexFile::open(b)?); }
    class::add_boot(vec![class::DexFile::new(include_bytes!("../support/support.dex"), "droid-support")?]);
    let t = Thread::attach();
    boot(t).map_err(|_| { let e = t.take_exception(); if e == 0 { "не запустилось".into() } else { natives::lang::stack_text(t, e) } })?;
    Ok(t)
}
fn boot(t: &mut Thread) -> R<()> {
    class::bootstrap(t)?;
    let k = class::known();
    // главный поток: объект нужен раньше, чем заработает Thread.currentThread()
    let o = t.new_object(k.thread)?;
    t.object = o;
    t.shared.object.store(o, std::sync::atomic::Ordering::Relaxed);
    let g = class::find_class(t, 0, b"Ljava/lang/ThreadGroup;")?;
    interp::init_class(t, g)?;
    let main: heap::Ref = heap::get(g.mirror(), g.field("mainThreadGroup", "Ljava/lang/ThreadGroup;").off());
    heap::put(o, k.thread.field("group", "Ljava/lang/ThreadGroup;").off(), main);
    heap::put(o, k.thread.field("priority", "I").off(), 5);
    let name = t.string("main")?;
    t.call(k.thread.method("<init>", "(Ljava/lang/ThreadGroup;Ljava/lang/String;IZ)V"), &[o, main, name, 5, 0])?;
    heap::put(o, k.thread.field("nativePeer", "J").off(), t.shared as *const _ as u64);
    for c in ["Ljava/lang/Class;", "Ljava/lang/String;", "Ljava/lang/System;", "Ljava/lang/ref/FinalizerReference;"] { let c = class::find_class(t, 0, c.as_bytes())?; interp::init_class(t, c)?; }
    let m = jmethod!(t, "Ljava/lang/Daemons;", "start", "()V");
    t.call(m, &[])?;
    let m = jmethod!(t, "Ljava/lang/ClassLoader;", "getSystemClassLoader", "()Ljava/lang/ClassLoader;");
    let l = t.call(m, &[])? as heap::Ref;
    heap::put(o, k.thread.field("contextClassLoader", "Ljava/lang/ClassLoader;").off(), l);
    Ok(())
}

/// Запустить `main(String[])`. Код возврата процесса.
pub fn run_main(t: &mut Thread, class: &str, args: &[String]) -> i32 {
    let r = (|| -> R<()> {
        let l: heap::Ref = heap::get(t.object, class::known().thread.field("contextClassLoader", "Ljava/lang/ClassLoader;").off());
        let c = class::find_class(t, l, &natives::lang::descriptor(class))?;
        interp::init_class(t, c)?;
        let Some(m) = c.find_method(class::sym(b"main"), class::sym(b"([Ljava/lang/String;)V")) else { return Err(t.throw("Ljava/lang/NoSuchMethodError;", &format!("no static method main in {class}"))) };
        let a = t.string_array(args)?;
        t.call(m, &[a])?;
        Ok(())
    })();
    let mut code = 0;
    if r.is_err() { code = 1; }
    if t.exception != 0 && std::env::var_os("WR_TRACE").is_some() { let e = t.exception; eprintln!("{}", natives::lang::stack_text(t, e)); }
    let _ = natives::lang::finish_thread(t);
    // ждать обычные потоки, как делает DestroyJavaVM
    let off = class::known().thread.field("daemon", "Z").off();
    while threads().iter().any(|s| s.id != t.id && { let o = s.object.load(std::sync::atomic::Ordering::Relaxed); o != 0 && heap::get::<u8>(o, off) == 0 }) { t.safe(|| std::thread::sleep(std::time::Duration::from_millis(2))); }
    if let Ok(c) = class::find_class(t, 0, b"Ljava/lang/Runtime;") { if let Ok(r) = t.call(c.method("getRuntime", "()Ljava/lang/Runtime;"), &[]) { let _ = t.call(c.method("exit", "(I)V"), &[r as u32, code as u32]); } }
    code
}

/// Настройки для запуска обычных программ Java, без приложения.
pub fn plain(boot_dir: &str, class_path: &str) -> Config {
    let names = ["core-oj", "core-libart", "core-icu4j", "okhttp", "bouncycastle", "apache-xml", "conscrypt"];
    let inside = |n: &str| match n { "core-icu4j" => "/apex/com.android.i18n/javalib/core-icu4j.jar".to_string(), "conscrypt" => "/apex/com.android.conscrypt/javalib/conscrypt.jar".into(), n => format!("/apex/com.android.art/javalib/{n}.jar") };
    let boot: Vec<String> = names.iter().map(|n| format!("{boot_dir}/{n}.jar")).collect();
    for n in names { posix::mount_ro(&inside(n), format!("{boot_dir}/{n}.jar")); }
    let boot_names = names.iter().map(|n| inside(n)).collect();
    posix::mount_ro("/apex/com.android.i18n/etc/icu", format!("{boot_dir}/icu"));
    posix::mount_ro("/apex/com.android.tzdata/etc", format!("{boot_dir}/tz"));
    let data = std::env::var("WR_DATA").map(Into::into).unwrap_or_else(|_| std::env::temp_dir().join("droid-data"));
    let _ = std::fs::create_dir_all(data.join("local/tmp"));
    posix::mount("/data", data);
    let env = [("ANDROID_ROOT", "/system"), ("ANDROID_DATA", "/data"), ("ANDROID_ART_ROOT", "/apex/com.android.art"), ("ANDROID_I18N_ROOT", "/apex/com.android.i18n"), ("ANDROID_TZDATA_ROOT", "/apex/com.android.tzdata"), ("PATH", "/system/bin")];
    Config {
        boot, boot_names, class_path: class_path.into(), lib_path: "/system/lib64".into(), env: env.iter().map(|x| (x.0.into(), x.1.into())).collect(),
        properties: vec![], uid: 10100, max_heap: 512 << 20,
    }
}

/// Библиотеки Java системы по порядку загрузки.
pub fn boot_jars() -> Vec<String> {
    let art = |n: &str| format!("/apex/com.android.art/javalib/{n}.jar");
    let sys = |n: &str| format!("/system/framework/{n}.jar");
    let apex = |a: &str, n: &str| format!("/apex/com.android.{a}/javalib/{n}.jar");
    let mut boot_names: Vec<String> = ["core-oj", "core-libart", "core-icu4j", "okhttp", "bouncycastle", "apache-xml"].map(art).into();
    boot_names.extend(["framework", "ext", "telephony-common", "voip-common", "ims-common", "framework-atb-backward-compatibility"].map(sys));
    boot_names.extend([("conscrypt", "conscrypt"), ("media", "updatable-media"), ("mediaprovider", "framework-mediaprovider"), ("os.statsd", "framework-statsd"), ("permission", "framework-permission"), ("sdkext", "framework-sdkextensions"), ("wifi", "framework-wifi"), ("tethering", "framework-tethering")].map(|(a, n)| apex(a, n)));
    boot_names
}
/// Настройки для приложения Android: `root` — папка с /system, /apex…, `data` — /data этого клиента.
pub fn android(root: &str, data: &str, apk: &str) -> Result<Config, String> {
    let read = |p: &str| std::fs::read_to_string(format!("{root}/{p}")).unwrap_or_default();
    use natives::android::os::{load_props, prop, set_prop};
    // своё важнее: первое значение побеждает
    for x in std::env::var("WR_PROPS").unwrap_or_default().split(';') { load_props(x); }
    load_props("ro.product.cpu.abi=arm64-v8a\nro.product.cpu.abilist=arm64-v8a\nro.product.cpu.abilist64=arm64-v8a\nro.product.cpu.abilist32=\nro.debuggable=0\nro.secure=1\nro.hardware=droid\nro.zygote=zygote64\nro.sf.lcd_density=320\nro.product.locale=ru-RU\npersist.sys.timezone=Europe/Moscow\nro.opengles.version=196608\nsys.boot_completed=1\ngsm.sim.operator.numeric=25001\ngsm.operator.iso-country=ru\nro.crypto.state=encrypted\npersist.sys.dalvik.vm.lib.2=libart.so\n");
    for f in ["system/build.prop", "system_ext/build.prop", "vendor/build.prop", "product/build.prop"] { load_props(&read(f)); }
    for k in ["brand", "device", "manufacturer", "model", "name"] {
        let full = format!("ro.product.{k}");
        if prop(&full).is_none() { if let Some(v) = ["product", "odm", "vendor", "system_ext", "system"].iter().find_map(|x| prop(&format!("ro.product.{x}.{k}"))) { set_prop(&full, &v); } }
    }
    if prop("ro.build.fingerprint").is_none() { let g = |k: &str| prop(k).unwrap_or_default(); set_prop("ro.build.fingerprint", &format!("{}/{}/{}:{}/{}/{}:{}/{}", g("ro.product.brand"), g("ro.product.name"), g("ro.product.device"), g("ro.build.version.release"), g("ro.build.id"), g("ro.build.version.incremental"), g("ro.build.type"), g("ro.build.tags"))); }
    // чего нет в списке, того для приложения не существует: остальной диск компьютера ему не виден
    let empty = std::path::Path::new(data).join(".root");
    let _ = std::fs::create_dir_all(&empty);
    posix::mount("/", &empty);
    let out = std::path::Path::new(data).join("out"); for d in [&out, &std::path::Path::new(data).join("in")] { let _ = std::fs::remove_dir_all(d); } let _ = std::fs::create_dir_all(&out); posix::mount("/out", &out);
    // номер устройства — свой у каждого клиента и не меняется
    if prop("droid.android_id").is_none() {
        let f = std::path::Path::new(data).join(".android_id"); let id = std::fs::read_to_string(&f).ok().filter(|s| s.len() == 16).unwrap_or_else(|| { let mut b = [0; 8]; posix::random(&mut b); let s: String = b.iter().map(|x| format!("{x:02x}")).collect(); let _ = std::fs::write(&f, &s); s }); set_prop("droid.android_id", &id);
    }
    for d in ["system", "apex", "product", "vendor", "system_ext"] { posix::mount_ro(&format!("/{d}"), format!("{root}/{d}")); }
    posix::mount_ro("/system/product", format!("{root}/product"));
    let _ = std::fs::create_dir_all(format!("{data}/media/0"));
    posix::mount("/data", data);
    posix::mount("/storage/emulated/0", format!("{data}/media/0"));
    posix::mount("/sdcard", format!("{data}/media/0"));
    posix::mount_ro("/data/app/current/base.apk", apk);
    let _ = APK.set(apk.into()); let _ = crate::zip::CACHE.set(format!("{root}/dex").into());
    let boot_names = boot_jars();
    let env = [("ANDROID_ROOT", "/system"), ("ANDROID_DATA", "/data"), ("ANDROID_STORAGE", "/storage"), ("EXTERNAL_STORAGE", "/sdcard"), ("ANDROID_ART_ROOT", "/apex/com.android.art"), ("ANDROID_I18N_ROOT", "/apex/com.android.i18n"), ("ANDROID_TZDATA_ROOT", "/apex/com.android.tzdata"), ("PATH", "/system/bin"), ("BOOTCLASSPATH", "")];
    Ok(Config {
        boot: boot_names.iter().map(|n| format!("{root}{n}")).collect(), env: env.iter().map(|x| (x.0.into(), if x.0 == "BOOTCLASSPATH" { boot_names.join(":") } else { x.1.into() })).collect(), boot_names,
        class_path: String::new(), lib_path: "/system/lib64".into(), properties: vec![], uid: 10100, max_heap: 512 << 20,
    })
}
pub use crate::natives::android::os::set_prop;
/// Без машины Java: только настройки (для проверки нативного кода отдельно).
pub fn bare() {
    let empty = std::env::temp_dir().join("droid-empty"); let _ = std::fs::create_dir_all(&empty); posix::mount_ro("/", empty);
    let mut c = plain("/", ""); c.boot.clear(); let _ = CONFIG.set(c); }
