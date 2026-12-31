//! Системные вызовы Linux (arm64) для нативного кода.
use super::{mem, signal::{self, Sig, ACTIONS}, Guest, Stop};
use crate::{net, posix::{self, *}};
use std::{collections::HashMap, net::{IpAddr, SocketAddr}, cell::Cell, sync::{atomic::{AtomicU32, Ordering::*}, Arc, Condvar, Mutex}, time::{Duration, Instant}};

unsafe fn get<T: Copy>(a: u64) -> T { unsafe { (a as *const T).read_unaligned() } }
unsafe fn put<T>(a: u64, v: T) { unsafe { (a as *mut T).write_unaligned(v) } }
unsafe fn slice(a: u64, n: u64) -> &'static [u8] { if n == 0 { &[] } else { unsafe { std::slice::from_raw_parts(a as *const u8, n as usize) } } }
unsafe fn slice_mut(a: u64, n: u64) -> &'static mut [u8] { if n == 0 { &mut [] } else { unsafe { std::slice::from_raw_parts_mut(a as *mut u8, n as usize) } } }
pub unsafe fn cstr(a: u64) -> String { if a == 0 { return String::new() } unsafe { std::ffi::CStr::from_ptr(a as _) }.to_string_lossy().into_owned() }

/// Скопировать память, которой может и не быть.
#[cfg(windows)]
fn peek(from: u64, to: u64, n: u64) -> bool { use windows_sys::Win32::System::{Diagnostics::Debug::ReadProcessMemory, Threading::GetCurrentProcess}; let mut k = 0; unsafe { ReadProcessMemory(GetCurrentProcess(), from as _, to as _, n as usize, &mut k) != 0 && k as u64 == n } }
#[cfg(not(windows))]
fn peek(from: u64, to: u64, n: u64) -> bool { if !mem::readable(from) { return false } unsafe { std::ptr::copy(from as *const u8, to as *mut u8, n as usize) }; true }

// ---- futex ----
struct Waiter { addr: Cell<u64>, bits: u32, woken: Cell<bool>, cv: Condvar }
/// Всё, что меняется у ждущих, меняется под этим замком.
struct Waiters(Vec<Arc<Waiter>>);
unsafe impl Send for Waiters {}
static WAITERS: Mutex<Waiters> = Mutex::new(Waiters(Vec::new()));
fn wake_in(g: &mut Waiters, a: u64, n: u32, bits: u32) -> u64 {
    let mut k = 0;
    g.0.retain(|w| { if k < n && w.bits & bits != 0 && w.addr.get() == a { k += 1; w.woken.set(true); w.cv.notify_one(); false } else { true } });
    k as u64
}
pub fn wake(a: u64, n: u32, bits: u32) -> u64 { wake_in(&mut WAITERS.lock().unwrap(), a, n, bits) }
fn wait(a: u64, v: u32, bits: u32, until: Option<Instant>) -> E<u64> {
    let w = Arc::new(Waiter { addr: Cell::new(a), bits, woken: Cell::new(false), cv: Condvar::new() });
    let mut g = WAITERS.lock().unwrap();
    if unsafe { &*(a as *const AtomicU32) }.load(SeqCst) != v { return Err(EAGAIN) }
    g.0.push(w.clone());
    loop {
        if w.woken.get() { return Ok(0) }
        match until {
            None => g = w.cv.wait(g).unwrap(),
            Some(t) => { let left = t.saturating_duration_since(Instant::now()); if left.is_zero() { g.0.retain(|x| !Arc::ptr_eq(x, &w)); return Err(ETIMEDOUT) } g = w.cv.wait_timeout(g, left).unwrap().0 }
        }
    }
}
fn requeue(a: u64, n: u32, m: u32, b: u64, expect: Option<u32>) -> E<u64> {
    let mut g = WAITERS.lock().unwrap();
    if expect.is_some_and(|e| unsafe { &*(a as *const AtomicU32) }.load(SeqCst) != e) { return Err(EAGAIN) }
    let mut k = wake_in(&mut g, a, n, !0);
    for w in g.0.iter().filter(|w| w.addr.get() == a).take(m as usize) { w.addr.set(b); k += 1; }
    Ok(k)
}
fn span(a: u64) -> Duration { let (s, n): (i64, i64) = unsafe { (get(a), get(a + 8)) }; Duration::new(s.max(0) as u64, n.clamp(0, 999_999_999) as u32) }
/// Момент по часам приложения → наш.
fn moment(a: u64, real: bool) -> Instant { let t = span(a); let now = if real { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap() } else { Duration::from_nanos(super::cpu::now()) }; Instant::now() + t.saturating_sub(now).min(Duration::from_secs(1 << 30)) }

