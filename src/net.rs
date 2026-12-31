//! Сокеты, eventfd, epoll и ожидание готовности сразу многих дескрипторов.
use crate::posix::{self, *};
use socket2::{Domain, Protocol, SockAddr, Socket, Type};
use std::{
    mem::MaybeUninit,
    net::{IpAddr, Shutdown, SocketAddr, ToSocketAddrs, UdpSocket},
    sync::{atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering::*}, Arc, Condvar, Mutex, OnceLock},
    time::{Duration, Instant},
};

pub const POLLIN: i32 = 1;
pub const POLLOUT: i32 = 4;
pub const POLLERR: i32 = 8;
pub const POLLHUP: i32 = 16;
pub const POLLNVAL: i32 = 32;

pub struct Sock {
    pub s: Socket,
    pub stream: bool,
    pub v6: bool,
    closed: AtomicBool,
    /// Ошибка подключения для SO_ERROR (Linux).
    pub error: AtomicI32,
    pub connecting: AtomicBool,
    pub rcv_timeout: AtomicU32,
    pub snd_timeout: AtomicU32,
    /// Соединение идёт через прокси хозяина
    tunnel: OnceLock<Arc<Tunnel>>,
}
struct Tunnel { busy: AtomicBool, error: AtomicI32, to: SocketAddr, s: OnceLock<Socket> }
/// Прокси хозяина (127.0.0.1): наружу все соединения открывает он.
pub struct Proxy { pub port: u16, pub auth: String }
static PROXY: OnceLock<Proxy> = OnceLock::new();
pub fn set_proxy(port: u16, user: &str, pass: &str) { let mut a = String::new(); let b = format!("{user}:{pass}").into_bytes(); const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    for c in b.chunks(3) { let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32; for k in 0..4 { a.push(if k <= c.len() { T[(n >> (18 - k * 6) & 63) as usize] as char } else { '=' }) } }
    let _ = PROXY.set(Proxy { port, auth: a }); }
