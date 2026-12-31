//! Песочница. Внутри процесса с приложением работает чужой машинный код, и адреса у него общие с движком: ни одна
//! проверка внутри его не удержит. Держит Windows: `droid -host` сам приложение не запускает, а готовит всё нужное, запускает
//! себя же в AppContainer и остаётся снаружи посредником. Внутри видно только систему Android, APK (чтение) и папку этого
//! клиента; сети нет — готовые соединения с прокси хозяина передаёт посредник; других процессов запустить нельзя.
use serde_json::Value;
use std::{io::{BufRead, BufReader, Write}, sync::{Arc, Mutex}};

/// Всё, что внутри писать нельзя, а нужно: распакованные DEX системы и приложения, библиотеки.
fn prepare(v: &Value) -> Result<(), String> {
    let s = |k: &str| v[k].as_str().ok_or_else(|| format!("нет {k}")); let (root, apk) = (s("root")?, s("apk")?);
    let _ = crate::zip::CACHE.set(format!("{root}/dex").into());
    for j in crate::vm::boot_jars() { let p = format!("{root}{j}"); if std::path::Path::new(&p).is_file() { dexes(&p)? } }
    dexes(apk)?; crate::vm::app_libs(apk).map(|_| ()).ok_or_else(|| "библиотеки приложения не распаковались".into())
}
fn dexes(p: &str) -> Result<(), String> { let z = crate::zip::Zip::open(p)?; for (n, e) in &z.entries { if n.starts_with(b"classes") && n.ends_with(b".dex") { z.data(e)?; } } Ok(()) }
/// Проверить APK и разложить — общее для работы в песочнице и без неё.
pub fn ready(v: &Value) -> Result<(), String> {
    let apk = v["apk"].as_str().ok_or("нет apk")?; let f = std::fs::File::open(apk).map_err(|e| format!("{apk}: {e}"))?; let b = crate::os::map_file(&f).map_err(|e| e.to_string())?;
    crate::apksig::check(b, v["cert"].as_str().ok_or("нет cert")?)?; prepare(v)
}

fn put(to: &Mutex<impl Write>, s: &str) { let mut o = to.lock().unwrap(); let _ = writeln!(o, "{}", s.trim_end()).and_then(|_| o.flush()); }
/// Пересылать строки между хозяином и приложением; просьбы о соединении выполняем сами. Возвращается, когда приложение замолчало.
fn relay(first: &str, to: impl Write + Send + 'static, from: impl std::io::Read, port: u16, bring: impl Fn(&str) -> Option<String> + Send + 'static, kill: impl FnOnce() + Send + 'static, mut dial: impl FnMut(u16) -> Option<String>, pid: u32) {
    let to = Arc::new(Mutex::new(to)); put(&to, first); let t3 = to.clone(); let web = crate::web::Web::new(&serde_json::from_str(first).unwrap_or(Value::Null), pid, Box::new(move |s| put(&t3, &s)));
    let t2 = to.clone(); std::thread::spawn(move || {
        for l in std::io::stdin().lock().lines() { let Ok(l) = l else { break }; if !l.contains("\"socket\"") { put(&t2, &bring(&l).unwrap_or(l)) } }
        // Хозяин закрылся — закрываемся и мы, дав приложению записать данные
        put(&t2, "{\"c\":\"close\"}"); std::thread::sleep(std::time::Duration::from_secs(12)); kill()
    });
    for l in BufReader::new(from).lines() {
        let Ok(l) = l else { break };
        if l.starts_with("{\"e\":\"dial\"") { let n = serde_json::from_str::<Value>(&l).ok().and_then(|v| v["n"].as_u64()).unwrap_or(0); let info = dial(port).unwrap_or_default(); put(&to, &format!("{{\"c\":\"socket\",\"n\":{n},\"info\":\"{info}\"}}")); continue }
        if l.starts_with(crate::web::MARK) { web.ask(l); continue }
        let mut o = std::io::stdout().lock(); let _ = writeln!(o, "{l}"); let _ = o.flush();
    }
}

#[cfg(unix)]
pub fn forget(_: &str) {}
#[cfg(unix)]
pub fn socket(_: &str) -> Option<socket2::Socket> { None }
/// На маке движок — только для разработки: посредник тот же, песочницы нет.
#[cfg(unix)]
pub fn run(line: &str, v: &Value) -> ! {
    let mut c = std::process::Command::new(std::env::current_exe().unwrap()).arg("-jail").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().expect("запуск");
    relay(line, c.stdin.take().unwrap(), c.stdout.take().unwrap(), v["proxy"]["port"].as_u64().unwrap_or(0) as u16, |_| None, || std::process::exit(0), |_| None, 0); std::process::exit(c.wait().ok().and_then(|s| s.code()).unwrap_or(1))
}