// ---- сеть ----
fn addr_in(a: u64, n: u64) -> E<SocketAddr> {
    let b = unsafe { slice(a, n) }; if b.len() < 2 { return Err(EINVAL) }
    match b[0] {
        2 if b.len() >= 8 => Ok(SocketAddr::new(IpAddr::from([b[4], b[5], b[6], b[7]]), u16::from_be_bytes([b[2], b[3]]))),
        10 if b.len() >= 24 => Ok(SocketAddr::new(IpAddr::from(<[u8; 16]>::try_from(&b[8..24]).unwrap()), u16::from_be_bytes([b[2], b[3]]))),
        1 => Err(ECONNREFUSED), _ => Err(97),
    }
}
// ---- службы телефона за локальными сокетами ----
/// (сокет приложения, наш конец)
static PEERS: Mutex<Vec<(i32, i32)>> = Mutex::new(vec![]);
/// Сокет закрыт: закрываем и свой конец.
fn hang_up(fd: i32) { let p = { let mut g = PEERS.lock().unwrap(); g.iter().position(|p| p.0 == fd).map(|i| g.remove(i).1) }; if let Some(p) = p { let _ = posix::close(p); } }
/// Вызов над сокетом AF_UNIX или AF_NETLINK. `None` — сокет обычный.
fn local(n: u64, fd: i32, a: &[u64; 6]) -> Option<E<u64>> {
    let peer = PEERS.lock().unwrap().iter().find(|p| p.0 == fd)?.1;
    Some(unsafe { match n {
        203 => Err(ECONNREFUSED),
        204 => { if a[1] != 0 && a[2] != 0 { let k = (get::<u32>(a[2]) as u64).min(12); slice_mut(a[1], k).fill(0); if k >= 8 { put(a[1], 16u16); put(a[1] + 4, std::process::id()); } put(a[2], 12u32); } Ok(0) }
        206 => { interfaces(peer, slice(a[1], a[2])); Ok(a[2]) }
        _ => Ok(0),
    } })
}
/// Открыть разговор с `dnsproxyd`.
pub fn dns() -> i32 { let Ok((x, y)) = posix::socketpair(0) else { return -1 }; std::thread::spawn(move || { names(y); let _ = posix::close(y); }); x }
/// `dnsproxyd`: к нему за адресами ходит libc. Ответ на «getaddrinfo узел служба флаги семейство тип протокол сеть».
fn names(fd: i32) {
    let mut q = vec![]; let mut b = [0u8; 1024]; while !q.contains(&0) { match posix::read(fd, &mut b) { Ok(k) if k > 0 && q.len() < 8192 => q.extend(&b[..k]), _ => return } }
    let q = String::from_utf8_lossy(&q[..q.iter().position(|&c| c == 0).unwrap()]).into_owned(); let w: Vec<&str> = q.split(' ').collect(); let num = |i: usize| w.get(i).and_then(|x| x.parse::<i32>().ok()).unwrap_or(0); let mut o = vec![];
    if w[0] == "getaddrinfo" && w.len() >= 7 {
        let port = w[2].parse::<u16>().unwrap_or(match w[2] { "https" => 443, "http" => 80, _ => 0 }); let v: Vec<IpAddr> = net::resolve(w[1]).into_iter().filter(|a| matches!((num(4), a), (..=0, _) | (2, IpAddr::V4(_)) | (10, IpAddr::V6(_)))).collect();
        if !v.is_empty() {
            o.extend(b"222\0"); let kinds: Vec<(i32, i32)> = [(1, 6), (2, 17)].into_iter().filter(|k| num(5) <= 0 || num(5) == k.0).collect(); let be = |o: &mut Vec<u8>, v: i32| o.extend(v.to_be_bytes());
            for ip in v { for (ty, proto) in &kinds {
                let mut s = match ip { IpAddr::V4(x) => { let mut s = vec![2, 0]; s.extend(port.to_be_bytes()); s.extend(x.octets()); s.resize(16, 0); s } IpAddr::V6(x) => { let mut s = vec![10, 0]; s.extend(port.to_be_bytes()); s.extend([0; 4]); s.extend(x.octets()); s.resize(28, 0); s } };
                be(&mut o, 1); for x in [num(3).max(0), s[0] as i32, *ty, *proto, s.len() as i32] { be(&mut o, x) } o.append(&mut s); be(&mut o, 0);
            } } be(&mut o, 0);
        }
    }
    if o.is_empty() { o.extend(b"401\0"); o.extend(4i32.to_be_bytes()); o.extend(7i32.to_ne_bytes()); } let _ = posix::write(fd, &o);
}
/// netlink: какие есть сетевые интерфейсы и адреса (`getifaddrs`).
fn interfaces(fd: i32, q: &[u8]) {
    if q.len() < 16 { return } let (ty, seq) = (u16::from_ne_bytes([q[4], q[5]]), &q[8..12]); let mut o = vec![]; let pid = std::process::id().to_ne_bytes();
    let mut msg = |ty: u16, flags: u16, body: &[u8]| { o.extend((16 + body.len() as u32).to_ne_bytes()); o.extend(ty.to_ne_bytes()); o.extend(flags.to_ne_bytes()); o.extend(seq); o.extend(pid); o.extend(body); o.resize(o.len().next_multiple_of(4), 0); };
    let attr = |b: &mut Vec<u8>, k: u16, v: &[u8]| { b.extend((4 + v.len() as u16).to_ne_bytes()); b.extend(k.to_ne_bytes()); b.extend(v); b.resize(b.len().next_multiple_of(4), 0); };
    for (i, name, flags, kind, ip, mask) in [(1i32, "lo", 0x10049u32, 772u16, [127u8, 0, 0, 1], 8u8), (2, "wlan0", 0x11043, 1, [192, 168, 1, 100], 24)] { let n = format!("{name}\0"); match ty {
        18 => { let mut b = vec![0, 0]; b.extend(kind.to_ne_bytes()); b.extend(i.to_ne_bytes()); b.extend(flags.to_ne_bytes()); b.extend([0xff; 4]); attr(&mut b, 3, n.as_bytes()); msg(16, 2, &b) }
        22 => { let mut b = vec![2, mask, 0x80, 0]; b.extend(i.to_ne_bytes()); attr(&mut b, 1, &ip); attr(&mut b, 2, &ip); attr(&mut b, 3, n.as_bytes()); msg(20, 2, &b) } _ => {}
    } }
    msg(3, 2, &0i32.to_ne_bytes()); let _ = posix::write(fd, &o);
}
fn addr_out(s: Option<SocketAddr>, a: u64, n: u64) {
    if a == 0 || n == 0 { return }
    let mut b = vec![];
    match s { Some(SocketAddr::V4(x)) => { b.extend([2, 0]); b.extend(x.port().to_be_bytes()); b.extend(x.ip().octets()); b.extend([0; 8]); } Some(SocketAddr::V6(x)) => { b.extend([10, 0]); b.extend(x.port().to_be_bytes()); b.extend([0; 4]); b.extend(x.ip().octets()); b.extend([0; 4]); } None => b.extend([1, 0]) }
    unsafe { let room = get::<u32>(n) as usize; let k = room.min(b.len()); slice_mut(a, k as u64).copy_from_slice(&b[..k]); put(n, b.len() as u32); }
}