fn outside(a: &SocketAddr) -> bool { !match a.ip() { IpAddr::V4(x) => x.is_loopback() || x.is_unspecified(), IpAddr::V6(x) => x.is_loopback() || x.is_unspecified() || x.to_ipv4_mapped().is_some_and(|x| x.is_loopback()) } }
/// Мы в песочнице (`jail.rs`): сети нет, соединения с прокси приходят снаружи.
pub static JAILED: AtomicBool = AtomicBool::new(false);
static ASKED: Mutex<Vec<(u32, std::sync::mpsc::Sender<String>)>> = Mutex::new(Vec::new());
/// Попросить соединение с прокси хозяина.
fn dial() -> E<Socket> {
    static N: AtomicU32 = AtomicU32::new(1); let n = N.fetch_add(1, SeqCst); let (tx, rx) = std::sync::mpsc::channel(); ASKED.lock().unwrap().push((n, tx));
    crate::host::say(serde_json::json!({"e": "dial", "n": n})); let r = rx.recv_timeout(Duration::from_secs(15)); ASKED.lock().unwrap().retain(|x| x.0 != n);
    let s = crate::jail::socket(&r.map_err(|_| ETIMEDOUT)?).ok_or(ECONNREFUSED)?; io_(s.set_nonblocking(true))?; Ok(s)
}
/// Пришло соединение на просьбу `n`.
pub fn handed(n: u32, info: &str) { if let Some(x) = ASKED.lock().unwrap().iter().find(|x| x.0 == n) { let _ = x.1.send(info.into()); } }
/// Имена, которым выданы адреса внутри движка: 198.18.0.0/15 (зарезервирован, в интернете не бывает) + номер.
static NAMES: Mutex<Vec<String>> = Mutex::new(Vec::new());
const FAKE: u32 = 198 << 24 | 18 << 16;
/// Адреса имени. Через прокси имя наружу не спрашиваем: запрос DNS мимо прокси выдал бы и адрес человека, и куда он идёт. Приложение
/// получает внутренний адрес, а в прокси уходит само имя — найдёт его прокси.
pub fn resolve(host: &str) -> Vec<IpAddr> {
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    if PROXY.get().is_none() || h == "localhost" || h.ends_with(".localhost") { return (host, 0).to_socket_addrs().map(|v| v.map(|a| a.ip()).collect()).unwrap_or_default() }
    // имя попадёт в запрос к прокси: ничего, кроме букв имени
    if h.is_empty() || h.len() > 253 || !h.contains('.') || !h.bytes().all(|c| c.is_ascii_alphanumeric() || b".-_".contains(&c)) { return vec![] }
    let mut n = NAMES.lock().unwrap(); let i = n.iter().position(|x| *x == h).unwrap_or_else(|| { n.push(h); n.len() - 1 });
    if i >= 0x1fff0 { n.pop(); return vec![] } vec![IpAddr::V4((FAKE + 1 + i as u32).into())]
}
fn name_of(a: &IpAddr) -> Option<String> { let IpAddr::V4(x) = a else { return None }; NAMES.lock().unwrap().get(u32::from(*x).checked_sub(FAKE + 1)? as usize).cloned() }
/// Договориться с прокси о соединении. Сокет уже подключается к нему.
fn handshake(s: &Socket, to: SocketAddr, auth: &str) -> E<()> {
    let end = Instant::now() + Duration::from_secs(60);
    let wait = |ev: i32| -> E<()> { let left = end.saturating_duration_since(Instant::now()).as_millis() as i32; let mut f = [raw::of(s, ev)]; if raw::poll(&mut f, left) > 0 { Ok(()) } else { Err(ETIMEDOUT) } };
    wait(POLLOUT)?; if let Ok(Some(e)) = s.take_error() { return Err(err(&e)) }
    let ip = match to.ip() { IpAddr::V6(x) => x.to_ipv4_mapped().map_or(IpAddr::V6(x), IpAddr::V4), x => x }; let to = match name_of(&ip) { Some(n) => format!("{n}:{}", to.port()), None => SocketAddr::new(ip, to.port()).to_string() };
    let q = format!("CONNECT {to} HTTP/1.1\r\nHost: {to}\r\nProxy-Authorization: Basic {auth}\r\n\r\n"); let mut at = 0;
    while at < q.len() { match io_(s.send(&q.as_bytes()[at..])) { Ok(n) => at += n, Err(EAGAIN) => wait(POLLOUT)?, Err(e) => return Err(e) } }
    // по байту: сразу за ответом могут идти уже данные сервера
    let mut a: Vec<u8> = vec![];
    while !a.ends_with(b"\r\n\r\n") {
        let mut b = [MaybeUninit::<u8>::uninit()];
        match io_(s.recv(&mut b)) { Ok(0) => return Err(ECONNREFUSED), Ok(_) => a.push(unsafe { b[0].assume_init() }), Err(EAGAIN) => wait(POLLIN)?, Err(e) => return Err(e) } if a.len() > 8192 { return Err(ECONNREFUSED) }
    }
    if a.get(9..12) == Some(b"200") { Ok(()) } else { Err(ECONNREFUSED) }
}

// ---- ожидание ----

struct Waiter { fired: Mutex<bool>, cv: Condvar, port: Mutex<Option<u16>> }
static WAITERS: Mutex<Vec<Arc<Waiter>>> = Mutex::new(Vec::new());
/// Что-то стало готово внутри процесса (труба, eventfd, закрытие): разбудить тех, кто ждёт.
pub fn changed() {
    for w in WAITERS.lock().unwrap().iter() {
        *w.fired.lock().unwrap() = true;
        w.cv.notify_all();
        if let Some(p) = *w.port.lock().unwrap() { BELL.with(|b| { if let Some(b) = b { let _ = b.send_to(&[1], ("127.0.0.1", p)); } }); }
    }
}
thread_local! {
    static BELL: Option<UdpSocket> = UdpSocket::bind("127.0.0.1:0").ok();
    static EAR: Option<UdpSocket> = if bell_works() { UdpSocket::bind("127.0.0.1:0").ok().filter(|s| s.set_nonblocking(true).is_ok()) } else { None };
}

