//! Файлы и дескрипторы «как в Linux» поверх любой системы. Свои номера дескрипторов, свои пути, ошибки — номера Linux.
use std::path::Path;
use std::{
    collections::VecDeque,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::PathBuf,
    sync::{atomic::{AtomicU32, Ordering::*}, Arc, Condvar, Mutex, RwLock},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub const EPERM: i32 = 1;
pub const EROFS: i32 = 30;
pub const ENOENT: i32 = 2;
pub const EINTR: i32 = 4;
pub const EIO: i32 = 5;
pub const EBADF: i32 = 9;
pub const EAGAIN: i32 = 11;
pub const ENOMEM: i32 = 12;
pub const EACCES: i32 = 13;
pub const EEXIST: i32 = 17;
pub const ENODEV: i32 = 19;
pub const ENOTDIR: i32 = 20;
pub const EISDIR: i32 = 21;
pub const EINVAL: i32 = 22;
pub const ENOTTY: i32 = 25;
pub const EFBIG: i32 = 27;
pub const ENOSPC: i32 = 28;
pub const ESPIPE: i32 = 29;
pub const EPIPE: i32 = 32;
pub const ENAMETOOLONG: i32 = 36;
pub const ENOSYS: i32 = 38;
pub const ENOTEMPTY: i32 = 39;
pub const ENOTSOCK: i32 = 88;
pub const EOPNOTSUPP: i32 = 95;
pub const EADDRINUSE: i32 = 98;
pub const EADDRNOTAVAIL: i32 = 99;
pub const ENETUNREACH: i32 = 101;
pub const ECONNABORTED: i32 = 103;
pub const ECONNRESET: i32 = 104;
pub const EISCONN: i32 = 106;
pub const ENOTCONN: i32 = 107;
pub const ETIMEDOUT: i32 = 110;
pub const EALREADY: i32 = 114;
pub const ECONNREFUSED: i32 = 111;
pub const EHOSTUNREACH: i32 = 113;
pub const EINPROGRESS: i32 = 115;

pub const O_WRONLY: i32 = 1;
pub const O_RDWR: i32 = 2;
pub const O_CREAT: i32 = 0o100;
pub const O_EXCL: i32 = 0o200;
pub const O_TRUNC: i32 = 0o1000;
pub const O_APPEND: i32 = 0o2000;
pub const O_NONBLOCK: i32 = 0o4000;
pub const O_DIRECTORY: i32 = 0o40000; // arm64

pub type E<T> = Result<T, i32>;

pub fn errno(e: &io::Error) -> i32 {
    use io::ErrorKind::*;
    match e.kind() {
        NotFound => ENOENT, PermissionDenied => EACCES, AlreadyExists => EEXIST, WouldBlock => EAGAIN, InvalidInput => EINVAL, Interrupted => EINTR, BrokenPipe => EPIPE, ConnectionRefused => ECONNREFUSED,
        ConnectionReset => ECONNRESET, ConnectionAborted => ECONNABORTED, NotConnected => ENOTCONN, AddrInUse => EADDRINUSE, AddrNotAvailable => EADDRNOTAVAIL, TimedOut => ETIMEDOUT, NotADirectory => ENOTDIR,
        IsADirectory => EISDIR, DirectoryNotEmpty => ENOTEMPTY, StorageFull => ENOSPC, FileTooLarge => EFBIG, NetworkUnreachable => ENETUNREACH, HostUnreachable => EHOSTUNREACH, Unsupported => ENOSYS, OutOfMemory => ENOMEM,
        _ => EIO,
    }
}
pub fn io_<T>(r: io::Result<T>) -> E<T> { r.map_err(|e| errno(&e)) }

pub fn error_name(e: i32) -> &'static str {
    match e {
        1 => "Operation not permitted", 2 => "No such file or directory", 4 => "Interrupted system call", 5 => "I/O error", 9 => "Bad file descriptor", 11 => "Try again", 12 => "Out of memory", 13 => "Permission denied",
        17 => "File exists", 19 => "No such device", 20 => "Not a directory", 21 => "Is a directory", 22 => "Invalid argument", 25 => "Not a typewriter", 27 => "File too large", 28 => "No space left on device", 29 => "Illegal seek",
        32 => "Broken pipe", 36 => "File name too long", 38 => "Function not implemented", 39 => "Directory not empty", 88 => "Socket operation on non-socket", 95 => "Operation not supported on transport endpoint", 98 => "Address already in use",
        99 => "Cannot assign requested address", 101 => "Network is unreachable", 103 => "Software caused connection abort", 104 => "Connection reset by peer", 106 => "Transport endpoint is already connected",
        107 => "Transport endpoint is not connected", 110 => "Connection timed out", 111 => "Connection refused", 113 => "No route to host", 115 => "Operation now in progress",
        _ => "Unknown error",
    }
}
/// `ENOENT` — так ошибку пишет android.system.ErrnoException.
pub fn error_code(e: i32) -> &'static str {
    match e {
        1 => "EPERM", 30 => "EROFS", 2 => "ENOENT", 4 => "EINTR", 5 => "EIO", 9 => "EBADF", 11 => "EAGAIN", 12 => "ENOMEM", 13 => "EACCES", 17 => "EEXIST", 19 => "ENODEV", 20 => "ENOTDIR", 21 => "EISDIR", 22 => "EINVAL", 25 => "ENOTTY", 27 => "EFBIG",
        28 => "ENOSPC", 29 => "ESPIPE", 32 => "EPIPE", 36 => "ENAMETOOLONG", 38 => "ENOSYS", 39 => "ENOTEMPTY", 88 => "ENOTSOCK", 95 => "EOPNOTSUPP", 98 => "EADDRINUSE", 99 => "EADDRNOTAVAIL", 101 => "ENETUNREACH", 103 => "ECONNABORTED",
        104 => "ECONNRESET", 106 => "EISCONN", 107 => "ENOTCONN", 110 => "ETIMEDOUT", 111 => "ECONNREFUSED", 113 => "EHOSTUNREACH", 115 => "EINPROGRESS",
        _ => "E?",
    }
}