#[cfg(windows)]
pub use win::{forget, run, socket};
#[cfg(windows)]
mod win {
    use super::*;
    use std::{ffi::c_void, os::windows::{ffi::OsStrExt, io::{AsRawSocket, FromRawHandle, FromRawSocket}}, path::Path, ptr::{null, null_mut}};
    use windows_sys::Win32::{Foundation::*, Networking::WinSock::*, Security::{Authorization::*, Isolation::*, *}, System::{JobObjects::*, Pipes::*, Threading::*}, UI::WindowsAndMessaging::AllowSetForegroundWindow};
    type E<T> = Result<T, String>;
    fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> { s.as_ref().encode_wide().chain([0]).collect() }
    fn last(what: &str) -> String { format!("песочница: {what}: {}", std::io::Error::last_os_error()) }

    /// Готовое соединение, описанное посредником.
    pub fn socket(hex: &str) -> Option<socket2::Socket> {
        const N: usize = std::mem::size_of::<WSAPROTOCOL_INFOW>(); let b: Vec<u8> = (0..hex.len() / 2).filter_map(|i| u8::from_str_radix(hex.get(i * 2..i * 2 + 2)?, 16).ok()).collect(); if b.len() != N { return None }
        let i: WSAPROTOCOL_INFOW = unsafe { std::ptr::read_unaligned(b.as_ptr() as *const _) }; let s = unsafe { WSASocketW(FROM_PROTOCOL_INFO, FROM_PROTOCOL_INFO, FROM_PROTOCOL_INFO, &i, 0, WSA_FLAG_OVERLAPPED) };
        (s != INVALID_SOCKET).then(|| unsafe { socket2::Socket::from_raw_socket(s as _) })
    }
    fn dial(port: u16, pid: u32) -> Option<String> {
        let s = std::net::TcpStream::connect(("127.0.0.1", port)).ok()?; let mut i: WSAPROTOCOL_INFOW = unsafe { std::mem::zeroed() }; if unsafe { WSADuplicateSocketW(s.as_raw_socket() as _, pid, &mut i) } != 0 { return None }
        Some(unsafe { std::slice::from_raw_parts(&i as *const _ as *const u8, std::mem::size_of_val(&i)) }.iter().map(|b| format!("{b:02x}")).collect())
    }
    /// Дать `sid` права на папку со всем содержимым — один раз: дальше они уже есть.
    fn allow(p: &Path, sid: PSID, rights: u32) -> E<()> {
        unsafe {
            let w = wide(p); let (mut acl, mut sd) = (null_mut::<ACL>(), null_mut()); let r = GetNamedSecurityInfoW(w.as_ptr(), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, null_mut(), null_mut(), &mut acl, null_mut(), &mut sd); if r != 0 { return Err(format!("песочница: права {}: {r}", p.display())) }
            let mut has = false; if !acl.is_null() { for i in 0..(*acl).AceCount as u32 { let mut a = null_mut(); if GetAce(acl, i, &mut a) != 0 { let a = a as *const ACCESS_ALLOWED_ACE; if (*a).Header.AceType == 0 && (*a).Mask & rights == rights && EqualSid(&(*a).SidStart as *const u32 as PSID, sid) != 0 { has = true } } } }
            let mut out = Ok(());
            if !has {
                let e = EXPLICIT_ACCESS_W { grfAccessPermissions: rights, grfAccessMode: GRANT_ACCESS, grfInheritance: SUB_CONTAINERS_AND_OBJECTS_INHERIT, Trustee: TRUSTEE_W { pMultipleTrustee: null_mut(), MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE, TrusteeForm: TRUSTEE_IS_SID, TrusteeType: TRUSTEE_IS_UNKNOWN, ptstrName: sid as _ } };
                let mut new = null_mut(); let mut r = SetEntriesInAclW(1, &e, acl, &mut new); if r == 0 { r = SetNamedSecurityInfoW(w.as_ptr() as _, SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, null_mut(), null_mut(), new, null_mut()); LocalFree(new as _); } if r != 0 { out = Err(format!("песочница: права {}: {r}", p.display())) }
            }
            LocalFree(sd); out
        }
    }
    /// Имя песочницы — от папки данных: у каждого клиента своя, чужую папку она не откроет.
    fn name(data: &Path) -> Vec<u16> { let key = data.to_string_lossy().to_lowercase(); let mut h = [0u8; 32]; unsafe { boring_sys::SHA256(key.as_ptr(), key.len(), h.as_mut_ptr()) }; wide(format!("Winroid.Android.{}", h[..16].iter().map(|b| format!("{b:02x}")).collect::<String>())) }
    /// Без записи о песочнице в системе процесс в ней не запускается; после выхода запись и её папку в `Packages` стираем (`forget`).
    fn profile(data: &Path) -> E<PSID> {
        let (n, t) = (name(data), wide("Winroid")); let mut sid: PSID = null_mut();
        let r = unsafe { CreateAppContainerProfile(n.as_ptr(), t.as_ptr(), t.as_ptr(), null(), 0, &mut sid) }; if r >= 0 { return Ok(sid) }
        let d = unsafe { DeriveAppContainerSidFromAppContainerName(n.as_ptr(), &mut sid) }; if r as u32 != 0x800700b7 || d < 0 { return Err(format!("песочница: профиль: {r:x}")) } Ok(sid)
    }
    pub fn forget(data: &str) { unsafe { DeleteAppContainerProfile(name(Path::new(data)).as_ptr()); } }
    /// Папка для файлов, выбранных человеком: приложение их только читает и саму папку подменить не может (ссылкой увести запись в чужое место).
    fn inbox(data: &Path, own: PSID) -> E<std::path::PathBuf> {
        let p = data.join("in"); let e = |x: String| format!("песочница: {}: {x}", p.display());
        if let Ok(m) = std::fs::symlink_metadata(&p) { if m.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_dir(&p).or_else(|_| std::fs::remove_file(&p)) }.map_err(|x| e(x.to_string()))? }
        let mut t = null_mut(); let sid = unsafe { if ConvertSidToStringSidW(own, &mut t) == 0 { return Err(last("права")) } let n = (0..).take_while(|&i| *t.add(i) != 0).count(); let sid = String::from_utf16_lossy(std::slice::from_raw_parts(t, n)); LocalFree(t as _); sid };
        closed(&p, &format!("(A;OICI;0x1200a9;;;{sid})"))?; Ok(p)
    }
    /// Создать папку, которой распоряжается только пользователь; `more` — права кому-то ещё.
    fn closed(p: &Path, more: &str) -> E<()> {
        unsafe {
            let mut sd = null_mut(); if ConvertStringSecurityDescriptorToSecurityDescriptorW(wide(format!("D:P(A;OICI;FA;;;OW)(A;OICI;FA;;;SY)(A;OICI;FA;;;BA){more}")).as_ptr(), 1, &mut sd, null_mut()) == 0 { return Err(last("права")) }
            let sa = SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd, bInheritHandle: 0 }; let ok = windows_sys::Win32::Storage::FileSystem::CreateDirectoryW(wide(p).as_ptr(), &sa); let r = if ok == 0 { Err(last("папка")) } else { Ok(()) }; LocalFree(sd); r
        }
    }
    /// Папка страниц (`web.rs`: cookie и память Edge). Приложению она закрыта: подложенный профиль заставил бы Edge, который живёт
    /// снаружи песочницы, работать на него. Нашли на её месте папку с чужими правами — её мог создать только он, стираем.
    fn pages(data: &Path) -> E<()> {
        let p = data.join("web"); let e = |x: std::io::Error| format!("песочница: {}: {x}", p.display());
        if let Ok(m) = std::fs::symlink_metadata(&p) {
            if m.is_dir() && locked(&p) { return Ok(()) } if m.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_dir(&p).or_else(|_| std::fs::remove_file(&p)) }.map_err(e)?
        } closed(&p, "")
    }
    /// Ключ хранилища ключей приложения: лежит в закрытой папке страниц под защитой Windows (DPAPI, этот пользователь на этом компьютере).
    fn vault(data: &Path) -> E<String> {
        use windows_sys::Win32::Security::Cryptography::*; let p = data.join("web").join("keys.bin"); let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
        let run = |b: &[u8], open: bool| unsafe {
            let i = CRYPT_INTEGER_BLOB { cbData: b.len() as u32, pbData: b.as_ptr() as _ }; let mut o: CRYPT_INTEGER_BLOB = std::mem::zeroed();
            let ok = if open { CryptUnprotectData(&i, null_mut(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut o) } else { CryptProtectData(&i, null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut o) };
            if ok == 0 { None } else { let r = std::slice::from_raw_parts(o.pbData, o.cbData as usize).to_vec(); LocalFree(o.pbData as _); Some(r) }
        };
        if let Ok(b) = std::fs::read(&p) { match run(&b, true) { Some(k) if k.len() == 32 => return Ok(hex(&k)), _ => { eprintln!("хранилище ключей: прежний ключ не открылся"); let _ = std::fs::rename(&p, p.with_extension("old")); } } }
        let mut k = [0u8; 32]; crate::posix::random(&mut k); let b = run(&k, false).ok_or_else(|| last("ключ хранилища"))?; std::fs::write(&p, b).map_err(|e| format!("{}: {e}", p.display()))?; Ok(hex(&k))
    }
    /// Права папки ровно те, что ставим мы: без наследования от папки клиента и без песочниц в списке.
    fn locked(p: &Path) -> bool {
        unsafe {
            let mut sd = null_mut(); if GetNamedSecurityInfoW(wide(p).as_ptr(), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, null_mut(), null_mut(), null_mut(), null_mut(), &mut sd) != 0 { return false }
            let mut t = null_mut(); let ok = ConvertSecurityDescriptorToStringSecurityDescriptorW(sd, 1, DACL_SECURITY_INFORMATION, &mut t, null_mut()) != 0; LocalFree(sd); if !ok { return false }
            let n = (0..).take_while(|&i| *t.add(i) != 0).count(); let s = String::from_utf16_lossy(std::slice::from_raw_parts(t, n)); LocalFree(t as _); s.starts_with("D:P") && !s.contains("S-1-15-") && !s.contains(";AC)")
        }
    }
    /// Сообщение «выбраны файлы»: скопировать их в `inbox` — до самих файлов человека приложению не дотянуться.
    fn bring(to: &Path, line: &str) -> Option<String> {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1); let mut v: Value = serde_json::from_str(line).ok()?; if v["c"] != "picked" { return None }
        let f = v["files"].as_array()?.iter().filter_map(|f| { let f = Path::new(f.as_str()?); let d = to.join(N.fetch_add(1, std::sync::atomic::Ordering::SeqCst).to_string()); std::fs::create_dir(&d).ok()?; let p = d.join(f.file_name()?); std::fs::copy(f, &p).map_err(|e| eprintln!("файл не скопирован: {e}")).ok()?; Some(Value::from(p.to_string_lossy().into_owned())) }).collect::<Vec<_>>();
        v["files"] = f.into(); Some(v.to_string())
    }
    struct Attrs(Vec<u64>);
    impl Attrs {
        fn new(n: u32) -> Attrs { let mut z = 0; unsafe { InitializeProcThreadAttributeList(null_mut(), n, 0, &mut z); let mut v = vec![0u64; z.div_ceil(8)]; InitializeProcThreadAttributeList(v.as_mut_ptr() as _, n, 0, &mut z); Attrs(v) } }
        fn set<T>(&mut self, k: u32, v: &T, n: usize) -> E<()> { if unsafe { UpdateProcThreadAttribute(self.0.as_mut_ptr() as _, 0, k as usize, v as *const T as *const c_void, n, null_mut(), null()) } == 0 { Err(last("настройки процесса")) } else { Ok(()) } }
    }
    fn pipe(child_reads: bool) -> E<(HANDLE, HANDLE)> {
        let sa = SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: null_mut(), bInheritHandle: 1 }; let (mut r, mut w) = (null_mut(), null_mut());
        unsafe { if CreatePipe(&mut r, &mut w, &sa, 1 << 16) == 0 { return Err(last("труба")) } let (mine, his) = if child_reads { (w, r) } else { (r, w) }; SetHandleInformation(mine, HANDLE_FLAG_INHERIT, 0); Ok((mine, his)) }
    }
    fn start(line: &str, v: &Value) -> E<i32> {
        const READ: u32 = 0x1200a9; const ALL: u32 = 0x1301bf; // чтение и запуск; изменение без смены прав
        let dir = |k: &str| v[k].as_str().map(Path::new).ok_or_else(|| format!("нет {k}")); let (root, data, apk) = (dir("root")?, dir("data")?, dir("apk")?); let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        unsafe {
            let own = profile(data)?;
            // система, APK и сам движок — на чтение всем песочницам: данных клиентов там нет
            let mut every = [0u64; 9]; let mut n = std::mem::size_of_val(&every) as u32; if CreateWellKnownSid(WinBuiltinAnyPackageSid, null_mut(), every.as_mut_ptr() as _, &mut n) == 0 { return Err(last("права")) }
            for p in [root, apk.parent().unwrap_or(apk), exe.parent().unwrap_or(&exe)] { allow(p, every.as_mut_ptr() as _, READ)? } std::fs::create_dir_all(data).map_err(|e| format!("{}: {e}", data.display()))?; allow(data, own, ALL)?; let inbox = inbox(data, own)?; pages(data)?; let mut mine = v.clone(); mine["vault"] = vault(data)?.into(); let line = &mine.to_string();
            let (put, his_in) = pipe(true)?; let (get, his_out) = pipe(false)?; let mut si: STARTUPINFOEXW = std::mem::zeroed(); si.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32; si.StartupInfo.dwFlags = STARTF_USESTDHANDLES; si.StartupInfo.hStdInput = his_in; si.StartupInfo.hStdOutput = his_out;
            let mut err = null_mut(); let me = GetCurrentProcess(); let own_err = windows_sys::Win32::System::Console::GetStdHandle(windows_sys::Win32::System::Console::STD_ERROR_HANDLE); if !own_err.is_null() && own_err != INVALID_HANDLE_VALUE { DuplicateHandle(me, own_err, me, &mut err, 0, 1, DUPLICATE_SAME_ACCESS); } si.StartupInfo.hStdError = err;
            let caps = SECURITY_CAPABILITIES { AppContainerSid: own, Capabilities: null_mut(), CapabilityCount: 0, Reserved: 0 }; let handles: Vec<HANDLE> = [his_in, his_out, err].into_iter().filter(|h| !h.is_null()).collect();
            // чужие библиотеки в процесс не подсунуть: ни через точки расширения, ни с сетевых дисков
            let guard: u64 = 1 << 32 | 1 << 52; let mut a = Attrs::new(3); a.set(PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, &caps, std::mem::size_of_val(&caps))?; a.set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &handles[0], handles.len() * std::mem::size_of::<HANDLE>())?; a.set(PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY, &guard, 8)?; si.lpAttributeList = a.0.as_mut_ptr() as _;
            // умер посредник — умирает и приложение; свои процессы ему не запустить
            let job = CreateJobObjectW(null(), null()); let mut l: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed(); l.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_ACTIVE_PROCESS; l.BasicLimitInformation.ActiveProcessLimit = 1;
            if job.is_null() || SetInformationJobObject(job, JobObjectExtendedLimitInformation, &l as *const _ as _, std::mem::size_of_val(&l) as u32) == 0 { return Err(last("задание")) }
            let mut pi: PROCESS_INFORMATION = std::mem::zeroed(); let mut cmd = wide(format!("\"{}\" -jail", exe.display())); let cwd = wide(root);
            if CreateProcessW(wide(&exe).as_ptr(), cmd.as_mut_ptr(), null(), null(), 1, EXTENDED_STARTUPINFO_PRESENT | CREATE_SUSPENDED | CREATE_NO_WINDOW, null(), cwd.as_ptr(), &si.StartupInfo, &mut pi) == 0 { return Err(last("запуск")) }
            if AssignProcessToJobObject(job, pi.hProcess) == 0 { let e = last("задание"); TerminateProcess(pi.hProcess, 1); return Err(e) }
            windows_sys::Win32::System::ProcessStatus::K32EmptyWorkingSet(me); // APK прочитан целиком ради подписи и больше не нужен
            AllowSetForegroundWindow(pi.dwProcessId); ResumeThread(pi.hThread); for h in handles { CloseHandle(h); }
            let pid = pi.dwProcessId; let child = pi.hProcess as usize; relay(line, std::fs::File::from_raw_handle(put as _), std::fs::File::from_raw_handle(get as _), v["proxy"]["port"].as_u64().unwrap_or(0) as u16, move |l| bring(&inbox, l), move || { TerminateProcess(child as HANDLE, 1); }, |p| dial(p, pid), pid);
            WaitForSingleObject(pi.hProcess, 10_000); let mut c = 1; GetExitCodeProcess(pi.hProcess, &mut c); TerminateProcess(pi.hProcess, 1); forget(&data.to_string_lossy()); let _ = std::fs::remove_dir_all(data.join("in")); Ok(c as i32)
        }
    }
    pub fn run(line: &str, v: &Value) -> ! { let _ = std::net::TcpListener::bind("127.0.0.1:0"); match start(line, v) { Ok(c) => std::process::exit(c), Err(e) => { eprintln!("{e}"); std::process::exit(3) } } }
}