#[cfg(unix)]
mod raw {
    pub type Fd = libc::pollfd;
    pub fn of(s: &impl std::os::fd::AsRawFd, ev: i32) -> Fd { Fd { fd: s.as_raw_fd(), events: (if ev & 1 != 0 { libc::POLLIN } else { 0 }) | (if ev & 4 != 0 { libc::POLLOUT } else { 0 }), revents: 0 } }
    pub fn poll(v: &mut [Fd], ms: i32) -> i32 { unsafe { libc::poll(v.as_mut_ptr(), v.len() as _, ms) } }
    pub fn got(f: &Fd) -> i32 { let r = f.revents; (r & libc::POLLIN != 0) as i32 | (r & libc::POLLOUT != 0) as i32 * 4 | (r & libc::POLLERR != 0) as i32 * 8 | (r & libc::POLLHUP != 0) as i32 * 16 }
}
#[cfg(windows)]
mod raw {
    use windows_sys::Win32::Networking::WinSock::*;
    pub type Fd = WSAPOLLFD;
    pub fn of(s: &impl std::os::windows::io::AsRawSocket, ev: i32) -> Fd { Fd { fd: s.as_raw_socket() as _, events: (if ev & 1 != 0 { POLLRDNORM } else { 0 }) | (if ev & 4 != 0 { POLLWRNORM } else { 0 }), revents: 0 } }
    pub fn poll(v: &mut [Fd], ms: i32) -> i32 { unsafe { WSAPoll(v.as_mut_ptr(), v.len() as u32, ms) } }
    pub fn got(f: &Fd) -> i32 { let r = f.revents; (r & POLLRDNORM != 0) as i32 | (r & POLLWRNORM != 0) as i32 * 4 | (r & POLLERR != 0) as i32 * 8 | (r & POLLHUP != 0) as i32 * 16 }
}

/// Доходит ли сообщение самому себе через 127.0.0.1. В песочнице Windows это может быть закрыто — тогда ждём короткими кусками.
fn bell_works() -> bool { static B: OnceLock<bool> = OnceLock::new(); *B.get_or_init(|| { let go = || -> std::io::Result<bool> { let (a, b) = (UdpSocket::bind("127.0.0.1:0")?, UdpSocket::bind("127.0.0.1:0")?); a.set_read_timeout(Some(Duration::from_millis(300)))?; b.send_to(&[7], a.local_addr()?)?; let mut x = [0; 4]; Ok(a.recv(&mut x)? == 1) }; go().unwrap_or(false) }) }

fn ready_now(d: &Desc) -> Option<i32> {
    Some(match &d.kind {
        Kind::Pipe(r, w) => pipe_ready(r, w),
        Kind::Net(s) => return if s.closed.load(Relaxed) { Some(POLLHUP | POLLIN) } else if let Some(t) = s.tunnel.get() { if t.busy.load(SeqCst) { Some(0) } else if t.error.load(SeqCst) != 0 { Some(POLLERR | POLLHUP | POLLIN | POLLOUT) } else { None } } else { None },
        Kind::Event(e) => e.ready(),
        Kind::Std(0) => 0,
        _ => POLLIN | POLLOUT,
    })
}