fn at(fd: i32, p: u64) -> E<String> {
    let p = unsafe { cstr(p) };
    if p.starts_with('/') || fd == -100 { return Ok(p) }
    let d = posix::get(fd)?; Ok(if p.is_empty() { d.path.clone() } else { format!("{}/{p}", d.path) })
}
fn put_stat(a: u64, s: Stat) {
    unsafe {
        put(a, s.dev); put(a + 8, s.ino); put(a + 16, s.mode); put(a + 20, s.nlink as u32); put(a + 24, s.uid); put(a + 28, s.gid); put(a + 32, 0u64); put(a + 40, 0u64);
        put(a + 48, s.size); put(a + 56, s.blksize as i32); put(a + 60, 0i32); put(a + 64, s.blocks);
        for (k, t) in [(72, s.atime), (88, s.mtime), (104, s.ctime)] { put(a + k, t.0); put(a + k + 8, t.1); } put(a + 120, 0u64);
    }
}
fn iov(a: u64, n: u64) -> Vec<(u64, u64)> { (0..n).map(|k| unsafe { (get(a + k * 16), get(a + k * 16 + 8)) }).collect() }
fn timespec(a: u64, d: Duration) { unsafe { put(a, d.as_secs()); put(a + 8, d.subsec_nanos() as u64) } }

static DIRS: Mutex<Option<HashMap<i32, Vec<(String, bool)>>>> = Mutex::new(None);
static UNKNOWN: Mutex<Vec<u64>> = Mutex::new(vec![]);

/// Вызов номер x8. `Some` — поток закончил.
pub fn call(g: &mut Guest) -> Option<Stop> {
    let n = g.cpu.x[8]; let a: [u64; 6] = g.cpu.x[..6].try_into().unwrap();
    if n == 93 { return Some(Stop::Exit) }
    let r = unsafe { run(g, n, a) };
    if super::trace() { eprintln!("[{}] {}({:x}, {:x}, {:x}, {:x}, {:x}, {:x}) = {}{}", g.tid, NAMES.iter().find(|x| x.0 == n).map_or(n.to_string(), |x| x.1.into()), a[0], a[1], a[2], a[3], a[4], a[5], match r { Ok(v) => format!("{v:x}"), Err(e) => error_name(e).into() }, if matches!(n, 56 | 48 | 79 | 78) { format!("  {}", cstr_(a[1])) } else { String::new() }); }
    g.cpu.x[0] = match r { Ok(v) => v, Err(e) => -(e as i64) as u64 };
    signal::deliver(g);
    None
}
fn cstr_(a: u64) -> String { unsafe { cstr(a) } }
const NAMES: &[(u64, &str)] = &[(56, "openat"), (57, "close"), (63, "read"), (64, "write"), (222, "mmap"), (215, "munmap"), (226, "mprotect"), (98, "futex"), (79, "fstatat"), (80, "fstat"), (167, "prctl"), (220, "clone"), (48, "faccessat"), (78, "readlinkat"), (233, "madvise"), (134, "sigaction"), (135, "sigprocmask"), (29, "ioctl"), (67, "pread")];