// ---- пути ----

/// (путь внутри Android, папка на компьютере)
static MOUNTS: RwLock<Vec<(String, PathBuf, bool)>> = RwLock::new(Vec::new());
/// Папки, куда приложению писать нельзя, на диске.
static SEALED: RwLock<Vec<PathBuf>> = RwLock::new(Vec::new());
pub fn mount(inside: &str, outside: impl Into<PathBuf>) { attach(inside, outside.into(), true) }
/// Только для чтения: общее для всех клиентов (система, APK, библиотеки).
pub fn mount_ro(inside: &str, outside: impl Into<PathBuf>) {
    let o = outside.into();
    if let Ok(c) = fs::canonicalize(&o) { SEALED.write().unwrap().push(c); }
    attach(inside, o, false)
}
/// Можно ли менять этот файл. `follow` — правка идёт по ссылке, а не самой ссылки.
pub fn writable(p: &str, follow: bool) -> E<PathBuf> {
    let (n, h) = (normal(p), host(p));
    let hit = MOUNTS.read().unwrap().iter().find(|(i, ..)| n.strip_prefix(i.as_str()).is_some_and(|r| r.is_empty() || r.starts_with('/'))).is_some_and(|m| !m.2);
    // ссылка в никуда: запись создала бы файл там, куда она ведёт
    if follow && fs::symlink_metadata(&h).is_ok_and(|m| m.file_type().is_symlink()) && fs::metadata(&h).is_err() { return Err(EACCES); }
    let real = if follow { fs::canonicalize(&h).ok() } else { None }.or_else(|| Some(fs::canonicalize(h.parent()?).ok()?.join(h.file_name()?)));
    if hit || real.is_some_and(|r| SEALED.read().unwrap().iter().any(|s| r.starts_with(s))) { return Err(EROFS); }
    Ok(h)
}
fn attach(inside: &str, outside: PathBuf, write: bool) {
    let mut g = MOUNTS.write().unwrap();
    g.push((inside.trim_end_matches('/').to_string(), outside, write));
    g.sort_by_key(|m| std::cmp::Reverse(m.0.len()));
}
static CWD: RwLock<String> = RwLock::new(String::new());
pub fn cwd() -> String { let c = CWD.read().unwrap(); if c.is_empty() { "/".into() } else { c.clone() } }
pub fn set_cwd(p: &str) { *CWD.write().unwrap() = p.into(); }