/// Подождать события. `events` и результат — в битах POLL*. Возвращает число готовых. `ms` < 0 — сколько угодно.
pub fn poll(v: &[(i32, i32)], out: &mut [i32], ms: i32, stop: &AtomicBool) -> E<usize> {
    let until = deadline(ms);
    let descs: Vec<Option<Arc<Desc>>> = v.iter().map(|&(fd, _)| if fd < 0 { None } else { posix::get(fd).ok() }).collect();
    let me = Arc::new(Waiter { fired: Mutex::new(false), cv: Condvar::new(), port: Mutex::new(None) });
    let mut registered = false;
    let r = loop {
        *me.fired.lock().unwrap() = false;
        let mut n = 0;
        let mut net: Vec<(usize, raw::Fd)> = vec![];
        for (i, d) in descs.iter().enumerate() {
            out[i] = 0;
            let Some(d) = d else { if v[i].0 >= 0 { out[i] = POLLNVAL; n += 1; } continue };
            match ready_now(d) {
                Some(r) => { out[i] = r & (v[i].1 | POLLERR | POLLHUP); if out[i] != 0 { n += 1; } }
                None => if let Kind::Net(s) = &d.kind { net.push((i, raw::of(s.sk(), v[i].1))) },
            }
        }
        let left = until.map(|u| u.saturating_duration_since(Instant::now()));
        let done = n > 0 || left.is_some_and(|l| l.is_zero()) || stop.load(Relaxed);
        if !done && !registered {
            // записаться и проверить ещё раз: событие могло случиться до записи
            if !net.is_empty() { EAR.with(|e| *me.port.lock().unwrap() = e.as_ref().and_then(|e| e.local_addr().ok()).map(|a| a.port())); }
            WAITERS.lock().unwrap().push(me.clone());
            registered = true;
            continue;
        }
        if net.is_empty() {
            if done { break Ok(n); }
            let g = me.fired.lock().unwrap();
            if !*g { match left { None => drop(me.cv.wait(g).unwrap()), Some(l) => drop(me.cv.wait_timeout(g, l).unwrap()) } }
            continue;
        }
        let mut fds: Vec<raw::Fd> = net.iter().map(|x| x.1).collect();
        let deaf = !done && EAR.with(|e| match e { Some(e) => { fds.push(raw::of(e, POLLIN)); false } None => true });
        let wait = if done { 0 } else { left.map_or(-1, |l| (l.as_millis() as i64 + 1).min(i32::MAX as i64) as i32) };
        let wait = if deaf { if *me.fired.lock().unwrap() { continue } if wait < 0 { 20 } else { wait.min(20) } } else { wait };
        raw::poll(&mut fds, wait);
        EAR.with(|e| if let Some(e) = e { let mut b = [0; 8]; while e.recv(&mut b).is_ok() {} });
        for (k, (i, _)) in net.iter().enumerate() {
            let mut g = raw::got(&fds[k]);
            // разрыв и ошибка в Linux видны и как готовность к чтению
            if g & (POLLERR | POLLHUP) != 0 { g |= v[*i].1 & (POLLIN | POLLOUT); }
            out[*i] = g & (v[*i].1 | POLLERR | POLLHUP);
            if out[*i] != 0 { n += 1; }
        }
        if n > 0 || done { break Ok(n); }
    };
    if registered { WAITERS.lock().unwrap().retain(|w| !Arc::ptr_eq(w, &me)); }
    r
}
static NEVER: AtomicBool = AtomicBool::new(false);
pub fn poll_simple(v: &[(i32, i32)], out: &mut [i32], ms: i32) -> E<usize> { poll(v, out, ms, &NEVER) }

// ---- eventfd и epoll ----

pub enum Event {
    Count { v: Mutex<u64>, semaphore: bool, cv: Condvar },
    /// (дескриптор, события, данные)
    Epoll(Mutex<Vec<(i32, u32, u64)>>),
    /// Срабатывает к моменту; период в наносекундах.
    Timer(Mutex<(Option<Instant>, u64)>),
}
impl Event {
    pub fn ready(&self) -> i32 {
        match self {
            Event::Count { v, .. } => (if *v.lock().unwrap() > 0 { POLLIN } else { 0 }) | POLLOUT,
            Event::Timer(s) => if s.lock().unwrap().0.is_some_and(|x| x <= Instant::now()) { POLLIN } else { 0 },
            Event::Epoll(l) => { let l = l.lock().unwrap().clone(); let v: Vec<_> = l.iter().map(|x| (x.0, x.1 as i32 & 5)).collect(); let mut o = vec![0; v.len()]; if poll_simple(&v, &mut o, 0).unwrap_or(0) > 0 { POLLIN } else { 0 } }
        }
    }
    pub fn read(&self, b: &mut [u8], nonblock: bool) -> E<usize> {
        if b.len() < 8 { return Err(EINVAL); }
        match self {
            Event::Count { v, semaphore, cv } => {
                let mut g = v.lock().unwrap();
                while *g == 0 { if nonblock { return Err(EAGAIN); } g = cv.wait(g).unwrap(); }
                let n = if *semaphore { 1 } else { *g };
                *g -= n;
                b[..8].copy_from_slice(&n.to_le_bytes());
                Ok(8)
            }
            Event::Timer(s) => {
                let mut g = s.lock().unwrap();
                match g.0 {
                    Some(x) if x <= Instant::now() => { g.0 = if g.1 > 0 { Some(x + Duration::from_nanos(g.1)) } else { None }; b[..8].copy_from_slice(&1u64.to_le_bytes()); Ok(8) }
                    _ => Err(EAGAIN),
                }
            }
            _ => Err(EINVAL),
        }
    }
    pub fn write(&self, b: &[u8]) -> E<usize> {
        match self {
            Event::Count { v, cv, .. } if b.len() >= 8 => { *v.lock().unwrap() += u64::from_le_bytes(b[..8].try_into().unwrap()); cv.notify_all(); changed(); Ok(8) }
            _ => Err(EINVAL),
        }
    }
}
pub fn eventfd(n: u32, flags: i32) -> i32 { add(Kind::Event(Event::Count { v: Mutex::new(n as u64), semaphore: flags & 1 != 0, cv: Condvar::new() }), flags & O_NONBLOCK, "anon_inode:[eventfd]") }
pub fn epoll_create() -> i32 { add(Kind::Event(Event::Epoll(Mutex::new(vec![]))), 0, "anon_inode:[eventpoll]") }
pub fn epoll_ctl(ep: i32, op: i32, fd: i32, events: u32, data: u64) -> E<()> {
    let d = posix::get(ep)?;
    let Kind::Event(Event::Epoll(l)) = &d.kind else { return Err(EINVAL) };
    let mut l = l.lock().unwrap();
    let at = l.iter().position(|x| x.0 == fd);
    match (op, at) {
        (1, None) => l.push((fd, events, data)),
        (1, Some(_)) => return Err(EEXIST),
        (2, Some(i)) => { l.swap_remove(i); }
        (3, Some(i)) => l[i] = (fd, events, data),
        _ => return Err(ENOENT),
    }
    drop(l);
    changed();
    Ok(())
}
pub fn epoll_wait(ep: i32, max: usize, ms: i32) -> E<Vec<(u32, u64)>> {
    let d = posix::get(ep)?;
    let Kind::Event(Event::Epoll(l)) = &d.kind else { return Err(EINVAL) };
    let list = l.lock().unwrap().clone();
    let v: Vec<_> = list.iter().map(|x| (x.0, x.1 as i32 & 5)).collect();
    let mut o = vec![0; v.len()];
    poll_simple(&v, &mut o, ms)?;
    let mut out = vec![];
    for (i, r) in o.iter().enumerate() {
        if *r != 0 && *r != POLLNVAL && out.len() < max {
            out.push((*r as u32, list[i].2));
            // EPOLLONESHOT: сработал — до epoll_ctl(MOD) молчит
            if list[i].1 & 1 << 30 != 0 { for x in l.lock().unwrap().iter_mut() { if x.0 == list[i].0 { x.1 = 0; } } }
        }
    }
    Ok(out)
}