unsafe fn run(g: &mut Guest, n: u64, a: [u64; 6]) -> E<u64> { unsafe {
    let fd = a[0] as i32; let i = |k: usize| a[k] as i32; let z = |r: E<()>| r.map(|_| 0u64); let f = |r: E<usize>| r.map(|x| x as u64); let fdr = |r: E<i32>| r.map(|x| x as u64);
    match n {
        17 => { let c = posix::cwd(); if a[1] <= c.len() as u64 { return Err(34) } slice_mut(a[0], c.len() as u64).copy_from_slice(c.as_bytes()); put(a[0] + c.len() as u64, 0u8); Ok(c.len() as u64 + 1) }
        19 => Ok(net::eventfd(a[0] as u32, i(1)) as u64),
        20 => Ok(net::epoll_create() as u64),
        21 => { let (e, d) = if a[3] == 0 { (0, 0) } else { (get::<u32>(a[3]), get::<u64>(a[3] + 8)) }; z(net::epoll_ctl(fd, i(1), i(2), e, d)) }
        22 => { let v = net::epoll_wait(fd, a[2] as usize, i(3))?; for (k, (e, d)) in v.iter().enumerate() { put(a[1] + k as u64 * 16, *e as u64); put(a[1] + k as u64 * 16 + 8, *d); } Ok(v.len() as u64) }
        23 => fdr(posix::dup(fd)), 24 => fdr(posix::dup2(fd, i(1))),
        // замки файлов держит процесс, а он у этих данных один: занято не бывает (F_GETLK обязан ответить F_UNLCK, иначе SQLCipher ждёт вечно)
        25 => { let d = posix::get(fd)?; match i(1) { 5 | 36 => { put(a[2], 2i16); Ok(0) } 0 | 1030 => fdr(posix::dup(fd)), 1 => Ok(1), 3 => Ok(d.flags.load(Relaxed) as u64), 4 => { d.flags.store(d.flags.load(Relaxed) & 3 | a[2] as u32 & !3, Relaxed); Ok(0) } _ => Ok(0) } }
        26 => Ok(net::eventfd(0, 0) as u64), 27 => Ok(1), 28 => Ok(0),
        29 => { posix::get(fd)?; match a[1] as u32 { 0x541b => { put(a[2], posix::available(fd)? as i32); Ok(0) } 0x5421 => { let d = posix::get(fd)?; if get::<i32>(a[2]) != 0 { d.flags.fetch_or(O_NONBLOCK as u32, Relaxed); } else { d.flags.fetch_and(!(O_NONBLOCK as u32), Relaxed); } Ok(0) } 
            // флаги и имена сетевых интерфейсов: `struct ifreq`
            0x8913 => { let v = match cstr(a[2]).as_str() { "lo" => 0x49i16, "wlan0" => 0x1043, _ => return Err(19) }; put(a[2] + 16, v); Ok(0) } 0x8933 => { let v = match cstr(a[2]).as_str() { "lo" => 1i32, "wlan0" => 2, _ => return Err(19) }; put(a[2] + 16, v); Ok(0) }
            0x8921 => { put(a[2] + 16, 1500i32); Ok(0) } 0x8910 => { let n: &[u8] = match get::<i32>(a[2] + 16) { 1 => b"lo\0", 2 => b"wlan0\0", _ => return Err(19) }; slice_mut(a[2], n.len() as u64).copy_from_slice(n); Ok(0) }
            _ => Err(ENOTTY) } }
        32 => Ok(0), 33 => Err(EPERM),
        34 => z(posix::mkdir(&at(fd, a[1])?)), 35 => z(if a[2] & 0x200 != 0 { posix::remove(&at(fd, a[1])?) } else { posix::unlink(&at(fd, a[1])?) }),
        36 => z(posix::symlink(&cstr(a[0]), &at(i(1), a[2])?)), 37 => z(posix::link(&at(fd, a[1])?, &at(i(2), a[3])?)), 38 | 276 => z(posix::rename(&at(fd, a[1])?, &at(i(2), a[3])?)),
        43 | 44 => { let p = if n == 43 { cstr(a[0]) } else { posix::get(fd)?.path.clone() }; posix::stat(&p, true)?; let (t, fr) = posix::space(&p)?; let v: [u64; 15] = [0xef53, 4096, t / 4096, fr / 4096, fr / 4096, 1 << 20, 1 << 19, 0xfd05, 255, 4096, 0x20, 0, 0, 0, 0]; for (k, x) in v.iter().enumerate() { put(a[1] + k as u64 * 8, *x); } Ok(0) }
        45 => { let h = posix::open(&cstr(a[0]), O_RDWR, 0)?; let r = posix::ftruncate(h, a[1] as i64); let _ = posix::close(h); z(r) }
        46 => z(posix::ftruncate(fd, a[1] as i64)),
        47 => { let s = posix::fstat(fd)?; if i(1) & 1 == 0 && (a[2] + a[3]) as i64 > s.size { posix::ftruncate(fd, (a[2] + a[3]) as i64)?; } Ok(0) }
        48 => z(posix::access(&at(fd, a[1])?, i(2))), 49 => { let p = cstr(a[0]); posix::stat(&p, true)?; posix::set_cwd(&posix::normal(&p)); Ok(0) }
        52 => z(posix::chmod(&posix::get(fd)?.path, a[1] as u32)), 53 => z(posix::chmod(&at(fd, a[1])?, a[2] as u32)), 54 | 55 => Ok(0),
        56 => fdr(posix::open(&at(fd, a[1])?, i(2), i(3))), 57 => { hang_up(fd); if let Some(d) = DIRS.lock().unwrap().as_mut() { d.remove(&fd); } z(posix::close(fd)) }
        59 => { let (r, w) = posix::pipe2(i(1))?; put(a[0], r); put(a[0] + 4, w); Ok(0) }
        61 => {
            let mut l = DIRS.lock().unwrap(); let l = l.get_or_insert_with(HashMap::new);
            if !l.contains_key(&fd) { let p = posix::get(fd)?.path.clone(); let mut v: Vec<(String, bool)> = posix::list(&p)?.into_iter().map(|x| { let d = posix::stat(&format!("{p}/{x}"), false).is_ok_and(|s| s.mode & 0o170000 == 0o040000); (x, d) }).collect(); v.extend([("..".into(), true), (".".into(), true)]); l.insert(fd, v); }
            let v = l.get_mut(&fd).unwrap(); let mut o = 0;
            while let Some((x, d)) = v.last() { let len = (19 + x.len() as u64 + 1).next_multiple_of(8); if o + len > a[2] { break } let q = a[1] + o; put(q, v.len() as u64 + 1); put(q + 8, v.len() as u64); put(q + 16, len as u16); put(q + 18, if *d { 4u8 } else { 8 }); slice_mut(q + 19, x.len() as u64).copy_from_slice(x.as_bytes()); put(q + 19 + x.len() as u64, 0u8); o += len; v.pop(); }
            Ok(o)
        }
        62 => { if a[1] == 0 { if let Some(d) = DIRS.lock().unwrap().as_mut() { d.remove(&fd); } } posix::lseek(fd, a[1] as i64, i(2)).map(|x| x as u64) }
        63 => f(posix::read(fd, slice_mut(a[1], a[2]))), 64 => f(posix::write(fd, slice(a[1], a[2]))),
        65 | 66 | 69 | 70 => {
            let mut t = 0;
            for (p, k) in iov(a[1], a[2]) {
                if k == 0 { continue }
                let r = match n { 65 => posix::read(fd, slice_mut(p, k)), 66 => posix::write(fd, slice(p, k)), 69 => posix::pread(fd, slice_mut(p, k), (a[3] + t) as i64), _ => posix::pwrite(fd, slice(p, k), (a[3] + t) as i64) };
                match r { Ok(x) => { t += x as u64; if (x as u64) < k { break } } Err(e) => if t > 0 { break } else { return Err(e) } }
            }
            Ok(t)
        }
        67 => f(posix::pread(fd, slice_mut(a[1], a[2]), a[3] as i64)), 68 => f(posix::pwrite(fd, slice(a[1], a[2]), a[3] as i64)),
        71 => { let mut b = vec![0; a[3].min(1 << 20) as usize]; let k = if a[2] != 0 { let o: i64 = get(a[2]); let k = posix::pread(i(1), &mut b, o)?; put(a[2], o + k as i64); k } else { posix::read(i(1), &mut b)? }; f(posix::write(fd, &b[..k])) }
        72 => {
            let nf = a[0].min(1024) as i32; let mut v = vec![]; let bit = |s: u64, k: i32| s != 0 && get::<u64>(s + k as u64 / 64 * 8) >> (k % 64) & 1 != 0;
            for k in 0..nf { let e = bit(a[1], k) as i32 | (bit(a[2], k) as i32) << 2; if e != 0 || bit(a[3], k) { v.push((k, e)); } }
            let mut o = vec![0; v.len()]; let ms = if a[4] == 0 { -1 } else { span(a[4]).as_millis() as i32 }; net::poll_simple(&v, &mut o, ms)?;
            let mut c = 0; for s in &a[1..4] { if *s != 0 { for w in 0..(nf as u64).div_ceil(64) { put(s + w * 8, 0u64); } } }
            for ((k, e), r) in v.iter().zip(&o) { for (s, m) in [(a[1], 1 | 16 | 8), (a[2], 4 | 8)] { if s != 0 && r & m != 0 && e & m != 0 { let w = s + *k as u64 / 64 * 8; put(w, get::<u64>(w) | 1 << (k % 64)); c += 1; } } }
            Ok(c)
        }
        73 => {
            let v: Vec<(i32, i32)> = (0..a[1]).map(|k| (get::<i32>(a[0] + k * 8), get::<i16>(a[0] + k * 8 + 4) as i32)).collect(); let mut o = vec![0; v.len()];
            let ms = if a[2] == 0 { -1 } else { let t = span(a[2]); t.as_nanos().div_ceil(1_000_000).min(i32::MAX as u128) as i32 };
            let r = if v.is_empty() { std::thread::sleep(Duration::from_millis(ms.max(0) as u64)); 0 } else { net::poll_simple(&v, &mut o, ms)? }; for (k, x) in o.iter().enumerate() { put(a[0] + k as u64 * 8 + 6, *x as i16); } Ok(r as u64)
        }
        78 => {
            let p = at(fd, a[1])?; let q = posix::normal(&p);
            let t = match q.strip_prefix("/proc/self/").or_else(|| q.strip_prefix(&format!("/proc/{}/", std::process::id()))) { Some("exe") => "/system/bin/app_process64".into(), Some(x) if x.starts_with("fd/") => { let d = posix::get(x[3..].parse().map_err(|_| ENOENT)?)?; if d.path.starts_with('/') { posix::normal(&d.path) } else if d.path.is_empty() { "/dev/null".into() } else { d.path.clone() } } _ => posix::readlink(&p)? };
            let k = (t.len() as u64).min(a[3]); slice_mut(a[2], k).copy_from_slice(&t.as_bytes()[..k as usize]); Ok(k)
        }
        79 => { let s = if a[3] & 0x1000 != 0 && get::<u8>(a[1]) == 0 { posix::fstat(fd)? } else { posix::stat(&at(fd, a[1])?, a[3] & 0x100 == 0)? }; put_stat(a[2], s); Ok(0) }
        80 => { put_stat(a[1], posix::fstat(fd)?); Ok(0) }
        81 => Ok(0), 82 | 83 => z(posix::fsync(fd)),
        88 => { if a[2] == 0 { return Ok(0) } let t = |k: u64| (get::<i64>(a[2] + k), get::<i64>(a[2] + k + 8)); let s = |(s, n): (i64, i64)| if n == 0x3fffffff { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64 } else { s * 1000 + n / 1_000_000 }; if a[1] == 0 { z(posix::set_times(fd, s(t(0)), s(t(16)))) } else { z(posix::set_path_times(&at(fd, a[1])?, s(t(0)), s(t(16)))) } }
        90 => { if a[1] != 0 { for k in 0..6 { put(a[1] + k * 4, 0u32); } } Ok(0) } 91 => Ok(0),
        94 => { eprintln!("нативный код завершил приложение: exit({})", i(0)); crate::vm::exit(i(0)) }
        96 => { g.clear_tid = a[0]; Ok(g.tid as u64) } 99 | 100 => Ok(0),
        98 => {
            let op = i(1); let real = op & 256 != 0;
            match op & 127 {
                0 => wait(a[0], a[2] as u32, !0, if a[3] == 0 { None } else { Some(Instant::now() + span(a[3])) }), 9 => wait(a[0], a[2] as u32, a[5] as u32, if a[3] == 0 { None } else { Some(moment(a[3], real)) }),
                1 => Ok(wake(a[0], a[2] as u32, !0)), 10 => Ok(wake(a[0], a[2] as u32, a[5] as u32)),
                3 => requeue(a[0], a[2] as u32, a[3] as u32, a[4], None), 4 => requeue(a[0], a[2] as u32, a[3] as u32, a[4], Some(a[5] as u32)),
                _ => Err(ENOSYS),
            }
        }
        101 => { std::thread::sleep(span(a[0])); Ok(0) }
        113 => { let t = match i(0) { 0 | 5 | 11 => std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap(), 2 | 3 => cpu_time(i(0) == 3), 1 | 4 | 6 | 7 => Duration::from_nanos(super::cpu::now()), _ => cpu_time(true) }; timespec(a[1], t); Ok(0) }
        114 => { if a[1] != 0 { timespec(a[1], Duration::from_nanos(1)); } Ok(0) }
        115 => { if i(1) & 1 != 0 { std::thread::sleep(moment(a[2], i(0) == 0).saturating_duration_since(Instant::now())) } else { std::thread::sleep(span(a[2])) } Ok(0) }
        107 => { let (v, no, k, t) = if a[1] == 0 { (None, 14, 0, g.tid) } else { (Some(get::<u64>(a[1])), get::<i32>(a[1] + 8), get::<i32>(a[1] + 12), get::<u32>(a[1] + 16)) }; put(a[2], signal::timer_new(if k == 4 { t } else { g.tid }, no, k, v)); Ok(0) }
        108 => { let (e, n) = signal::timer_get(i(0))?; timespec(a[1], e); timespec(a[1] + 16, n); Ok(0) } 109 => Ok(0), 111 => z(signal::timer_end(i(0))),
        110 => { let (e, d) = (span(a[2]), span(a[2] + 16)); let first = if d.is_zero() { None } else if i(1) & 1 != 0 { Some(moment(a[2] + 16, false)) } else { Some(Instant::now() + d) }; let o = signal::timer_set(i(0), first, e)?; if a[3] != 0 { timespec(a[3], o.0); timespec(a[3] + 16, o.1); } Ok(0) }
        117 => Err(EPERM),
        118 | 119 => Ok(0), 120 => Ok(0), 121 => { put(a[1], 0i32); Ok(0) } 122 => Ok(0), 123 => { let k = std::thread::available_parallelism().map_or(4, |x| x.get()).min(8); let len = a[1].min(128); slice_mut(a[2], len).fill(0); if len < 8 { return Err(EINVAL) } put(a[2], (1u64 << k) - 1); Ok(len) }
        124 => { std::thread::yield_now(); Ok(0) } 125 => Ok(if matches!(i(0), 1 | 2) { 99 } else { 0 }), 126 => Ok(matches!(i(0), 1 | 2) as u64), 140 => Ok(0), 141 => Ok(20),
        129 | 130 | 131 => { let (s, t) = if n == 131 { (i(2), a[1] as u32) } else { (i(1), if n == 129 { g.tid } else { a[0] as u32 }) }; if !(0..=64).contains(&s) { return Err(EINVAL) } if s != 0 { signal::send(t, Sig { no: s, code: -6, from: std::process::id(), extra: crate::vm::config().uid as i32, value: 0 }); } Ok(0) }
        138 | 240 => { let (t, s, p) = if n == 240 { (a[1] as u32, i(2), a[3]) } else { (g.tid, i(1), a[2]) }; signal::send(t, Sig { no: s, code: get(p + 8), from: get(p + 16), extra: get(p + 20), value: get(p + 24) }); Ok(0) }
        132 => { if a[1] != 0 { for k in 0..3 { put(a[1] + k * 8, g.altstack[k as usize]); } } if a[0] != 0 { for k in 0..3 { g.altstack[k as usize] = get(a[0] + k * 8); } } Ok(0) }
        134 => { let s = i(0) as usize; if s == 0 || s > 64 { return Err(EINVAL) } let mut l = ACTIONS.lock().unwrap(); if a[2] != 0 { for k in 0..4 { put(a[2] + k as u64 * 8, l[s][k]); } } if a[1] != 0 { for k in 0..4 { l[s][k] = get(a[1] + k as u64 * 8); } } Ok(0) }
        135 => { if a[2] != 0 { put(a[2], g.mask); } if a[1] != 0 { let m: u64 = get(a[1]); g.mask = match i(0) { 0 => g.mask | m, 1 => g.mask & !m, _ => m }; } Ok(0) }
        136 => { if a[0] != 0 { put(a[0], 0u64); } Ok(0) } 133 => { let s = signal::wait(g.tid, !get::<u64>(a[0]), None)?; signal::handle(g, s, 0); Err(EINTR) }
        137 => { let s = signal::wait(g.tid, get(a[0]), if a[2] == 0 { None } else { Some(span(a[2])) })?; if a[1] != 0 { signal::info(a[1], &s); } Ok(s.no as u64) }
        153 => { let t = cpu_time(false).as_millis() as u64 / 10; for k in 0..4 { put(a[0] + k * 8, if k == 0 { t } else { 0 }); } Ok(super::cpu::now() / 10_000_000) }
        160 => { for (k, s) in ["Linux", "localhost", "4.14.186", "#1 SMP PREEMPT", "aarch64", "localdomain"].iter().enumerate() { let d = slice_mut(a[0] + k as u64 * 65, 65); d.fill(0); d[..s.len()].copy_from_slice(s.as_bytes()); } Ok(0) }
        163 | 261 => { let (w, o) = if n == 163 { (i(0), a[1]) } else { (i(1), a[3]) }; if o != 0 { let v: (u64, u64) = match w { 3 => (8 << 20, !0), 7 => (32768, 32768), 6 => (30000, 30000), _ => (!0, !0) }; put(o, v.0); put(o + 8, v.1); } Ok(0) } 164 => Ok(0),
        165 => { slice_mut(a[1], 144).fill(0); let t = cpu_time(i(0) == 1); put(a[1], t.as_secs()); put(a[1] + 8, t.subsec_micros() as u64); Ok(0) }
        166 => Ok(0o77),
        167 => match i(0) {
            15 => { g.name = cstr(a[1]); crate::prof::name(&g.name); Ok(0) } 16 => { let d = slice_mut(a[1], 16); d.fill(0); let k = g.name.len().min(15); d[..k].copy_from_slice(&g.name.as_bytes()[..k]); Ok(0) }
            0x53564d41 => { mem::name(a[2], a[3], &if a[4] == 0 { String::new() } else { format!("[anon:{}]", cstr(a[4])) }); Ok(0) }
            3 => Ok(0), 4 | 36 | 38 | 8 | 1 | 24 | 0x59616d61 => Ok(0), 39 => Ok(1), 21 => Ok(0), _ => Err(EINVAL), // помеченных указателей (55) и seccomp нет
        },
        168 => { if a[0] != 0 { put(a[0], 0u32); } if a[1] != 0 { put(a[1], 0u32); } Ok(0) }
        169 => { if a[0] != 0 { let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap(); put(a[0], t.as_secs()); put(a[0] + 8, t.subsec_micros() as u64); } Ok(0) }
        172 => Ok(std::process::id() as u64), 173 => Ok(1), 174..=177 => Ok(crate::vm::config().uid as u64), 178 => Ok(g.tid as u64), 143..=152 => Ok(0), 154 | 155 => Ok(std::process::id() as u64), 158 => Ok(0),
        179 => { slice_mut(a[0], 112).fill(0); put(a[0], super::cpu::now() / 1_000_000_000); put(a[0] + 32, 4u64 << 30); put(a[0] + 40, 2u64 << 30); put(a[0] + 80, 400u16); put(a[0] + 104, 1u32); Ok(0) }
        198 => {
            // AF_UNIX и AF_NETLINK: второй конец держим у себя — за ним служба, о которой попросят (`local`)
            if matches!(i(0), 1 | 16) { let (x, y) = posix::socketpair(if i(1) & O_NONBLOCK != 0 { O_NONBLOCK } else { 0 })?; let mut g = PEERS.lock().unwrap(); g.retain(|p| p.0 != x || { let _ = posix::close(p.1); false }); g.push((x, y)); return Ok(x as u64) } fdr(net::socket(i(0), i(1) & 0xf, i(2)).inspect(|&h| if i(1) & O_NONBLOCK != 0 { posix::get(h).unwrap().flags.fetch_or(O_NONBLOCK as u32, Relaxed); })) }
        199 => { let (x, y) = posix::socketpair(i(1) & !0xf)?; put(a[3], x); put(a[3] + 4, y); Ok(0) }
        200 | 203 | 204 | 206 if let Some(v) = local(n, fd, &a) => v,
        200 => { let s = addr_in(a[1], a[2])?; z(net::with(fd, |x, _| x.bind(s))) } 201 => z(net::with(fd, |x, _| posix::io_(x.sk().listen(i(1).clamp(1, 128))))),
        202 | 242 => { let (h, p) = net::with(fd, |x, nb| x.accept(nb))?; addr_out(p, a[1], a[2]); if n == 242 && i(3) & O_NONBLOCK != 0 { posix::get(h)?.flags.fetch_or(O_NONBLOCK as u32, Relaxed); } Ok(h as u64) }
        203 => { let s = addr_in(a[1], a[2])?; z(net::with(fd, |x, nb| x.connect(s, nb))) }
        204 => { addr_out(Some(net::with(fd, |x, _| x.local())?), a[1], a[2]); Ok(0) } 205 => { addr_out(Some(net::with(fd, |x, _| x.peer())?), a[1], a[2]); Ok(0) }
        206 => { if a[4] == 0 { if let Ok(d) = posix::get(fd) { if !matches!(d.kind, Kind::Net(_)) { return f(posix::write(fd, slice(a[1], a[2]))) } } } let to = if a[4] == 0 { None } else { Some(addr_in(a[4], a[5])?) }; f(net::with(fd, |x, nb| x.send(slice(a[1], a[2]), to, i(3), nb || i(3) & 0x40 != 0))) }
        207 => { if let Ok(d) = posix::get(fd) { if !matches!(d.kind, Kind::Net(_)) { return f(posix::read(fd, slice_mut(a[1], a[2]))) } } let (k, p) = net::with(fd, |x, nb| x.recv(slice_mut(a[1], a[2]), i(3), nb || i(3) & 0x40 != 0))?; addr_out(p, a[4], a[5]); Ok(k as u64) }
        208 => { let v = if a[4] >= 4 { get::<i32>(a[3]) } else { 0 }; let _ = net::with(fd, |x, _| x.set_opt(i(1), i(2), v)); Ok(0) } 209 => { let v = net::with(fd, |x, _| x.get_opt(i(1), i(2)))?; put(a[3], v); put(a[4], 4u32); Ok(0) }
        210 => z(net::with(fd, |x, _| x.shutdown(i(1)))),
        211 | 212 => {
            let (nm, nl, v, vn) = (get::<u64>(a[1]), get::<u32>(a[1] + 8) as u64, get::<u64>(a[1] + 16), get::<u64>(a[1] + 24)); let v = iov(v, vn); let nb2 = i(2) & 0x40 != 0;
            if n == 211 { let b: Vec<u8> = v.iter().flat_map(|x| slice(x.0, x.1).iter().copied()).collect(); let to = if nm == 0 { None } else { Some(addr_in(nm, nl)?) }; f(match &posix::get(fd)?.kind { Kind::Net(_) => net::with(fd, |x, nb| x.send(&b, to, i(2), nb || nb2)), _ => posix::write(fd, &b) }) }
            else {
                let mut b = vec![0; v.iter().map(|x| x.1 as usize).sum()]; let (k, p) = match &posix::get(fd)?.kind { Kind::Net(_) => net::with(fd, |x, nb| x.recv(&mut b, i(2), nb || nb2))?, _ => (posix::read(fd, &mut b)?, None) };
                let mut o = 0; for (p, l) in v { let c = (l as usize).min(k - o); slice_mut(p, c as u64).copy_from_slice(&b[o..o + c]); o += c; } addr_out(p, nm, if nm == 0 { 0 } else { a[1] + 8 }); put(a[1] + 40, 0u64); put(a[1] + 48, 0u32); Ok(k as u64)
            }
        }
        214 => Ok(0),
        215 => z(mem::unmap(a[0], a[1])), 216 => mem::remap(a[0], a[1], a[2], i(3)), 222 => mem::map(a[0], a[1], i(2), i(3), i(4), a[5]), 226 => z(mem::protect(a[0], a[1], i(2))), 227 => { mem::synced(a[0], a[1]); Ok(0) } 228..=231 => Ok(0),
        232 => { slice_mut(a[2], a[1].div_ceil(4096)).fill(1); Ok(0) } 233 => { if matches!(i(2), 4 | 8) { mem::forget(a[0], a[1]); } Ok(0) }
        220 => super::spawn(g, a), 221 | 281 => Err(EACCES), 260 => Err(10),
        // process_vm_readv: библиотеки так проверяют чужой указатель, прежде чем по нему сходить; читаем только себя
        270 => {
            if a[0] as u32 != std::process::id() { return Err(3) } let vecs = |p: u64, n: u64| (0..n.min(1024)).map(move |i| unsafe { get::<[u64; 2]>(p + i * 16) }); let (mut to, mut done) = (vecs(a[1], a[2]), 0); let Some(mut l) = to.next() else { return Ok(0) };
            for [mut r, mut n] in vecs(a[3], a[4]) { while n > 0 { if l[1] == 0 { let Some(x) = to.next() else { return Ok(done) }; l = x; continue } let k = n.min(l[1]).min(4096 - r % 4096); if !peek(r, l[0], k) { return if done == 0 { Err(14) } else { Ok(done) } } r += k; n -= k; l = [l[0] + k, l[1] - k]; done += k; } } Ok(done)
        }
        278 => { posix::random(slice_mut(a[0], a[1])); Ok(a[1]) }
        279 => { let p = format!("/data/local/tmp/.memfd{:x}", super::cpu::now()); let h = posix::open(&p, O_RDWR | O_CREAT | O_EXCL, 0o600)?; let _ = posix::unlink(&p); Ok(h as u64) }
        _ => { let mut u = UNKNOWN.lock().unwrap(); if !u.contains(&n) { u.push(n); eprintln!("нет системного вызова {n} ({:x}, {:x}, {:x})", a[0], a[1], a[2]); } Err(ENOSYS) }
    }
} }
fn cpu_time(thread: bool) -> Duration {
    #[cfg(unix)] unsafe { let mut t: libc::timespec = std::mem::zeroed(); libc::clock_gettime(if thread { libc::CLOCK_THREAD_CPUTIME_ID } else { libc::CLOCK_PROCESS_CPUTIME_ID }, &mut t); Duration::new(t.tv_sec as u64, t.tv_nsec as u32) }
    #[cfg(windows)] unsafe {
        use windows_sys::Win32::{Foundation::FILETIME, System::Threading::*}; let mut f: [FILETIME; 4] = std::mem::zeroed(); let p = f.as_mut_ptr();
        if thread { GetThreadTimes(GetCurrentThread(), p, p.add(1), p.add(2), p.add(3)); } else { GetProcessTimes(GetCurrentProcess(), p, p.add(1), p.add(2), p.add(3)); }
        let v = |f: FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64; Duration::from_nanos((v(f[2]) + v(f[3])) * 100)
    }
}