/// Убрать `.`, `..` и повторные `/`.
pub fn normal(p: &str) -> String {
    let full = if p.starts_with('/') { p.to_string() } else { format!("{}/{p}", cwd()) };
    let mut v: Vec<&str> = vec![];
    for x in full.split('/') { match x { "" | "." => {} ".." => { v.pop(); } x => v.push(x) } }
    format!("/{}", v.join("/"))
}
pub fn host(p: &str) -> PathBuf {
    let p = normal(p);
    for (i, o, _) in MOUNTS.read().unwrap().iter() {
        if let Some(rest) = p.strip_prefix(i.as_str()) {
            if rest.is_empty() { return o.clone(); }
            if let Some(r) = rest.strip_prefix('/') { return o.join(safe_name(r)); }
        }
    }
    PathBuf::from(p)
}
/// Windows не хранит в именах `:` и подобное: такие символы кодируются.
fn safe_name(r: &str) -> String {
    if !cfg!(windows) { return r.into(); }
    r.chars().map(|c| match c { ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\\' => char::from_u32(0xf000 + c as u32).unwrap(), c => c }).collect()
}

// ---- дескрипторы ----

#[derive(Default)]
struct PipeState { data: VecDeque<u8>, readers: u32, writers: u32 }
#[derive(Default)]
pub struct Pipe { s: Mutex<PipeState>, cv: Condvar }
const PIPE_MAX: usize = 1 << 16;

pub enum Kind {
    Disk(File),
    Dir,
    /// 0 — ввод, 1 и 2 — вывод
    Std(i32),
    Null,
    Zero,
    Random,
    /// Чтение из первого, запись во второй.
    Pipe(Option<Arc<Pipe>>, Option<Arc<Pipe>>),
    Net(crate::net::Sock),
    Event(crate::net::Event),
    /// Файл, которого нет на диске: /proc, системные библиотеки, свойства
    Mem(Arc<[u8]>, Mutex<usize>),
}
pub struct Desc { pub kind: Kind, pub flags: AtomicU32, pub path: String }
impl Desc { pub fn nonblock(&self) -> bool { self.flags.load(Relaxed) & O_NONBLOCK as u32 != 0 }
    fn writes(&self) -> bool { self.flags.load(Relaxed) & 3 != 0 } }
impl Drop for Desc {
    fn drop(&mut self) {
        if let Kind::Pipe(r, w) = &self.kind {
            if let Some(p) = r { p.s.lock().unwrap().readers -= 1; p.cv.notify_all(); }
            if let Some(p) = w { p.s.lock().unwrap().writers -= 1; p.cv.notify_all(); }
            crate::net::changed();
        }
    }
}

static FDS: Mutex<Vec<Option<Arc<Desc>>>> = Mutex::new(Vec::new());
fn slots() -> std::sync::MutexGuard<'static, Vec<Option<Arc<Desc>>>> {
    let mut g = FDS.lock().unwrap();
    if g.is_empty() { for i in 0..3 { g.push(Some(Arc::new(Desc { kind: Kind::Std(i), flags: AtomicU32::new(O_RDWR as u32), path: String::new() }))); } }
    g
}
pub fn add(kind: Kind, flags: i32, path: &str) -> i32 { insert(Arc::new(Desc { kind, flags: AtomicU32::new(flags as u32), path: path.into() })) }
fn insert(d: Arc<Desc>) -> i32 {
    let mut g = slots();
    match g.iter().position(|x| x.is_none()) { Some(i) => { g[i] = Some(d); i as i32 } None => { g.push(Some(d)); g.len() as i32 - 1 } }
}
pub fn insert_desc(d: Arc<Desc>) -> Option<i32> { Some(insert(d)) }
/// Сколько байт можно прочитать не дожидаясь.
pub fn available(fd: i32) -> E<usize> {
    Ok(match &get(fd)?.kind {
        Kind::Disk(f) => { let mut g = f; let p = io_(g.stream_position())?; (io_(f.metadata())?.len().saturating_sub(p)) as usize }
        Kind::Pipe(Some(p), _) => p.s.lock().unwrap().data.len(),
        Kind::Net(s) => { let mut b = vec![std::mem::MaybeUninit::<u8>::uninit(); 1 << 16]; s.sk().peek(&mut b).unwrap_or(0) }
        _ => 0,
    })
}
pub fn get(fd: i32) -> E<Arc<Desc>> { slots().get(fd as usize).cloned().flatten().ok_or(EBADF) }
pub fn close(fd: i32) -> E<()> { let d = slots().get_mut(fd as usize).and_then(|x| x.take()).ok_or(EBADF)?; gone(d); Ok(()) }
/// Описание больше не числится за номером: если номеров не осталось, сокет закрывается, а ждущие на нём просыпаются.
fn gone(d: Arc<Desc>) {
    if let Kind::Net(s) = &d.kind { if !slots().iter().flatten().any(|x| Arc::ptr_eq(x, &d)) { s.closing(); } }
    let out = (matches!(d.kind, Kind::Disk(_)) && d.writes() && d.path.starts_with("/out/") && !slots().iter().flatten().any(|x| x.writes() && x.path == d.path)).then(|| d.path.clone());
    drop(d); if let Some(p) = out { crate::host::saved(&p) }
    crate::net::changed();
}
pub fn dup(fd: i32) -> E<i32> { let d = get(fd)?; Ok(insert(d)) }
pub fn dup2(fd: i32, to: i32) -> E<i32> {
    let d = get(fd)?;
    if fd == to { return Ok(to); }
    let mut g = slots();
    while g.len() <= to as usize { g.push(None); }
    let old = g[to as usize].replace(d);
    drop(g);
    if let Some(d) = old { gone(d); }
    Ok(to)
}

pub fn open(path: &str, flags: i32, _mode: i32) -> E<i32> {
    if path.is_empty() { return Err(ENOENT); }
    match normal(path).as_str() {
        "/dev/null" => return Ok(add(Kind::Null, flags, path)),
        "/dev/zero" => return Ok(add(Kind::Zero, flags, path)),
        "/dev/urandom" | "/dev/random" => return Ok(add(Kind::Random, flags, path)),
        _ => {}
    }
    let p = host(path);
    if let Some(b) = in_memory(&normal(path)) { return if flags & 3 != 0 { Err(EACCES) } else { Ok(add(Kind::Mem(b, Mutex::new(0)), flags, path)) }; }
    if proc_dir(&normal(path)).is_some() { return if flags & 3 != 0 { Err(EISDIR) } else { Ok(add(Kind::Dir, flags, path)) }; }
    let w = flags & 3;
    if w != 0 || flags & (O_CREAT | O_TRUNC) != 0 { writable(path, true)?; }
    if let Ok(m) = fs::metadata(&p) {
        if m.is_dir() { return if w != 0 { Err(EISDIR) } else { Ok(add(Kind::Dir, flags, path)) }; }
        if flags & O_DIRECTORY != 0 { return Err(ENOTDIR); }
    }
    let mut o = OpenOptions::new();
    o.read(w != O_WRONLY).write(w != 0);
    if w != 0 {
        if flags & O_APPEND != 0 { o.append(true); }
        if flags & O_CREAT != 0 { if flags & O_EXCL != 0 { o.create_new(true); } else { o.create(true); } }
        if flags & O_TRUNC != 0 { o.truncate(true); }
    } else if flags & O_CREAT != 0 && !p.exists() {
        io_(File::create(&p))?;
    }
    Ok(add(Kind::Disk(io_(o.open(&p))?), flags, path))
}
static VIRTUAL: RwLock<Vec<(String, Arc<[u8]>)>> = RwLock::new(Vec::new());
/// Положить файл в систему, не записывая его на диск.
pub fn memory(path: &str, b: Vec<u8>) { let mut g = VIRTUAL.write().unwrap(); g.retain(|x| x.0 != path); g.push((path.into(), b.into())); }
fn in_memory(p: &str) -> Option<Arc<[u8]>> { VIRTUAL.read().unwrap().iter().find(|x| x.0 == p).map(|x| x.1.clone()).or_else(|| crate::vm::proc_file(p).map(|b| b.into())) }

pub fn pipe2(flags: i32) -> E<(i32, i32)> {
    let p = Arc::new(Pipe { s: Mutex::new(PipeState { data: VecDeque::new(), readers: 1, writers: 1 }), cv: Condvar::new() });
    Ok((add(Kind::Pipe(Some(p.clone()), None), flags & O_NONBLOCK, ""), add(Kind::Pipe(None, Some(p)), flags & O_NONBLOCK | O_WRONLY, "")))
}
pub fn socketpair(flags: i32) -> E<(i32, i32)> {
    let mk = || Arc::new(Pipe { s: Mutex::new(PipeState { data: VecDeque::new(), readers: 1, writers: 1 }), cv: Condvar::new() });
    let (a, b) = (mk(), mk());
    Ok((add(Kind::Pipe(Some(a.clone()), Some(b.clone())), flags & O_NONBLOCK | O_RDWR, ""), add(Kind::Pipe(Some(b), Some(a)), flags & O_NONBLOCK | O_RDWR, "")))
}

/// Готовность: 1 — читать, 4 — писать, 16 — закрыт с той стороны.
pub fn pipe_ready(r: &Option<Arc<Pipe>>, w: &Option<Arc<Pipe>>) -> i32 {
    let mut v = 0;
    if let Some(p) = r { let s = p.s.lock().unwrap(); if !s.data.is_empty() { v |= 1; } if s.writers == 0 { v |= 16; } }
    if let Some(p) = w { let s = p.s.lock().unwrap(); if s.data.len() < PIPE_MAX { v |= 4; } if s.readers == 0 { v |= 8; } }
    v
}

pub fn read(fd: i32, b: &mut [u8]) -> E<usize> {
    let d = get(fd)?;
    match &d.kind {
        Kind::Disk(f) => { let mut f = f; io_(f.read(b)) }
        Kind::Dir => Err(EISDIR),
        Kind::Mem(m, at) => { let mut at = at.lock().unwrap(); let m = m.get(*at..).unwrap_or(&[]); let n = m.len().min(b.len()); b[..n].copy_from_slice(&m[..n]); *at += n; Ok(n) }
        Kind::Std(0) => io_(io::stdin().read(b)),
        Kind::Std(_) => Err(EBADF),
        Kind::Null => Ok(0),
        Kind::Zero => { b.fill(0); Ok(b.len()) }
        Kind::Random => { random(b); Ok(b.len()) }
        Kind::Pipe(Some(p), _) => {
            if b.is_empty() { return Ok(0); }
            let mut s = p.s.lock().unwrap();
            while s.data.is_empty() {
                if s.writers == 0 { return Ok(0); }
                if d.nonblock() { return Err(EAGAIN); }
                s = p.cv.wait(s).unwrap();
            }
            let n = b.len().min(s.data.len());
            for (o, x) in b.iter_mut().zip(s.data.drain(..n)) { *o = x; }
            drop(s);
            p.cv.notify_all();
            crate::net::changed();
            Ok(n)
        }
        Kind::Pipe(None, _) => Err(EBADF),
        Kind::Net(s) => s.recv(b, 0, d.nonblock()).map(|x| x.0),
        Kind::Event(e) => e.read(b, d.nonblock()),
    }
}
pub fn write(fd: i32, b: &[u8]) -> E<usize> {
    let d = get(fd)?;
    match &d.kind {
        Kind::Disk(f) => { let mut f = f; io_(f.write(b)) }
        Kind::Std(2) => { io_(io::stderr().write_all(b))?; Ok(b.len()) }
        Kind::Std(1) if crate::host::on() => { io_(io::stderr().write_all(b))?; Ok(b.len()) }
        Kind::Std(1) => { let mut o = io::stdout().lock(); io_(o.write_all(b))?; let _ = o.flush(); Ok(b.len()) }
        Kind::Null | Kind::Zero | Kind::Random => Ok(b.len()),
        Kind::Pipe(_, Some(p)) => {
            let mut at = 0;
            let mut s = p.s.lock().unwrap();
            while at < b.len() {
                if s.readers == 0 { return if at > 0 { Ok(at) } else { Err(EPIPE) }; }
                let room = PIPE_MAX.saturating_sub(s.data.len());
                if room == 0 {
                    if d.nonblock() { break; }
                    s = p.cv.wait(s).unwrap();
                    continue;
                }
                let n = room.min(b.len() - at);
                s.data.extend(&b[at..at + n]);
                at += n;
                p.cv.notify_all();
            }
            drop(s);
            crate::net::changed();
            if at == 0 && !b.is_empty() { Err(EAGAIN) } else { Ok(at) }
        }
        Kind::Net(s) => s.send(b, None, 0, d.nonblock()),
        Kind::Event(e) => e.write(b),
        _ => Err(EBADF),
    }
}
#[cfg(unix)]
fn at_read(f: &File, b: &mut [u8], o: u64) -> io::Result<usize> { std::os::unix::fs::FileExt::read_at(f, b, o) }
#[cfg(unix)]
fn at_write(f: &File, b: &[u8], o: u64) -> io::Result<usize> { std::os::unix::fs::FileExt::write_at(f, b, o) }
// в Windows чтение по смещению двигает текущее место: возвращаем его
#[cfg(windows)]
fn at_read(mut f: &File, b: &mut [u8], o: u64) -> io::Result<usize> { let p = f.stream_position()?; let r = std::os::windows::fs::FileExt::seek_read(f, b, o); f.seek(SeekFrom::Start(p))?; match r { Err(e) if e.raw_os_error() == Some(38) => Ok(0), r => r } }
#[cfg(windows)]
fn at_write(mut f: &File, b: &[u8], o: u64) -> io::Result<usize> { let p = f.stream_position()?; let r = std::os::windows::fs::FileExt::seek_write(f, b, o); f.seek(SeekFrom::Start(p))?; r }

pub fn pread(fd: i32, b: &mut [u8], o: i64) -> E<usize> { match &get(fd)?.kind { Kind::Disk(f) => io_(at_read(f, b, o as u64)), Kind::Mem(m, _) => { let m = m.get(o as usize..).unwrap_or(&[]); let n = m.len().min(b.len()); b[..n].copy_from_slice(&m[..n]); Ok(n) } Kind::Dir => Err(EISDIR), Kind::Null => Ok(0), Kind::Zero => { b.fill(0); Ok(b.len()) } _ => Err(ESPIPE) } }
pub fn pwrite(fd: i32, b: &[u8], o: i64) -> E<usize> { match &get(fd)?.kind { Kind::Disk(f) => io_(at_write(f, b, o as u64)), _ => Err(ESPIPE) } }
pub fn lseek(fd: i32, o: i64, whence: i32) -> E<i64> {
    match &get(fd)?.kind {
        Kind::Disk(f) => { let mut f = f; io_(f.seek(match whence { 0 => if o < 0 { return Err(EINVAL) } else { SeekFrom::Start(o as u64) }, 1 => SeekFrom::Current(o), 2 => SeekFrom::End(o), _ => return Err(EINVAL) })).map(|x| x as i64) }
        Kind::Mem(m, at) => { let mut at = at.lock().unwrap(); let n = match whence { 0 => o, 1 => *at as i64 + o, 2 => m.len() as i64 + o, _ => return Err(EINVAL) }; if n < 0 { return Err(EINVAL) } *at = n as usize; Ok(n) }
        Kind::Null | Kind::Zero => Ok(0),
        _ => Err(ESPIPE),
    }
}
pub fn ftruncate(fd: i32, n: i64) -> E<()> { match &get(fd)?.kind { Kind::Disk(f) => io_(f.set_len(n as u64)), _ => Err(EINVAL) } }
pub fn fsync(fd: i32) -> E<()> { match &get(fd)?.kind { Kind::Disk(f) => { let _ = f.sync_all(); Ok(()) } _ => Ok(()) } }

pub fn random(b: &mut [u8]) {
    #[cfg(unix)]
    { for c in b.chunks_mut(256) { unsafe { libc::getentropy(c.as_mut_ptr() as _, c.len()); } } }
    #[cfg(windows)]
    unsafe { windows_sys::Win32::Security::Cryptography::BCryptGenRandom(std::ptr::null_mut(), b.as_mut_ptr(), b.len() as u32, 2); }
}

// ---- сведения о файлах ----

#[derive(Default, Clone, Copy, Debug)]
pub struct Stat { pub dev: u64, pub ino: u64, pub mode: u32, pub nlink: u64, pub uid: u32, pub gid: u32, pub size: i64, pub atime: (i64, i64), pub mtime: (i64, i64), pub ctime: (i64, i64), pub blksize: i64, pub blocks: i64 }
fn time(t: io::Result<SystemTime>) -> (i64, i64) { t.ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or((0, 0), |d| (d.as_secs() as i64, d.subsec_nanos() as i64)) }
fn from_meta(m: &fs::Metadata, p: &str) -> Stat {
    let ty = if m.is_dir() { 0o040000 } else if m.file_type().is_symlink() { 0o120000 } else { 0o100000 };
    #[cfg(unix)]
    let (perm, ino, nlink, blocks) = { use std::os::unix::fs::MetadataExt; (m.mode() & 0o7777, m.ino(), m.nlink(), m.blocks() as i64) };
    #[cfg(windows)]
    let (perm, ino, nlink, blocks) = {
        // номера файла без открытия нет: берём хеш пути
        let h = p.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
        (if m.is_dir() { 0o771 } else if m.permissions().readonly() { 0o440 } else { 0o660 }, h >> 1, 1, (m.len() as i64 + 511) / 512)
    };
    let _ = p;
    let uid = crate::vm::config().uid;
    Stat { dev: 0xfd05, ino, mode: ty | perm, nlink, uid, gid: uid, size: if m.is_dir() { 4096 } else { m.len() as i64 }, atime: time(m.accessed()), mtime: time(m.modified()), ctime: time(m.modified()), blksize: 4096, blocks }
}
fn device(p: &str) -> Option<Stat> { matches!(p, "/dev/null" | "/dev/zero" | "/dev/urandom" | "/dev/random").then(|| Stat { mode: 0o020666, nlink: 1, ino: 5, blksize: 4096, ..Default::default() }) }
fn mem_stat(p: &str, b: &[u8]) -> Stat { Stat { mode: 0o100444, nlink: 1, ino: p.bytes().fold(7, |h, b| h * 31 % 0xfffff1 + b as u64), size: if p.starts_with("/proc") { 0 } else { b.len() as i64 }, blksize: 4096, ..Default::default() } }
pub fn stat(p: &str, follow: bool) -> E<Stat> {
    if p.is_empty() { return Err(ENOENT); }
    if let Some(s) = device(&normal(p)) { return Ok(s); }
    let n = normal(p);
    if let Some(b) = in_memory(&n) { return Ok(mem_stat(&n, &b)); }
    if proc_dir(&n).is_some() { return Ok(Stat { mode: 0o40555, nlink: 2, ino: 1, blksize: 1024, ..Default::default() }); }
    let h = host(p);
    // «файл/» — ошибка, а не файл
    let m = io_(if follow { fs::metadata(&h) } else { fs::symlink_metadata(&h) })?;
    if p.ends_with('/') && !m.is_dir() { return Err(ENOTDIR); }
    Ok(from_meta(&m, p))
}
pub fn fstat(fd: i32) -> E<Stat> {
    let d = get(fd)?;
    Ok(match &d.kind {
        Kind::Disk(f) => from_meta(&io_(f.metadata())?, &d.path),
        Kind::Dir => return stat(&d.path, true),
        Kind::Mem(b, _) => mem_stat(&normal(&d.path), b),
        Kind::Pipe(Some(_), Some(_)) | Kind::Net(_) => Stat { mode: 0o140777, nlink: 1, blksize: 4096, ..Default::default() },
        Kind::Pipe(..) => Stat { mode: 0o010600, nlink: 1, blksize: 4096, ..Default::default() },
        _ => Stat { mode: 0o020666, nlink: 1, blksize: 4096, ..Default::default() },
    })
}
pub fn access(p: &str, mode: i32) -> E<()> {
    let s = stat(p, true)?;
    let have = (s.mode >> 6) & 7;
    if mode & !(have as i32) & 7 != 0 && (s.mode & 0o170000 != 0o020000) { return Err(EACCES); }
    Ok(())
}
pub fn mkdir(p: &str) -> E<()> { if stat(p, false).is_ok() { return Err(EEXIST); } io_(fs::create_dir(writable(p, false)?)) }
pub fn remove(p: &str) -> E<()> { let h = writable(p, false)?; let m = io_(fs::symlink_metadata(&h))?; if m.is_dir() { io_(fs::remove_dir(h)) } else { unlink_host(&h) } }
pub fn unlink(p: &str) -> E<()> { let h = writable(p, false)?; let m = io_(fs::symlink_metadata(&h))?; if m.is_dir() { Err(EISDIR) } else { unlink_host(&h) } }
fn unlink_host(h: &std::path::Path) -> E<()> {
    match fs::remove_file(h) {
        // Windows не удаляет «только для чтения»
        #[cfg(windows)]
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => { if let Ok(m) = fs::metadata(h) { let mut p = m.permissions(); #[allow(clippy::permissions_set_readonly_false)] p.set_readonly(false); let _ = fs::set_permissions(h, p); } io_(fs::remove_file(h)) }
        r => io_(r),
    }
}
pub fn rename(a: &str, b: &str) -> E<()> { io_(fs::rename(writable(a, false)?, writable(b, false)?)) }
pub fn chmod(p: &str, mode: u32) -> E<()> {
    let h = writable(p, true)?;
    let m = io_(fs::metadata(&h))?;
    let mut x = m.permissions();
    #[cfg(unix)]
    { use std::os::unix::fs::PermissionsExt; x.set_mode(mode); }
    #[cfg(windows)]
    { if m.is_dir() { return Ok(()); } x.set_readonly(mode & 0o200 == 0); }
    io_(fs::set_permissions(h, x))
}
/// Папки /proc: мы сами и наши потоки; чужих процессов приложению не видно (как в Android с hidepid).
fn proc_dir(n: &str) -> Option<Vec<String>> {
    let me = std::process::id().to_string(); let v = |x: &[&str]| Some(x.iter().map(|s| s.to_string()).collect());
    if n == "/proc" { return v(&[&me, "self", "meminfo", "stat"]); }
    let r = n.strip_prefix("/proc/")?; let r = r.strip_prefix("self").or_else(|| r.strip_prefix(me.as_str()))?;
    match r { "" => v(&["cmdline", "maps", "status", "task", "fd"]), "/task" => v(&[&me]), "/fd" => Some((0..1024).filter(|f| get(*f).is_ok()).map(|f| f.to_string()).collect()), _ => None }
}
pub fn list(p: &str) -> E<Vec<String>> {
    if let Some(v) = proc_dir(&normal(p)) { return Ok(v); }
    let mut v = vec![];
    for e in io_(fs::read_dir(host(p)))? { v.push(io_(e)?.file_name().to_string_lossy().chars().map(|c| if cfg!(windows) && (0xf000..0xf080).contains(&(c as u32)) { char::from_u32(c as u32 - 0xf000).unwrap() } else { c }).collect()); }
    let dir = normal(p); for (n, _) in VIRTUAL.read().unwrap().iter() { if let Some(x) = n.strip_prefix(&format!("{}/", dir.trim_end_matches('/'))) { if !x.contains('/') { v.push(x.into()); } } }
    Ok(v)
}
pub fn readlink(p: &str) -> E<String> {
    let n = normal(p);
    if n == "/proc/self/exe" { return Ok("/system/bin/app_process64".into()); }
    if let Some(fd) = n.strip_prefix("/proc/self/fd/").and_then(|x| x.parse().ok()) { let d = get(fd)?; return Ok(d.path.clone()); }
    io_(fs::read_link(host(p))).map(|x| inside(&x).unwrap_or_else(|| x.to_string_lossy().into_owned()))
}
/// Путь внутри Android по пути на компьютере.
fn inside(h: &Path) -> Option<String> {
    let full = |p: &Path| fs::canonicalize(p).unwrap_or_else(|_| p.into());
    if !h.is_absolute() { return None; }
    let m = MOUNTS.read().unwrap();
    let real = full(h);
    m.iter().filter(|x| !x.1.is_relative()).find_map(|(i, o, _)| {
        let r = h.strip_prefix(o).ok().map(Path::to_path_buf).or_else(|| real.strip_prefix(full(o)).ok().map(Path::to_path_buf))?;
        Some(r.components().fold(i.clone(), |a, c| format!("{a}/{}", c.as_os_str().to_string_lossy())))
    })
}
/// Настоящий путь: `/data/user/0` и подобные ссылки у нас не ссылки, поэтому достаточно убрать `..`.
pub fn realpath(p: &str) -> E<String> {
    stat(p, true)?;
    let n = normal(p);
    let mut at = PathBuf::new();
    // разворачивать, только если по дороге есть ссылка: иначе имя, как написано
    for x in n.split('/').skip(1) { at.push("/"); at.push(x); if fs::symlink_metadata(host(&at.to_string_lossy())).is_ok_and(|m| m.is_symlink()) { return inside(&io_(fs::canonicalize(host(p)))?).ok_or(EACCES); } }
    Ok(n)
}
pub fn set_time(p: &str, ms: i64) -> E<()> { let f = io_(OpenOptions::new().append(true).open(writable(p, true)?))?; io_(f.set_modified(UNIX_EPOCH + Duration::from_millis(ms.max(0) as u64))) }

/// Место на диске: (всего, свободно) байт.
pub fn space(p: &str) -> E<(u64, u64)> {
    let mut h = host(p);
    while !h.is_dir() { if !h.pop() { return Err(ENOENT); } } // Windows отвечает только про папки
    #[cfg(unix)]
    unsafe {
        use std::os::unix::ffi::OsStrExt;
        let c = std::ffi::CString::new(h.as_os_str().as_bytes()).map_err(|_| EINVAL)?;
        let mut s: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(c.as_ptr(), &mut s) != 0 { return Err(EIO); }
        #[allow(clippy::unnecessary_cast)]
        Ok((s.f_blocks as u64 * s.f_frsize as u64, s.f_bavail as u64 * s.f_frsize as u64))
    }
    #[cfg(windows)]
    unsafe {
        use std::os::windows::ffi::OsStrExt;
        let w: Vec<u16> = h.as_os_str().encode_wide().chain([0]).collect();
        let (mut free, mut total) = (0, 0);
        if windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(w.as_ptr(), &mut free, &mut total, std::ptr::null_mut()) == 0 {
            // общие папки песочнице закрыты — отвечаем про диск, где данные приложения
            let data = host("/data"); if h != data && data.is_dir() { return space("/data") } return Err(EIO);
        }
        Ok((total, free))
    }
}

pub fn deadline(ms: i32) -> Option<Instant> { if ms < 0 { None } else { Some(Instant::now() + Duration::from_millis(ms as u64)) } }
/// Ещё одно имя того же файла.
pub fn link(old: &str, new: &str) -> E<()> { io_(fs::hard_link(writable(old, true)?, writable(new, false)?)) }
#[cfg(unix)]
pub fn symlink(to: &str, at: &str) -> E<()> {
    // относительная ссылка с `..` на диске увела бы мимо подключённых папок: разворачиваем её по правилам Android
    let h = if to.starts_with('/') { host(to) } else if to.split('/').any(|x| x == "..") { host(&format!("{}/../{to}", normal(at))) } else { PathBuf::from(to) };
    io_(std::os::unix::fs::symlink(h, writable(at, false)?)) }
/// На Windows символическая ссылка требует прав администратора.
#[cfg(windows)]
pub fn symlink(_: &str, _: &str) -> E<()> { Err(EPERM) }
/// Время доступа и изменения, микросекунды.
pub fn set_times(fd: i32, access: i64, modified: i64) -> E<()> {
    let at = |us: i64| if us >= 0 { UNIX_EPOCH + Duration::from_micros(us as u64) } else { UNIX_EPOCH - Duration::from_micros(us.unsigned_abs()) };
    let d = get(fd)?;
    if let Kind::Disk(_) = d.kind { writable(&d.path, true)?; }
    match &d.kind { Kind::Disk(f) => io_(f.set_times(fs::FileTimes::new().set_accessed(at(access)).set_modified(at(modified)))), _ => Ok(()) }
}
pub fn set_path_times(p: &str, access: i64, modified: i64) -> E<()> {
    let at = |us: i64| UNIX_EPOCH + Duration::from_micros(us.max(0) as u64);
    let f = io_(open_meta(&writable(p, true)?))?;
    io_(f.set_times(fs::FileTimes::new().set_accessed(at(access)).set_modified(at(modified))))
}
#[cfg(unix)]
fn open_meta(p: &std::path::Path) -> io::Result<File> { File::open(p) }
/// Папку Windows открывает только с FILE_FLAG_BACKUP_SEMANTICS.
#[cfg(windows)]
fn open_meta(p: &std::path::Path) -> io::Result<File> { use std::os::windows::fs::OpenOptionsExt; OpenOptions::new().access_mode(0x100 | 0x80).custom_flags(0x0200_0000).open(p) }

#[cfg(all(test, unix))]
#[test]
fn shared_files_stay_read_only() {
    let d = std::env::temp_dir().join(format!("droid-ro-{}", std::process::id())); let (s, w) = (d.join("sys"), d.join("own")); fs::create_dir_all(&s).unwrap(); fs::create_dir_all(&w).unwrap(); fs::write(s.join("a"), b"1").unwrap();
    mount_ro("/ro-sys", s.clone()); mount("/rw-own", w.clone());
    assert_eq!(open("/ro-sys/a", O_RDWR, 0), Err(EROFS)); assert_eq!(open("/ro-sys/b", O_RDWR | O_CREAT, 0), Err(EROFS)); assert_eq!(unlink("/ro-sys/a"), Err(EROFS)); assert_eq!(rename("/ro-sys/a", "/rw-own/a"), Err(EROFS)); assert_eq!(rename("/rw-own/x", "/ro-sys/x"), Err(EROFS));
    assert_eq!(link("/ro-sys/a", "/rw-own/hard"), Err(EROFS)); assert_eq!(chmod("/ro-sys/a", 0o777), Err(EROFS));
    // через свою ссылку — тоже нельзя, ни на готовый файл, ни на новый
    symlink("/ro-sys/a", "/rw-own/l").unwrap(); symlink("/ro-sys/new", "/rw-own/n").unwrap();
    assert_eq!(open("/rw-own/l", O_RDWR | O_TRUNC, 0), Err(EROFS)); assert!(open("/rw-own/n", O_RDWR | O_CREAT, 0).is_err()); assert!(!s.join("new").exists());
    let f = open("/ro-sys/a", 0, 0).unwrap(); assert_eq!(set_times(f, 0, 0), Err(EROFS)); assert_eq!(fs::read(s.join("a")).unwrap(), b"1");
    let f = open("/rw-own/ok", O_RDWR | O_CREAT, 0).unwrap(); assert_eq!(write(f, b"x"), Ok(1)); let _ = fs::remove_dir_all(d);
}