// ---- сокеты ----

fn err(e: &std::io::Error) -> i32 {
    #[cfg(unix)]
    if e.raw_os_error() == Some(libc::EINPROGRESS) { return EINPROGRESS; }
    #[cfg(windows)]
    if e.raw_os_error() == Some(10035) { return EAGAIN; }
    #[cfg(unix)]
    if e.raw_os_error() == Some(libc::EISCONN) { return EISCONN; }
    #[cfg(windows)]
    if e.raw_os_error() == Some(10056) { return EISCONN; }
    errno(e)
}
fn io_<T>(r: std::io::Result<T>) -> E<T> { r.map_err(|e| err(&e)) }

pub fn socket(domain: i32, ty: i32, _proto: i32) -> E<i32> {
    let d = match domain { 2 => Domain::IPV4, 10 => Domain::IPV6, _ => return Err(97) };
    let stream = ty & 15 == 1;
    let s = io_(Socket::new(d, if stream { Type::STREAM } else { Type::DGRAM }, Some(if stream { Protocol::TCP } else { Protocol::UDP })))?;
    // Android ждёт, что сокет IPv6 принимает и адреса IPv4
    if domain == 10 { let _ = s.set_only_v6(false); }
    io_(s.set_nonblocking(true))?;
    Ok(add(Kind::Net(Sock::new(s, stream, domain == 10)), O_RDWR | ty & O_NONBLOCK, "socket:"))
}
impl Sock {
    pub fn new(s: Socket, stream: bool, v6: bool) -> Sock { Sock { s, stream, v6, closed: AtomicBool::new(false), error: AtomicI32::new(0), connecting: AtomicBool::new(false), tunnel: OnceLock::new(), rcv_timeout: AtomicU32::new(0), snd_timeout: AtomicU32::new(0) } }
    /// Сокет системы: свой или готовое соединение, полученное снаружи песочницы.
    pub fn sk(&self) -> &Socket { self.tunnel.get().and_then(|t| t.s.get()).unwrap_or(&self.s) }
    /// Закрытие из другого потока: те, кто ждёт на этом сокете, должны очнуться.
    pub fn closing(&self) { self.closed.store(true, SeqCst); let _ = self.sk().shutdown(Shutdown::Both); }
    /// Ждать готовности; сокеты системы всегда неблокирующие, блокирует — сам движок.
    fn wait(&self, ev: i32, limit: u32) -> E<()> {
        let until = if limit == 0 { None } else { Some(Instant::now() + Duration::from_millis(limit as u64)) };
        loop {
            if self.closed.load(SeqCst) { return Err(EBADF); }
            let left = until.map_or(250, |u| u.saturating_duration_since(Instant::now()).as_millis().min(250) as i32);
            let mut f = [raw::of(self.sk(), ev)];
            if raw::poll(&mut f, left) > 0 { return Ok(()); }
            if until.is_some_and(|u| u <= Instant::now()) { return Err(EAGAIN); }
        }
    }
    fn addr(&self, a: SocketAddr) -> SocketAddr { match a { SocketAddr::V4(x) if self.v6 => SocketAddr::new(x.ip().to_ipv6_mapped().into(), x.port()), a => a } }
    pub fn connect(&self, a: SocketAddr, nonblock: bool) -> E<()> {
        if let (Some(p), true) = (PROXY.get(), outside(&a)) {
            // UDP мимо прокси выдал бы настоящий адрес: приложения сами переходят с QUIC на TCP
            if !self.stream { return Err(ENETUNREACH) }
            if let Some(t) = self.tunnel.get() { return Err(if t.busy.load(SeqCst) { EALREADY } else { EISCONN }) }
            let t = Arc::new(Tunnel { busy: AtomicBool::new(true), error: AtomicI32::new(0), to: a, s: OnceLock::new() }); let _ = self.tunnel.set(t.clone());
            let jailed = JAILED.load(Relaxed);
            // из песочницы наружу не подключиться: готовое соединение с прокси даёт тот, кто нас запустил
            let link = if jailed { None } else { match io_(self.s.connect(&SockAddr::from(self.addr(SocketAddr::from(([127, 0, 0, 1], p.port)))))) { Ok(()) | Err(EINPROGRESS | EAGAIN) => {} Err(e) => return Err(e) } Some(io_(self.s.try_clone())?) };
            let go = move |t: &Tunnel| -> E<()> { match link { Some(s) => handshake(&s, a, &p.auth), None => { let s = dial()?; let _ = s.set_tcp_nodelay(true); handshake(t.s.get_or_init(|| s), a, &p.auth) } } };
            if !nonblock { let r = go(&t); t.busy.store(false, SeqCst); return r }
            self.connecting.store(true, Relaxed);
            std::thread::spawn(move || { if let Err(e) = go(&t) { t.error.store(e, SeqCst) } t.busy.store(false, SeqCst); changed(); });
            return Err(EINPROGRESS)
        }
        match io_(self.sk().connect(&SockAddr::from(self.addr(a)))) {
            Ok(()) => return Ok(()),
            Err(EINPROGRESS | EAGAIN) => {}
            Err(e) => return Err(e),
        }
        self.connecting.store(true, Relaxed);
        if nonblock { return Err(EINPROGRESS); }
        self.wait(POLLOUT, self.snd_timeout.load(Relaxed)).map_err(|e| if e == EAGAIN { ETIMEDOUT } else { e })?;
        match self.take_error() { 0 => Ok(()), e => Err(e) }
    }
    pub fn take_error(&self) -> i32 {
        let e = self.error.swap(0, Relaxed);
        if e != 0 { return e; }
        if let Some(t) = self.tunnel.get() { let e = t.error.swap(0, Relaxed); if e != 0 { return e } }
        match self.sk().take_error() { Ok(Some(e)) => err(&e), _ => 0 }
    }
    pub fn bind(&self, a: SocketAddr) -> E<()> { io_(self.sk().bind(&SockAddr::from(self.addr(a)))) }
    pub fn accept(&self, nonblock: bool) -> E<(i32, Option<SocketAddr>)> {
        loop {
            match io_(self.sk().accept()) {
                Ok((s, a)) => { io_(s.set_nonblocking(true))?; return Ok((add(Kind::Net(Sock::new(s, true, self.v6)), O_RDWR, "socket:"), a.as_socket())); }
                Err(EAGAIN) if !nonblock => self.wait(POLLIN, self.rcv_timeout.load(Relaxed))?,
                Err(e) => return Err(if self.closed.load(SeqCst) { EBADF } else { e }),
            }
        }
    }
    pub fn recv(&self, b: &mut [u8], flags: i32, nonblock: bool) -> E<(usize, Option<SocketAddr>)> {
        let u: &mut [MaybeUninit<u8>] = unsafe { std::slice::from_raw_parts_mut(b.as_mut_ptr() as _, b.len()) };
        loop {
            let peek = flags & 2 != 0;
            let r = if self.stream { if peek { self.sk().peek(u) } else { self.sk().recv(u) }.map(|n| (n, None)) } else if peek { self.sk().peek_from(u).map(|(n, a)| (n, a.as_socket())) } else { self.sk().recv_from(u).map(|(n, a)| (n, a.as_socket())) };
            match io_(r) {
                Ok(x) => return if self.closed.load(SeqCst) { Err(EBADF) } else { Ok(x) },
                Err(EAGAIN) if !nonblock => self.wait(POLLIN, self.rcv_timeout.load(Relaxed))?,
                Err(e) => return Err(if self.closed.load(SeqCst) { EBADF } else { e }),
            }
        }
    }
    pub fn send(&self, b: &[u8], to: Option<SocketAddr>, _flags: i32, nonblock: bool) -> E<usize> {
        if PROXY.get().is_some() && to.is_some_and(|a| outside(&a)) { return Err(ENETUNREACH) }
        loop {
            match io_(match to { Some(a) => self.sk().send_to(b, &SockAddr::from(self.addr(a))), None => self.sk().send(b) }) {
                Ok(n) => return Ok(n),
                Err(EAGAIN) if !nonblock => self.wait(POLLOUT, self.snd_timeout.load(Relaxed))?,
                Err(e) => return Err(if self.closed.load(SeqCst) { EBADF } else { e }),
            }
        }
    }
    pub fn shutdown(&self, how: i32) -> E<()> { io_(self.sk().shutdown(match how { 0 => Shutdown::Read, 1 => Shutdown::Write, _ => Shutdown::Both })) }
    pub fn local(&self) -> E<SocketAddr> { io_(self.sk().local_addr()).and_then(|a| a.as_socket().ok_or(EINVAL)).or_else(|e| if cfg!(windows) { Ok(if self.v6 { "[::]:0" } else { "0.0.0.0:0" }.parse().unwrap()) } else { Err(e) }) }
    pub fn peer(&self) -> E<SocketAddr> { if let Some(t) = self.tunnel.get() { return if t.busy.load(SeqCst) { Err(ENOTCONN) } else { Ok(t.to) } } io_(self.sk().peer_addr())?.as_socket().ok_or(ENOTCONN) }
    pub fn get_opt(&self, level: i32, opt: i32) -> E<i32> {
        Ok(match (level, opt) {
            (1, 3) => if self.stream { 1 } else { 2 },
            (1, 4) => self.take_error(),
            (1, 2) => io_(self.sk().reuse_address())? as i32,
            (1, 6) => io_(self.sk().broadcast())? as i32,
            (1, 7) => io_(self.sk().send_buffer_size())? as i32,
            (1, 8) => io_(self.sk().recv_buffer_size())? as i32,
            (1, 9) => io_(self.sk().keepalive())? as i32,
            (1, 39) => if self.v6 { 10 } else { 2 },
            (6, 1) => io_(self.sk().tcp_nodelay())? as i32,
            (41, 26) => 0,
            _ => 0,
        })
    }
    pub fn set_opt(&self, level: i32, opt: i32, v: i32) -> E<()> {
        match (level, opt) {
            // в Windows SO_REUSEADDR отдаёт занятый порт чужому процессу — там он не нужен
            (1, 2) => if cfg!(unix) { io_(self.sk().set_reuse_address(v != 0)) } else { Ok(()) },
            (1, 6) => io_(self.sk().set_broadcast(v != 0)),
            (1, 7) => io_(self.sk().set_send_buffer_size(v as usize)),
            (1, 8) => io_(self.sk().set_recv_buffer_size(v as usize)),
            (1, 9) => io_(self.sk().set_keepalive(v != 0)),
            (6, 1) => io_(self.sk().set_tcp_nodelay(v != 0)),
            _ => Ok(()),
        }
    }
}
/// Сокет по номеру.
pub fn with<T>(fd: i32, f: impl FnOnce(&Sock, bool) -> E<T>) -> E<T> {
    let d = posix::get(fd)?;
    match &d.kind { Kind::Net(s) => f(s, d.nonblock()), _ => Err(ENOTSOCK) }
}
