//! `native библиотека.so… [-- функция аргументы]` — загрузить нативные библиотеки ARM64 и позвать функцию.
use winroid::{arm, posix, vm};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect(); let cut = a.iter().position(|x| x == "--").unwrap_or(a.len());
    vm::bare(); let t = std::time::Instant::now();
    let log = arm::add("__android_log_print", |g| { eprintln!("log {} {}", unsafe { arm::sys::cstr(g.cpu.x[1]) }, unsafe { arm::sys::cstr(g.cpu.x[2]) }); g.cpu.x[0] = 1; });
    let l = arm::elf::library(&arm::elf::Lib { name: "liblog.so", funcs: vec![("__android_log_print", log)], ..Default::default() });
    let props = vec![("ro.build.version.sdk".into(), "30".into()), ("ro.product.model".into(), "Pixel".into())];
    let mut libs = vec![("liblog.so".to_string(), l)]; if a.first().is_some_and(|x| x == "@net") { libs = arm::libs::all(); }
    arm::start(libs, &props, &[("PATH".into(), "/system/bin".into()), ("LD_LIBRARY_PATH".into(), "/lib".into())]).unwrap();
    eprintln!("bionic готов за {:?}", t.elapsed());
    // `native @net имя` — адреса имени и интерфейсы глазами libc
    if a.first().is_some_and(|x| x == "@net") {
        let c = arm::dlopen("libc.so").unwrap(); let g = arm::adopt(); let n = std::ffi::CString::new(a[1].as_str()).unwrap(); let mut out = [0u64; 1];
        let r = g.call(arm::dlsym(c, "getaddrinfo"), &[n.as_ptr() as u64, c"443".as_ptr() as u64, 0, out.as_mut_ptr() as u64], &[], &[]).0 as i32; println!("getaddrinfo = {r}"); let mut p = out[0];
        while p != 0 { unsafe { let w = p as *const u32; let ad = *((p + 32) as *const u64) as *const u8; println!("  семейство {} тип {} порт {} адрес {:?}", *w.add(1), *w.add(2), u16::from_be_bytes([*ad.add(2), *ad.add(3)]), std::slice::from_raw_parts(ad.add(4), 4)); p = *((p + 40) as *const u64); } }
        let r = g.call(arm::dlsym(c, "getifaddrs"), &[out.as_mut_ptr() as u64], &[], &[]).0 as i32; println!("getifaddrs = {r}"); let mut p = out[0];
        while p != 0 { unsafe { let q = p as *const u64; let ad = *q.add(3) as *const u8; println!("  {} флаги {:x} семейство {}", arm::sys::cstr(*q.add(1)), *q.add(2) as u32, if ad.is_null() { 0 } else { *ad }); p = *q; } } return
    }
    let mut last = 0;
    for f in &a[..cut] { let p = std::fs::canonicalize(f).unwrap(); posix::mount("/lib", p.parent().unwrap()); let t = std::time::Instant::now(); match arm::dlopen(&format!("/lib/{}", p.file_name().unwrap().to_str().unwrap())) { Ok(h) => { last = h; println!("{f}: {h:x} за {:?}", t.elapsed()) } Err(e) => println!("{f}: {e}") } }
    if cut < a.len() { let f = arm::dlsym(last, &a[cut + 1]); let v: Vec<Vec<u8>> = a[cut + 2..].iter().map(|x| { let mut b = x.clone().into_bytes(); b.push(0); b }).collect();
        let args: Vec<u64> = a[cut + 2..].iter().zip(&v).map(|(x, b)| x.parse().unwrap_or(b.as_ptr() as u64)).collect(); let t = std::time::Instant::now(); let r = arm::adopt().call(f, &args, &[], &[]); println!("= {:x} ({}) за {:?}", r.0, r.0 as i64, t.elapsed()); }
}
