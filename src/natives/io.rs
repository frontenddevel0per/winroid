//! Файлы и сеть: libcore.io.Linux, java.io.UnixFileSystem, sun.nio.
use super::*;
use crate::{heap, jmethod, joff, net, posix::{self, *}, vm};
use lang::nop;
use std::net::{IpAddr, SocketAddr};

fn errno_ex(t: &mut Thread, name: &str, e: i32) -> Exc {
    let r = (|| -> R<Ref> { let n = t.string(name)?; new_with(t, "Landroid/system/ErrnoException;", "(Ljava/lang/String;I)V", &[n, e as u32]) })();
    match r { Ok(o) => t.throw_ref(o), Err(e) => e }
}
fn ok<T>(t: &mut Thread, name: &str, r: E<T>) -> R<T> { r.map_err(|e| errno_ex(t, name, e)) }
fn ioe(t: &mut Thread, e: i32) -> Exc { t.throw("Ljava/io/IOException;", posix::error_name(e)) }

pub fn fd_num(t: &mut Thread, o: Ref) -> R<i32> { if o == 0 { return Ok(-1); } Ok(heap::get(o, joff!(t, "Ljava/io/FileDescriptor;", "descriptor", "I"))) }
pub fn fd_set(t: &mut Thread, o: Ref, v: i32) -> R<()> { heap::put(o, joff!(t, "Ljava/io/FileDescriptor;", "descriptor", "I"), v); Ok(()) }
pub fn new_fd(t: &mut Thread, v: i32) -> R<Ref> { let o = new_with(t, "Ljava/io/FileDescriptor;", "()V", &[])?; fd_set(t, o, v)?; Ok(o) }
fn path(t: &mut Thread, o: Ref) -> R<String> { if o == 0 { return Err(t.npe("path == null")); } Ok(text(o)) }

/// Память массива byte[] или прямого буфера.
fn buffer(t: &mut Thread, o: Ref, off: usize) -> R<*mut u8> {
    if o == 0 { return Err(t.npe("buffer == null")); }
    if class_of(o).is_array() { return Ok(heap::at::<u8>(o, ARRAY_DATA + off)); }
    Ok((heap::get::<i64>(o, joff!(t, "Ljava/nio/Buffer;", "address", "J")) as usize + off) as *mut u8)
}
struct Raw(*mut u8, usize);
impl Raw { fn get(&self) -> &'static mut [u8] { unsafe { std::slice::from_raw_parts_mut(self.0, self.1) } } }

fn stat_object(t: &mut Thread, s: Stat) -> R<Ref> {
    let mut ts = [0; 3];
    for (o, v) in ts.iter_mut().zip([s.atime, s.mtime, s.ctime]) { let (a, b) = (two(v.0), two(v.1)); *o = new_with(t, "Landroid/system/StructTimespec;", "(JJ)V", &[a[0], a[1], b[0], b[1]])?; }
    let mut v: Vec<u32> = vec![];
    v.extend(two(s.dev as i64)); v.extend(two(s.ino as i64)); v.push(s.mode); v.extend(two(s.nlink as i64)); v.push(s.uid); v.push(s.gid); v.extend(two(0)); v.extend(two(s.size)); v.extend(ts); v.extend(two(s.blksize)); v.extend(two(s.blocks));
    new_with(t, "Landroid/system/StructStat;", "(JJIJIIJJLandroid/system/StructTimespec;Landroid/system/StructTimespec;Landroid/system/StructTimespec;JJ)V", &v)
}
fn statvfs_object(t: &mut Thread, (total, free): (u64, u64)) -> R<Ref> {
    let mut v = vec![];
    for x in [4096, 4096, (total / 4096) as i64, (free / 4096) as i64, (free / 4096) as i64, 1 << 20, 1 << 19, 1 << 19, 0, 0, 255] { v.extend(two(x)); }
    new_with(t, "Landroid/system/StructStatVfs;", "(JJJJJJJJJJJ)V", &v)
}

// ---- адреса ----

fn inet(t: &mut Thread, host: Ref, ip: IpAddr) -> R<Ref> {
    let b = match ip { IpAddr::V4(x) => t.new_bytes(&x.octets())?, IpAddr::V6(x) => match x.to_ipv4_mapped() { Some(x) => t.new_bytes(&x.octets())?, None => t.new_bytes(&x.octets())? } };
    let m = jmethod!(t, "Ljava/net/InetAddress;", "getByAddress", "(Ljava/lang/String;[B)Ljava/net/InetAddress;");
    Ok(t.call(m, &[host, b])? as Ref)
}
fn ip_of(t: &mut Thread, o: Ref) -> R<IpAddr> {
    if o == 0 { return Err(t.npe("address == null")); }
    let m = jmethod!(t, "Ljava/net/InetAddress;", "getAddress", "()[B");
    let a = t.call_virtual(m, &[o])? as Ref;
    let b = array::<u8>(a);
    Ok(if b.len() == 4 { IpAddr::from(<[u8; 4]>::try_from(b).unwrap()) } else { IpAddr::from(<[u8; 16]>::try_from(b).unwrap()) })
}
fn sock_addr(t: &mut Thread, o: Ref) -> R<Option<SocketAddr>> {
    if o == 0 || class_of(o).desc != b"Ljava/net/InetSocketAddress;" { return Ok(None); }
    let (a, p) = (jmethod!(t, "Ljava/net/InetSocketAddress;", "getAddress", "()Ljava/net/InetAddress;"), jmethod!(t, "Ljava/net/InetSocketAddress;", "getPort", "()I"));
    let ip = t.call(a, &[o])? as Ref;
    let port = t.call(p, &[o])? as u16;
    Ok(Some(SocketAddr::new(ip_of(t, ip)?, port)))
}
fn sock_addr_object(t: &mut Thread, a: SocketAddr) -> R<Ref> { let i = inet(t, 0, a.ip())?; new_with(t, "Ljava/net/InetSocketAddress;", "(Ljava/net/InetAddress;I)V", &[i, a.port() as u32]) }
fn fill_addr(t: &mut Thread, o: Ref, a: Option<SocketAddr>) -> R<()> {
    let (Some(a), true) = (a, o != 0) else { return Ok(()) };
    let i = inet(t, 0, a.ip())?;
    let h: Ref = heap::get(o, joff!(t, "Ljava/net/InetSocketAddress;", "holder", "Ljava/net/InetSocketAddress$InetSocketAddressHolder;"));
    heap::put(h, joff!(t, "Ljava/net/InetSocketAddress$InetSocketAddressHolder;", "addr", "Ljava/net/InetAddress;"), i);
    heap::put(h, joff!(t, "Ljava/net/InetSocketAddress$InetSocketAddressHolder;", "port", "I"), a.port() as u32);
    Ok(())
}
fn any(p: u16, v6: bool) -> SocketAddr { if v6 { SocketAddr::new(IpAddr::V6(std::net::Ipv6Addr::UNSPECIFIED), p) } else { SocketAddr::new(IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED), p) } }

fn getaddrinfo(t: &mut Thread, a: A) -> R<u64> {
    let (host, hints) = (path(t, a.r(1))?, a.r(2));
    let flags: i32 = if hints == 0 { 0 } else { heap::get(hints, joff!(t, "Landroid/system/StructAddrinfo;", "ai_flags", "I")) };
    let family: i32 = if hints == 0 { 0 } else { heap::get(hints, joff!(t, "Landroid/system/StructAddrinfo;", "ai_family", "I")) };
    let bare = host.trim_start_matches('[').trim_end_matches(']').to_string();
    let found: Vec<IpAddr> = match bare.parse::<IpAddr>() {
        Ok(ip) => vec![ip],
        Err(_) if flags & 4 != 0 => vec![], // AI_NUMERICHOST
        Err(_) => { let h = host.clone(); t.safe(move || net::resolve(&h)) }
    };
    let mut v: Vec<IpAddr> = vec![];
    for x in found { if (family == 2 && x.is_ipv6()) || (family == 10 && x.is_ipv4()) || v.contains(&x) { continue; } v.push(x); }
    if v.is_empty() {
        let n = t.string("android_getaddrinfo")?;
        // EAI_NODATA: имя не найдено
        let e = new_with(t, "Landroid/system/GaiException;", "(Ljava/lang/String;I)V", &[n, 7])?;
        return Err(t.throw_ref(e));
    }
    let out = t.array_of("Ljava/net/InetAddress;", v.len())?;
    for (i, x) in v.iter().enumerate() { let name = if bare.parse::<IpAddr>().is_ok() { 0 } else { a.r(1) }; let o = inet(t, name, *x)?; array_mut::<Ref>(out)[i] = o; }
    Ok(out as u64)
}

fn poll_linux(t: &mut Thread, a: A) -> R<u64> {
    let (arr, ms) = (a.r(1), a.i(2));
    let (fdo, evo, rvo) = (joff!(t, "Landroid/system/StructPollfd;", "fd", "Ljava/io/FileDescriptor;"), joff!(t, "Landroid/system/StructPollfd;", "events", "S"), joff!(t, "Landroid/system/StructPollfd;", "revents", "S"));
    let mut v = vec![];
    for i in 0..array_len(arr) { let o = array::<Ref>(arr)[i]; if o == 0 { v.push((-1, 0)); continue; } let f = fd_num(t, heap::get(o, fdo))?; v.push((f, heap::get::<i16>(o, evo) as i32)); }
    let mut out = vec![0; v.len()];
    let r = t.safe(|| net::poll_simple(&v, &mut out, ms));
    let n = ok(t, "poll", r)?;
    for (i, r) in out.iter().enumerate() { let o = array::<Ref>(arr)[i]; if o != 0 { heap::put(o, rvo, *r as i16); } }
    Ok(n as u64)
}

/// Чтение и запись массива буферов: (буферы, смещения, длины).
fn vectored(t: &mut Thread, a: A, write: bool) -> R<u64> {
    let (fd, bufs, offs, lens) = (fd_num(t, a.r(1))?, a.r(2), a.r(3), a.r(4));
    let mut total = 0;
    for i in 0..array_len(bufs) {
        let (n, o) = (array::<i32>(lens)[i] as usize, array::<i32>(offs)[i] as usize);
        if n == 0 { continue; }
        let b = Raw(buffer(t, array::<Ref>(bufs)[i], o)?, n);
        let r = t.safe(|| if write { posix::write(fd, b.get()) } else { posix::read(fd, b.get()) });
        match r { Ok(k) => { total += k; if k < n { break; } } Err(_) if total > 0 => break, Err(e) => return Err(errno_ex(t, if write { "writev" } else { "readv" }, e)) }
    }
    Ok(total as u64)
}

/// Общая память для mmap: файл читается в неё целиком, запись возвращается при msync/munmap.
struct Map { at: usize, len: usize, fd: Option<std::sync::Arc<Desc>>, off: i64, shared: bool }
static MAPS: std::sync::Mutex<Vec<Map>> = std::sync::Mutex::new(Vec::new());
pub fn mmap(len: usize, prot: i32, flags: i32, fd: i32, off: i64) -> E<usize> {
    if len == 0 { return Err(EINVAL); }
    let n = len.next_multiple_of(4096);
    let p = crate::os::reserve(n);
    if !crate::os::commit(p, n) { return Err(ENOMEM); }
    let mut keep = None;
    if flags & 0x20 == 0 && fd >= 0 {
        let d = posix::get(fd)?;
        let b = unsafe { std::slice::from_raw_parts_mut(p, len) };
        let mut at = 0;
        while at < len { let k = posix::pread(fd, &mut b[at..], off + at as i64)?; if k == 0 { break; } at += k; }
        keep = Some(d);
    }
    MAPS.lock().unwrap().push(Map { at: p as usize, len, fd: keep, off, shared: flags & 1 != 0 && prot & 2 != 0 });
    Ok(p as usize)
}
fn flush(m: &Map) { if let (Some(d), true) = (&m.fd, m.shared) { let fd = posix_fd(d); if let Some(fd) = fd { let b = unsafe { std::slice::from_raw_parts(m.at as *const u8, m.len) }; let size = posix::fstat(fd).map_or(0, |s| s.size); let n = (size - m.off).clamp(0, m.len as i64) as usize; let _ = posix::pwrite(fd, &b[..n], m.off); let _ = posix::close(fd); } } }
fn posix_fd(d: &std::sync::Arc<Desc>) -> Option<i32> { posix::insert_desc(d.clone()) }
pub fn msync(at: usize) -> E<()> { for m in MAPS.lock().unwrap().iter() { if at >= m.at && at < m.at + m.len { flush(m); } } Ok(()) }
pub fn munmap(at: usize) -> E<()> {
    let mut g = MAPS.lock().unwrap();
    let Some(i) = g.iter().position(|m| m.at == at) else { return Ok(()) };
    let m = g.swap_remove(i);
    drop(g);
    flush(&m);
    crate::os::unmap(m.at as *mut u8, m.len.next_multiple_of(4096));
    Ok(())
}

fn rw(t: &mut Thread, a: A, write: bool, at: Option<i64>) -> R<u64> {
    let (fd, n) = (fd_num(t, a.r(1))?, a.u(4));
    let b = Raw(buffer(t, a.r(2), a.u(3))?, n);
    let r = t.safe(|| match (write, at) { (false, None) => posix::read(fd, b.get()), (true, None) => posix::write(fd, b.get()), (false, Some(o)) => posix::pread(fd, b.get(), o), (true, Some(o)) => posix::pwrite(fd, b.get(), o) });
    let n = ok(t, match (write, at.is_some()) { (false, false) => "read", (true, false) => "write", (false, true) => "pread", _ => "pwrite" }, r)?;
    Ok(n as u64)
}
fn unit(t: &mut Thread, name: &str, r: E<()>) -> R<u64> { ok(t, name, r)?; Ok(0) }
fn file_path(t: &mut Thread, o: Ref) -> R<String> { if o == 0 { return Err(t.npe("file == null")); } Ok(text(heap::get(o, joff!(t, "Ljava/io/File;", "path", "Ljava/lang/String;")))) }
fn sysconf(n: i32) -> i64 {
    match n {
        39 | 40 => 4096, 96 | 97 => std::thread::available_parallelism().map_or(4, |n| n.get()) as i64, 6 => 100, 98 => 1 << 20, 99 => 1 << 19, _ => -1,
    }
}
/// Аргументы sun.nio: (fd, адрес, длина).
fn nio(t: &mut Thread, a: A, write: bool, off: Option<i64>) -> R<u64> {
    let fd = fd_num(t, a.r(0))?;
    let b = Raw(a.j(1) as *mut u8, a.u(3));
    let r = t.safe(|| match (write, off) { (false, None) => posix::read(fd, b.get()), (true, None) => posix::write(fd, b.get()), (false, Some(o)) => posix::pread(fd, b.get(), o), (true, Some(o)) => posix::pwrite(fd, b.get(), o) });
    match r { Ok(0) if !write && a.i(3) > 0 => Ok(-1i64 as u64), Ok(n) => Ok(n as u64), Err(EAGAIN) => Ok(-2i64 as u64), Err(EINTR) => Ok(-3i64 as u64), Err(e) => Err(ioe(t, e)) }
}
/// iovec: пары (адрес, длина).
fn niov(t: &mut Thread, a: A, write: bool) -> R<u64> {
    let fd = fd_num(t, a.r(0))?;
    let v = unsafe { std::slice::from_raw_parts(a.j(1) as *const (usize, usize), a.u(3)) };
    let mut total = 0i64;
    for &(p, n) in v {
        if n == 0 { continue; }
        let b = Raw(p as *mut u8, n);
        match t.safe(|| if write { posix::write(fd, b.get()) } else { posix::read(fd, b.get()) }) {
            Ok(0) if !write && total == 0 => return Ok(-1i64 as u64),
            Ok(k) => { total += k as i64; if k < n { break; } }
            Err(_) if total > 0 => break,
            Err(EAGAIN) => return Ok(-2i64 as u64),
            Err(e) => return Err(ioe(t, e)),
        }
    }
    Ok(total as u64)
}
fn io_ok<T>(t: &mut Thread, r: E<T>) -> R<T> { r.map_err(|e| ioe(t, e)) }
fn sock_ex(t: &mut Thread, e: i32) -> Exc {
    let c = match e { ECONNREFUSED | ETIMEDOUT => "Ljava/net/ConnectException;", EHOSTUNREACH | ENETUNREACH => "Ljava/net/NoRouteToHostException;", EADDRINUSE | EADDRNOTAVAIL | EACCES => "Ljava/net/BindException;", _ => "Ljava/net/SocketException;" };
    t.throw(c, posix::error_name(e))
}

pub static TABLE: &[(&str, Native)] = &[
    ("Landroid/system/OsConstants;->initConstants()V", |t, _| {
        let c = find_class(t, 0, b"Landroid/system/OsConstants;")?;
        for (n, v) in super::consts::ALL { if let Some(f) = c.fields.iter().find(|f| sym_name(f.name) == n.as_bytes()) { heap::put(c.mirror(), f.off(), *v); } }
        Ok(0)
    }),
    ("Llibcore/io/Linux;->open(Ljava/lang/String;II)Ljava/io/FileDescriptor;", |t, a| { let p = path(t, a.r(1))?; let r = posix::open(&p, a.i(2), a.i(3)); let fd = ok(t, "open", r)?; Ok(new_fd(t, fd)? as u64) }),
    ("Llibcore/io/Linux;->close(Ljava/io/FileDescriptor;)V", |t, a| { let fd = fd_num(t, a.r(1))?; fd_set(t, a.r(1), -1)?; unit(t, "close", posix::close(fd)) }),
    ("Llibcore/io/Linux;->readBytes(Ljava/io/FileDescriptor;Ljava/lang/Object;II)I", |t, a| rw(t, a, false, None)),
    ("Llibcore/io/Linux;->writeBytes(Ljava/io/FileDescriptor;Ljava/lang/Object;II)I", |t, a| rw(t, a, true, None)),
    ("Llibcore/io/Linux;->preadBytes(Ljava/io/FileDescriptor;Ljava/lang/Object;IIJ)I", |t, a| rw(t, a, false, Some(a.j(5)))),
    ("Llibcore/io/Linux;->pwriteBytes(Ljava/io/FileDescriptor;Ljava/lang/Object;IIJ)I", |t, a| rw(t, a, true, Some(a.j(5)))),
    ("Llibcore/io/Linux;->readv(Ljava/io/FileDescriptor;[Ljava/lang/Object;[I[I)I", |t, a| vectored(t, a, false)),
    ("Llibcore/io/Linux;->writev(Ljava/io/FileDescriptor;[Ljava/lang/Object;[I[I)I", |t, a| vectored(t, a, true)),
    ("Llibcore/io/Linux;->lseek(Ljava/io/FileDescriptor;JI)J", |t, a| { let fd = fd_num(t, a.r(1))?; Ok(ok(t, "lseek", posix::lseek(fd, a.j(2), a.i(4)))? as u64) }),
    ("Llibcore/io/Linux;->ftruncate(Ljava/io/FileDescriptor;J)V", |t, a| { let fd = fd_num(t, a.r(1))?; unit(t, "ftruncate", posix::ftruncate(fd, a.j(2))) }),
    ("Llibcore/io/Linux;->posix_fallocate(Ljava/io/FileDescriptor;JJ)V", |t, a| { let fd = fd_num(t, a.r(1))?; let need = a.j(2) + a.j(4); let r = posix::fstat(fd).and_then(|s| if s.size < need { posix::ftruncate(fd, need) } else { Ok(()) }); unit(t, "posix_fallocate", r) }),
    ("Llibcore/io/Linux;->fsync(Ljava/io/FileDescriptor;)V", |t, a| { let fd = fd_num(t, a.r(1))?; let r = t.safe(|| posix::fsync(fd)); unit(t, "fsync", r) }),
    ("Llibcore/io/Linux;->fdatasync(Ljava/io/FileDescriptor;)V", |t, a| { let fd = fd_num(t, a.r(1))?; let r = t.safe(|| posix::fsync(fd)); unit(t, "fdatasync", r) }),
    ("Llibcore/io/Linux;->fstat(Ljava/io/FileDescriptor;)Landroid/system/StructStat;", |t, a| { let fd = fd_num(t, a.r(1))?; let s = ok(t, "fstat", posix::fstat(fd))?; Ok(stat_object(t, s)? as u64) }),
    ("Llibcore/io/Linux;->stat(Ljava/lang/String;)Landroid/system/StructStat;", |t, a| { let p = path(t, a.r(1))?; let s = ok(t, "stat", posix::stat(&p, true))?; Ok(stat_object(t, s)? as u64) }),
    ("Llibcore/io/Linux;->lstat(Ljava/lang/String;)Landroid/system/StructStat;", |t, a| { let p = path(t, a.r(1))?; let s = ok(t, "lstat", posix::stat(&p, false))?; Ok(stat_object(t, s)? as u64) }),
    ("Llibcore/io/Linux;->statvfs(Ljava/lang/String;)Landroid/system/StructStatVfs;", |t, a| { let p = path(t, a.r(1))?; let s = ok(t, "statvfs", posix::space(&p))?; Ok(statvfs_object(t, s)? as u64) }),
    ("Llibcore/io/Linux;->fstatvfs(Ljava/io/FileDescriptor;)Landroid/system/StructStatVfs;", |t, a| { let fd = fd_num(t, a.r(1))?; let s = ok(t, "fstatvfs", posix::get(fd).and_then(|d| posix::space(&d.path)))?; Ok(statvfs_object(t, s)? as u64) }),
    ("Llibcore/io/Linux;->access(Ljava/lang/String;I)Z", |t, a| { let p = path(t, a.r(1))?; ok(t, "access", posix::access(&p, a.i(2)))?; Ok(1) }),
    ("Llibcore/io/Linux;->mkdir(Ljava/lang/String;I)V", |t, a| { let p = path(t, a.r(1))?; unit(t, "mkdir", posix::mkdir(&p)) }),
    ("Llibcore/io/Linux;->remove(Ljava/lang/String;)V", |t, a| { let p = path(t, a.r(1))?; unit(t, "remove", posix::remove(&p)) }),
    ("Llibcore/io/Linux;->unlink(Ljava/lang/String;)V", |t, a| { let p = path(t, a.r(1))?; unit(t, "unlink", posix::unlink(&p)) }),
    ("Llibcore/io/Linux;->rename(Ljava/lang/String;Ljava/lang/String;)V", |t, a| { let (p, q) = (path(t, a.r(1))?, path(t, a.r(2))?); unit(t, "rename", posix::rename(&p, &q)) }),
    ("Llibcore/io/Linux;->chmod(Ljava/lang/String;I)V", |t, a| { let p = path(t, a.r(1))?; unit(t, "chmod", posix::chmod(&p, a.r(2))) }),
    ("Llibcore/io/Linux;->fchmod(Ljava/io/FileDescriptor;I)V", nop),
    ("Llibcore/io/Linux;->chown(Ljava/lang/String;II)V", nop), ("Llibcore/io/Linux;->fchown(Ljava/io/FileDescriptor;II)V", nop), ("Llibcore/io/Linux;->lchown(Ljava/lang/String;II)V", nop),
    ("Llibcore/io/Linux;->readlink(Ljava/lang/String;)Ljava/lang/String;", |t, a| { let p = path(t, a.r(1))?; let s = ok(t, "readlink", posix::readlink(&p))?; Ok(t.string(&s)? as u64) }),
    ("Llibcore/io/Linux;->realpath(Ljava/lang/String;)Ljava/lang/String;", |t, a| { let p = path(t, a.r(1))?; let s = ok(t, "realpath", posix::realpath(&p))?; Ok(t.string(&s)? as u64) }),
    ("Llibcore/io/Linux;->getxattr(Ljava/lang/String;Ljava/lang/String;)[B", |t, _| Err(errno_ex(t, "getxattr", 61))),
    ("Llibcore/io/Linux;->setxattr(Ljava/lang/String;Ljava/lang/String;[BI)V", |t, _| Err(errno_ex(t, "setxattr", EOPNOTSUPP))),
    ("Llibcore/io/Linux;->dup(Ljava/io/FileDescriptor;)Ljava/io/FileDescriptor;", |t, a| { let fd = fd_num(t, a.r(1))?; let n = ok(t, "dup", posix::dup(fd))?; Ok(new_fd(t, n)? as u64) }),
    ("Llibcore/io/Linux;->dup2(Ljava/io/FileDescriptor;I)Ljava/io/FileDescriptor;", |t, a| { let fd = fd_num(t, a.r(1))?; let n = ok(t, "dup2", posix::dup2(fd, a.i(2)))?; Ok(new_fd(t, n)? as u64) }),
    ("Llibcore/io/Linux;->pipe2(I)[Ljava/io/FileDescriptor;", |t, a| {
        let (r, w) = ok(t, "pipe2", posix::pipe2(a.i(1)))?;
        let out = t.array_of("Ljava/io/FileDescriptor;", 2)?;
        for (i, f) in [r, w].into_iter().enumerate() { let o = new_fd(t, f)?; array_mut::<Ref>(out)[i] = o; }
        Ok(out as u64)
    }),
    ("Llibcore/io/Linux;->socketpair(IIILjava/io/FileDescriptor;Ljava/io/FileDescriptor;)V", |t, a| { let (x, y) = ok(t, "socketpair", posix::socketpair(a.i(2)))?; fd_set(t, a.r(4), x)?; fd_set(t, a.r(5), y)?; Ok(0) }),
    ("Llibcore/io/Linux;->memfd_create(Ljava/lang/String;I)Ljava/io/FileDescriptor;", |t, _| Err(errno_ex(t, "memfd_create", ENOSYS))),
    ("Llibcore/io/Linux;->fcntlInt(Ljava/io/FileDescriptor;II)I", |t, a| {
        let fd = fd_num(t, a.r(1))?;
        let d = ok(t, "fcntl", posix::get(fd))?;
        Ok(match a.i(2) { 4 => { d.flags.store(a.r(3), Relaxed); 0 } 0 | 1030 => ok(t, "fcntl", posix::dup(fd))? as u64, _ => 0 })
    }),
    ("Llibcore/io/Linux;->fcntlVoid(Ljava/io/FileDescriptor;I)I", |t, a| { let fd = fd_num(t, a.r(1))?; let d = ok(t, "fcntl", posix::get(fd))?; Ok(match a.i(2) { 3 => d.flags.load(Relaxed) as u64, _ => 0 }) }),
    ("Llibcore/io/Linux;->isatty(Ljava/io/FileDescriptor;)Z", nop),
    ("Llibcore/io/Linux;->ioctlInt(Ljava/io/FileDescriptor;ILandroid/system/Int32Ref;)I", |t, a| {
        // FIONREAD: сколько можно прочитать сразу
        let fd = fd_num(t, a.r(1))?;
        let n = ok(t, "ioctl", posix::available(fd))?;
        heap::put(a.r(3), joff!(t, "Landroid/system/Int32Ref;", "value", "I"), n as i32);
        Ok(0)
    }),
    ("Llibcore/io/Linux;->poll([Landroid/system/StructPollfd;I)I", poll_linux),
    ("Llibcore/io/Linux;->mmap(JJIILjava/io/FileDescriptor;J)J", |t, a| { let fd = fd_num(t, a.r(7))?; Ok(ok(t, "mmap", mmap(a.j(3) as usize, a.i(5), a.i(6), fd, a.j(8)))? as u64) }),
    ("Llibcore/io/Linux;->munmap(JJ)V", |t, a| unit(t, "munmap", munmap(a.j(1) as usize))),
    ("Llibcore/io/Linux;->msync(JJI)V", |t, a| unit(t, "msync", msync(a.j(1) as usize))),
    ("Llibcore/io/Linux;->mlock(JJ)V", nop), ("Llibcore/io/Linux;->munlock(JJ)V", nop), ("Llibcore/io/Linux;->mincore(JJ[B)V", |_, a| { array_mut::<u8>(a.r(5)).fill(1); Ok(0) }),
    ("Llibcore/io/Linux;->sendfile(Ljava/io/FileDescriptor;Ljava/io/FileDescriptor;Landroid/system/Int64Ref;J)J", |t, a| {
        let (out, inp) = (fd_num(t, a.r(1))?, fd_num(t, a.r(2))?);
        let mut b = vec![0u8; (a.j(4) as usize).min(1 << 16)];
        let vo = joff!(t, "Landroid/system/Int64Ref;", "value", "J");
        let r = if a.r(3) != 0 { posix::pread(inp, &mut b, heap::get(a.r(3), vo)) } else { t.safe(|| posix::read(inp, &mut b)) };
        let n = ok(t, "sendfile", r)?;
        let r = t.safe(|| posix::write(out, &b[..n]));
        let n = ok(t, "sendfile", r)?;
        if a.r(3) != 0 { heap::put(a.r(3), vo, heap::get::<i64>(a.r(3), vo) + n as i64); }
        Ok(n as u64)
    }),
    ("Llibcore/io/Linux;->sysconf(I)J", |_, a| Ok(sysconf(a.i(1)) as u64)),
    ("Llibcore/io/Linux;->environ()[Ljava/lang/String;", |t, _| { let v: Vec<String> = vm::config().env.iter().map(|x| format!("{}={}", x.0, x.1)).collect(); Ok(t.string_array(&v)? as u64) }),
    ("Llibcore/io/Linux;->getenv(Ljava/lang/String;)Ljava/lang/String;", |t, a| { let n = path(t, a.r(1))?; match vm::config().env.iter().find(|x| x.0 == n) { Some(x) => Ok(t.string(&x.1)? as u64), None => Ok(0) } }),
    ("Llibcore/io/Linux;->setenv(Ljava/lang/String;Ljava/lang/String;Z)V", nop), ("Llibcore/io/Linux;->unsetenv(Ljava/lang/String;)V", nop),
    ("Llibcore/io/Linux;->getpid()I", |_, _| Ok(std::process::id() as u64)), ("Llibcore/io/Linux;->getppid()I", |_, _| Ok(1)), ("Llibcore/io/Linux;->gettid()I", |t, _| Ok(if t.id == 1 { std::process::id() as u64 } else { std::process::id() as u64 + t.id as u64 })),
    ("Llibcore/io/Linux;->getuid()I", |_, _| Ok(vm::config().uid as u64)), ("Llibcore/io/Linux;->geteuid()I", |_, _| Ok(vm::config().uid as u64)), ("Llibcore/io/Linux;->getgid()I", |_, _| Ok(vm::config().uid as u64)), ("Llibcore/io/Linux;->getegid()I", |_, _| Ok(vm::config().uid as u64)),
    ("Llibcore/io/Linux;->umaskImpl(I)I", |_, _| Ok(0o77)), ("Llibcore/io/Linux;->prctl(IJJJJ)I", nop), ("Llibcore/io/Linux;->kill(II)V", |t, a| if a.i(2) == 9 && a.i(1) == std::process::id() as i32 { vm::exit(137) } else { let _ = t; Ok(0) }),
    ("Llibcore/io/Linux;->getrlimit(I)Landroid/system/StructRlimit;", |t, _| { let v = two(32768); Ok(new_with(t, "Landroid/system/StructRlimit;", "(JJ)V", &[v[0], v[1], v[0], v[1]])? as u64) }),
    ("Llibcore/io/Linux;->uname()Landroid/system/StructUtsname;", |t, _| {
        let mut v = [0; 5];
        for (o, s) in v.iter_mut().zip(["Linux", "localhost", "4.14.186-g1a2b3c4d5e6f", "#1 SMP PREEMPT Mon Mar 15 11:20:15 CST 2021", "aarch64"]) { *o = t.string(s)?; }
        Ok(new_with(t, "Landroid/system/StructUtsname;", "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V", &v)? as u64)
    }),
    ("Llibcore/io/Linux;->getpwuid(I)Landroid/system/StructPasswd;", |t, a| {
        let u = a.r(1);
        let (n, d, s) = (t.string(&format!("u0_a{}", u.saturating_sub(10000)))?, t.string("/data")?, t.string("/system/bin/sh")?);
        Ok(new_with(t, "Landroid/system/StructPasswd;", "(Ljava/lang/String;IILjava/lang/String;Ljava/lang/String;)V", &[n, u, u, d, s])? as u64)
    }),
    ("Llibcore/io/Linux;->strerror(I)Ljava/lang/String;", |t, a| Ok(t.string(posix::error_name(a.i(1)))? as u64)),
    ("Llibcore/io/Linux;->gai_strerror(I)Ljava/lang/String;", |t, a| Ok(t.string(match a.i(1) { 7 => "No address associated with hostname", 8 => "hostname nor servname provided, or not known", _ => "Name resolution error" })? as u64)),
    ("Llibcore/io/Linux;->strsignal(I)Ljava/lang/String;", |t, a| Ok(t.string(&format!("Signal {}", a.i(1)))? as u64)),
    ("Llibcore/io/Linux;->android_fdsan_exchange_owner_tag(Ljava/io/FileDescriptor;JJ)V", nop), ("Llibcore/io/Linux;->android_fdsan_get_owner_tag(Ljava/io/FileDescriptor;)J", nop),
    ("Llibcore/io/Linux;->android_fdsan_get_tag_type(J)Ljava/lang/String;", |t, _| Ok(t.string("unknown")? as u64)), ("Llibcore/io/Linux;->android_fdsan_get_tag_value(J)J", nop),

    // сеть
    ("Llibcore/io/Linux;->socket(III)Ljava/io/FileDescriptor;", |t, a| {
        // локальные сокеты Android (logd, property_service…) — их у нас нет, но сам сокет создаётся
        let r = if a.i(1) == 1 { posix::socketpair(a.i(2)).map(|(x, y)| { let _ = posix::close(y); x }) } else { net::socket(a.i(1), a.i(2), a.i(3)) };
        let fd = ok(t, "socket", r)?;
        Ok(new_fd(t, fd)? as u64)
    }),
    ("Llibcore/io/Linux;->connect(Ljava/io/FileDescriptor;Ljava/net/InetAddress;I)V", |t, a| { let fd = fd_num(t, a.r(1))?; let to = SocketAddr::new(ip_of(t, a.r(2))?, a.r(3) as u16); let r = t.safe(|| net::with(fd, |s, nb| s.connect(to, nb))); unit(t, "connect", r) }),
    ("Llibcore/io/Linux;->connect(Ljava/io/FileDescriptor;Ljava/net/SocketAddress;)V", |t, a| { let fd = fd_num(t, a.r(1))?; let Some(to) = sock_addr(t, a.r(2))? else { return Err(errno_ex(t, "connect", ECONNREFUSED)) }; let r = t.safe(|| net::with(fd, |s, nb| s.connect(to, nb))); unit(t, "connect", r) }),
    ("Llibcore/io/Linux;->bind(Ljava/io/FileDescriptor;Ljava/net/InetAddress;I)V", |t, a| { let fd = fd_num(t, a.r(1))?; let to = SocketAddr::new(ip_of(t, a.r(2))?, a.r(3) as u16); let r = net::with(fd, |s, _| s.bind(if to.ip().is_unspecified() { any(to.port(), s.v6) } else { to })); unit(t, "bind", r) }),
    ("Llibcore/io/Linux;->bind(Ljava/io/FileDescriptor;Ljava/net/SocketAddress;)V", |t, a| { let fd = fd_num(t, a.r(1))?; let Some(to) = sock_addr(t, a.r(2))? else { return Err(errno_ex(t, "bind", EINVAL)) }; let r = net::with(fd, |s, _| s.bind(if to.ip().is_unspecified() { any(to.port(), s.v6) } else { to })); unit(t, "bind", r) }),
    ("Llibcore/io/Linux;->listen(Ljava/io/FileDescriptor;I)V", |t, a| { let fd = fd_num(t, a.r(1))?; let r = net::with(fd, |s, _| s.sk().listen(a.i(2)).map_err(|e| errno(&e))); unit(t, "listen", r) }),
    ("Llibcore/io/Linux;->accept(Ljava/io/FileDescriptor;Ljava/net/SocketAddress;)Ljava/io/FileDescriptor;", |t, a| {
        let fd = fd_num(t, a.r(1))?;
        // закрытый сокет заменяется заглушкой: Linux отвечает на ней EINVAL
        let r = t.safe(|| net::with(fd, |s, nb| s.accept(nb))).map_err(|e| if e == ENOTSOCK { EINVAL } else { e });
        let (n, who) = ok(t, "accept", r)?;
        fill_addr(t, a.r(2), who)?;
        Ok(new_fd(t, n)? as u64)
    }),
    ("Llibcore/io/Linux;->shutdown(Ljava/io/FileDescriptor;I)V", |t, a| { let fd = fd_num(t, a.r(1))?; let r = match posix::get(fd) { Ok(d) if matches!(d.kind, posix::Kind::Net(_)) => net::with(fd, |s, _| s.shutdown(a.i(2))), Ok(_) => Ok(()), Err(e) => Err(e) }; unit(t, "shutdown", r) }),
    ("Llibcore/io/Linux;->recvfromBytes(Ljava/io/FileDescriptor;Ljava/lang/Object;IIILjava/net/InetSocketAddress;)I", |t, a| {
        let fd = fd_num(t, a.r(1))?;
        let b = Raw(buffer(t, a.r(2), a.u(3))?, a.u(4));
        let r = t.safe(|| match net::with(fd, |s, nb| s.recv(b.get(), a.i(5), nb)) { Err(ENOTSOCK) => posix::read(fd, b.get()).map(|n| (n, None)), r => r });
        let (n, who) = ok(t, "recvfrom", r)?;
        fill_addr(t, a.r(6), who)?;
        Ok(n as u64)
    }),
    ("Llibcore/io/Linux;->sendtoBytes(Ljava/io/FileDescriptor;Ljava/lang/Object;IIILjava/net/InetAddress;I)I", |t, a| {
        let fd = fd_num(t, a.r(1))?;
        let b = Raw(buffer(t, a.r(2), a.u(3))?, a.u(4));
        let to = if a.r(6) == 0 { None } else { Some(SocketAddr::new(ip_of(t, a.r(6))?, a.r(7) as u16)) };
        let r = t.safe(|| match net::with(fd, |s, nb| s.send(b.get(), to, a.i(5), nb)) { Err(ENOTSOCK) => posix::write(fd, b.get()), r => r });
        Ok(ok(t, "sendto", r)? as u64)
    }),
    ("Llibcore/io/Linux;->sendtoBytes(Ljava/io/FileDescriptor;Ljava/lang/Object;IIILjava/net/SocketAddress;)I", |t, a| {
        let fd = fd_num(t, a.r(1))?;
        let b = Raw(buffer(t, a.r(2), a.u(3))?, a.u(4));
        let to = sock_addr(t, a.r(6))?;
        let r = t.safe(|| match net::with(fd, |s, nb| s.send(b.get(), to, a.i(5), nb)) { Err(ENOTSOCK) => posix::write(fd, b.get()), r => r });
        Ok(ok(t, "sendto", r)? as u64)
    }),
    ("Llibcore/io/Linux;->getsockname(Ljava/io/FileDescriptor;)Ljava/net/SocketAddress;", |t, a| { let fd = fd_num(t, a.r(1))?; let x = ok(t, "getsockname", net::with(fd, |s, _| s.local()))?; Ok(sock_addr_object(t, x)? as u64) }),
    ("Llibcore/io/Linux;->getpeername(Ljava/io/FileDescriptor;)Ljava/net/SocketAddress;", |t, a| { let fd = fd_num(t, a.r(1))?; let x = ok(t, "getpeername", net::with(fd, |s, _| s.peer()))?; Ok(sock_addr_object(t, x)? as u64) }),
    ("Llibcore/io/Linux;->getsockoptInt(Ljava/io/FileDescriptor;II)I", |t, a| { let fd = fd_num(t, a.r(1))?; Ok(ok(t, "getsockopt", net::with(fd, |s, _| s.get_opt(a.i(2), a.i(3))))? as u64) }),
    ("Llibcore/io/Linux;->getsockoptByte(Ljava/io/FileDescriptor;II)I", |t, a| { let fd = fd_num(t, a.r(1))?; Ok(ok(t, "getsockopt", net::with(fd, |s, _| s.get_opt(a.i(2), a.i(3))))? as u64) }),
    ("Llibcore/io/Linux;->setsockoptInt(Ljava/io/FileDescriptor;III)V", |t, a| { let fd = fd_num(t, a.r(1))?; let r = match net::with(fd, |s, _| s.set_opt(a.i(2), a.i(3), a.i(4))) { Err(ENOTSOCK) => Ok(()), r => r }; unit(t, "setsockopt", r) }),
    ("Llibcore/io/Linux;->setsockoptByte(Ljava/io/FileDescriptor;III)V", nop), ("Llibcore/io/Linux;->setsockoptIpMreqn(Ljava/io/FileDescriptor;III)V", nop), ("Llibcore/io/Linux;->setsockoptIfreq(Ljava/io/FileDescriptor;IILjava/lang/String;)V", nop),
    ("Llibcore/io/Linux;->setsockoptGroupReq(Ljava/io/FileDescriptor;IILandroid/system/StructGroupReq;)V", nop),
    ("Llibcore/io/Linux;->getsockoptLinger(Ljava/io/FileDescriptor;II)Landroid/system/StructLinger;", |t, _| Ok(new_with(t, "Landroid/system/StructLinger;", "(II)V", &[0, 0])? as u64)),
    ("Llibcore/io/Linux;->setsockoptLinger(Ljava/io/FileDescriptor;IILandroid/system/StructLinger;)V", |t, a| {
        let fd = fd_num(t, a.r(1))?;
        let (on, n): (i32, i32) = (heap::get(a.r(4), joff!(t, "Landroid/system/StructLinger;", "l_onoff", "I")), heap::get(a.r(4), joff!(t, "Landroid/system/StructLinger;", "l_linger", "I")));
        let r = net::with(fd, |s, _| s.sk().set_linger(if on != 0 { Some(std::time::Duration::from_secs(n as u64)) } else { None }).map_err(|e| errno(&e)));
        unit(t, "setsockopt", r)
    }),
    ("Llibcore/io/Linux;->setsockoptTimeval(Ljava/io/FileDescriptor;IILandroid/system/StructTimeval;)V", |t, a| {
        let fd = fd_num(t, a.r(1))?;
        let (s, u): (i64, i64) = (heap::get(a.r(4), joff!(t, "Landroid/system/StructTimeval;", "tv_sec", "J")), heap::get(a.r(4), joff!(t, "Landroid/system/StructTimeval;", "tv_usec", "J")));
        let ms = (s * 1000 + (u + 999) / 1000) as u32;
        let r = net::with(fd, |k, _| { if a.i(3) == 20 { k.rcv_timeout.store(ms, Relaxed) } else { k.snd_timeout.store(ms, Relaxed) } Ok(()) });
        unit(t, "setsockopt", r)
    }),
    ("Llibcore/io/Linux;->getsockoptTimeval(Ljava/io/FileDescriptor;II)Landroid/system/StructTimeval;", |t, a| {
        let fd = fd_num(t, a.r(1))?;
        let ms = ok(t, "getsockopt", net::with(fd, |k, _| Ok(if a.i(3) == 20 { k.rcv_timeout.load(Relaxed) } else { k.snd_timeout.load(Relaxed) })))? as i64;
        let (x, y) = (two(ms / 1000), two(ms % 1000 * 1000));
        Ok(new_with(t, "Landroid/system/StructTimeval;", "(JJ)V", &[x[0], x[1], y[0], y[1]])? as u64)
    }),
    ("Llibcore/io/Linux;->android_getaddrinfo(Ljava/lang/String;Landroid/system/StructAddrinfo;I)[Ljava/net/InetAddress;", getaddrinfo),
    ("Llibcore/io/Linux;->inet_pton(ILjava/lang/String;)Ljava/net/InetAddress;", |t, a| { let s = path(t, a.r(2))?; match s.parse::<IpAddr>() { Ok(ip) if ip.is_ipv4() == (a.i(1) == 2) => Ok(inet(t, 0, ip)? as u64), _ => Ok(0) } }),
    ("Llibcore/io/Linux;->getnameinfo(Ljava/net/InetAddress;I)Ljava/lang/String;", |t, a| { let ip = ip_of(t, a.r(1))?; Ok(t.string(&ip.to_string())? as u64) }),
    ("Llibcore/io/Linux;->getifaddrs()[Landroid/system/StructIfaddrs;", |t, _| {
        let v = [("lo", 0x49, "127.0.0.1", "255.0.0.0"), ("wlan0", 0x1043, "192.168.1.100", "255.255.255.0")];
        let out = t.array_of("Landroid/system/StructIfaddrs;", v.len())?;
        for (i, (n, f, ip, mask)) in v.into_iter().enumerate() {
            let name = t.string(n)?;
            let (x, m) = (inet(t, 0, ip.parse().unwrap())?, inet(t, 0, mask.parse().unwrap())?);
            let o = new_with(t, "Landroid/system/StructIfaddrs;", "(Ljava/lang/String;ILjava/net/InetAddress;Ljava/net/InetAddress;Ljava/net/InetAddress;[B)V", &[name, f, x, m, 0, 0])?;
            array_mut::<Ref>(out)[i] = o;
        }
        Ok(out as u64)
    }),
    ("Llibcore/io/Linux;->if_nametoindex(Ljava/lang/String;)I", |t, a| Ok(match path(t, a.r(1))?.as_str() { "lo" => 1, "wlan0" => 2, _ => 0 })),
    ("Llibcore/io/Linux;->if_indextoname(I)Ljava/lang/String;", |t, a| match a.i(1) { 1 => Ok(t.string("lo")? as u64), 2 => Ok(t.string("wlan0")? as u64), _ => Ok(0) }),
    ("Llibcore/io/AsynchronousCloseMonitor;->signalBlockedThreads(Ljava/io/FileDescriptor;)V", |t, a| { let fd = fd_num(t, a.r(0))?; let _ = net::with(fd, |s, _| { s.closing(); Ok(()) }); Ok(0) }),

    // java.io
    ("Ljava/io/FileDescriptor;->isSocket(I)Z", |_, a| Ok(posix::get(a.i(0)).is_ok_and(|d| matches!(d.kind, Kind::Net(_))) as u64)),
    ("Ljava/io/FileDescriptor;->sync()V", |t, a| { let fd = fd_num(t, a.r(0))?; match t.safe(|| posix::fsync(fd)) { Ok(()) => Ok(0), Err(_) => Err(t.throw("Ljava/io/SyncFailedException;", "sync failed")) } }),
    ("Ljava/io/UnixFileSystem;->canonicalize0(Ljava/lang/String;)Ljava/lang/String;", |t, a| { let p = path(t, a.r(1))?; let p = match posix::realpath(&p) { Err(posix::EACCES) => return Err(t.throw("Ljava/io/IOException;", "Permission denied")), Ok(x) => x, Err(_) => posix::normal(&p) }; Ok(t.string(&p)? as u64) }),
    ("Ljava/io/UnixFileSystem;->getBooleanAttributes0(Ljava/lang/String;)I", |t, a| { let p = path(t, a.r(1))?; Ok(match posix::stat(&p, true) { Ok(s) => 1 | match s.mode & 0o170000 { 0o100000 => 2, 0o040000 => 4, _ => 0 }, Err(_) => 0 }) }),
    ("Ljava/io/UnixFileSystem;->getLastModifiedTime0(Ljava/io/File;)J", |t, a| { let p = file_path(t, a.r(1))?; Ok(posix::stat(&p, true).map_or(0, |s| s.mtime.0 * 1000 + s.mtime.1 / 1_000_000) as u64) }),
    ("Ljava/io/UnixFileSystem;->setLastModifiedTime0(Ljava/io/File;J)Z", |t, a| { let p = file_path(t, a.r(1))?; Ok(posix::set_time(&p, a.j(2)).is_ok() as u64) }),
    ("Ljava/io/UnixFileSystem;->createDirectory0(Ljava/io/File;)Z", |t, a| { let p = file_path(t, a.r(1))?; Ok(posix::mkdir(&p).is_ok() as u64) }),
    ("Ljava/io/UnixFileSystem;->createFileExclusively0(Ljava/lang/String;)Z", |t, a| { let p = path(t, a.r(1))?; match posix::open(&p, O_RDWR | O_CREAT | O_EXCL, 0o600) { Ok(fd) => { let _ = posix::close(fd); Ok(1) } Err(EEXIST) => Ok(0), Err(e) => Err(ioe(t, e)) } }),
    ("Ljava/io/UnixFileSystem;->list0(Ljava/io/File;)[Ljava/lang/String;", |t, a| { let p = file_path(t, a.r(1))?; match posix::list(&p) { Ok(v) => Ok(t.string_array(&v)? as u64), Err(_) => Ok(0) } }),
    ("Ljava/io/UnixFileSystem;->getSpace0(Ljava/io/File;I)J", |t, a| { let p = file_path(t, a.r(1))?; Ok(posix::space(&p).map_or(0, |(x, f)| if a.i(2) == 0 { x } else { f })) }),
    ("Ljava/io/UnixFileSystem;->setPermission0(Ljava/io/File;IZZ)Z", |t, a| {
        let p = file_path(t, a.r(1))?;
        let Ok(s) = posix::stat(&p, true) else { return Ok(0) };
        let bits = a.r(2) << 6 | if a.b(4) { 0 } else { a.r(2) << 3 | a.r(2) };
        Ok(posix::chmod(&p, if a.b(3) { s.mode & 0o777 | bits } else { s.mode & 0o777 & !bits }).is_ok() as u64)
    }),
    ("Ljava/io/UnixFileSystem;->setReadOnly0(Ljava/io/File;)Z", |t, a| { let p = file_path(t, a.r(1))?; Ok(posix::chmod(&p, 0o444).is_ok() as u64) }),
    ("Ljava/io/FileInputStream;->available0()I", |t, a| { let o: Ref = heap::get(a.r(0), joff!(t, "Ljava/io/FileInputStream;", "fd", "Ljava/io/FileDescriptor;")); let fd = fd_num(t, o)?; Ok(io_ok(t, posix::available(fd))? as u64) }),
    ("Ljava/io/FileInputStream;->skip0(J)J", |t, a| {
        let o: Ref = heap::get(a.r(0), joff!(t, "Ljava/io/FileInputStream;", "fd", "Ljava/io/FileDescriptor;"));
        let fd = fd_num(t, o)?;
        let r = posix::lseek(fd, 0, 1).and_then(|c| posix::lseek(fd, a.j(1), 1).map(|e| e - c));
        Ok(io_ok(t, r)? as u64)
    }),
    ("Ljava/io/Console;->istty()Z", nop), ("Ljava/io/Console;->encoding()Ljava/lang/String;", nop), ("Ljava/io/Console;->echo(Z)Z", nop),
    ("Ljava/io/ObjectInputStream;->bytesToFloats([BI[FII)V", |_, a| { for i in 0..a.u(4) { let p = a.u(1) + i * 4; array_mut::<u32>(a.r(2))[a.u(3) + i] = u32::from_be_bytes(array::<u8>(a.r(0))[p..p + 4].try_into().unwrap()); } Ok(0) }),
    ("Ljava/io/ObjectInputStream;->bytesToDoubles([BI[DII)V", |_, a| { for i in 0..a.u(4) { let p = a.u(1) + i * 8; array_mut::<u64>(a.r(2))[a.u(3) + i] = u64::from_be_bytes(array::<u8>(a.r(0))[p..p + 8].try_into().unwrap()); } Ok(0) }),
    ("Ljava/io/ObjectOutputStream;->floatsToBytes([FI[BII)V", |_, a| { for i in 0..a.u(4) { let p = a.u(3) + i * 4; array_mut::<u8>(a.r(2))[p..p + 4].copy_from_slice(&array::<u32>(a.r(0))[a.u(1) + i].to_be_bytes()); } Ok(0) }),
    ("Ljava/io/ObjectOutputStream;->doublesToBytes([DI[BII)V", |_, a| { for i in 0..a.u(4) { let p = a.u(3) + i * 8; array_mut::<u8>(a.r(2))[p..p + 8].copy_from_slice(&array::<u64>(a.r(0))[a.u(1) + i].to_be_bytes()); } Ok(0) }),
    ("Ljava/net/SocketInputStream;->socketRead0(Ljava/io/FileDescriptor;[BIII)I", |t, a| {
        let fd = fd_num(t, a.r(1))?;
        let b = Raw(heap::at::<u8>(a.r(2), ARRAY_DATA + a.u(3)), a.u(4));
        let ms = a.i(5);
        let r = t.safe(|| { if ms > 0 { let mut o = [0]; if net::poll_simple(&[(fd, 1)], &mut o, ms)? == 0 { return Err(ETIMEDOUT); } } posix::read(fd, b.get()) });
        match r { Ok(n) => Ok(n as u64), Err(ETIMEDOUT) => Err(t.throw("Ljava/net/SocketTimeoutException;", "Read timed out")), Err(EBADF) => Err(t.throw("Ljava/net/SocketException;", "Socket closed")), Err(e) => Err(sock_ex(t, e)) }
    }),
    ("Ljava/net/SocketOutputStream;->socketWrite0(Ljava/io/FileDescriptor;[BII)V", |t, a| {
        let fd = fd_num(t, a.r(1))?;
        let b = Raw(heap::at::<u8>(a.r(2), ARRAY_DATA + a.u(3)), a.u(4));
        let r = t.safe(|| { let mut at = 0; while at < b.1 { at += posix::write(fd, &b.get()[at..])?; } Ok(()) });
        match r { Ok(()) => Ok(0), Err(EBADF) => Err(t.throw("Ljava/net/SocketException;", "Socket closed")), Err(e) => Err(sock_ex(t, e)) }
    }),

    // sun.nio.ch
    ("Lsun/nio/ch/FileChannelImpl;->initIDs()J", |_, _| Ok(4096)),
    ("Lsun/nio/ch/FileChannelImpl;->position0(Ljava/io/FileDescriptor;J)J", |t, a| { let fd = fd_num(t, a.r(1))?; let p = a.j(2); let r = if p < 0 { posix::lseek(fd, 0, 1) } else { posix::lseek(fd, p, 0) }; Ok(io_ok(t, r)? as u64) }),
    ("Lsun/nio/ch/FileChannelImpl;->map0(IJJ)J", |t, a| {
        // режимы: 0 — чтение, 1 — чтение и запись, 2 — своя копия
        let o: Ref = heap::get(a.r(0), joff!(t, "Lsun/nio/ch/FileChannelImpl;", "fd", "Ljava/io/FileDescriptor;"));
        let fd = fd_num(t, o)?;
        let (prot, flags) = match a.i(1) { 0 => (1, 1), 1 => (3, 1), _ => (3, 2) };
        let r = t.safe(|| mmap(a.j(4) as usize, prot, flags, fd, a.j(2)));
        Ok(io_ok(t, r)? as u64)
    }),
    ("Lsun/nio/ch/FileChannelImpl;->unmap0(JJ)I", |_, a| { let _ = munmap(a.j(0) as usize); Ok(0) }),
    ("Lsun/nio/ch/FileChannelImpl;->transferTo0(Ljava/io/FileDescriptor;JJLjava/io/FileDescriptor;)J", |_, _| Ok(-4i64 as u64)),
    ("Lsun/nio/ch/FileDispatcherImpl;->read0(Ljava/io/FileDescriptor;JI)I", |t, a| nio(t, a, false, None)),
    ("Lsun/nio/ch/FileDispatcherImpl;->write0(Ljava/io/FileDescriptor;JI)I", |t, a| nio(t, a, true, None)),
    ("Lsun/nio/ch/FileDispatcherImpl;->pread0(Ljava/io/FileDescriptor;JIJ)I", |t, a| nio(t, a, false, Some(a.j(4)))),
    ("Lsun/nio/ch/FileDispatcherImpl;->pwrite0(Ljava/io/FileDescriptor;JIJ)I", |t, a| nio(t, a, true, Some(a.j(4)))),
    ("Lsun/nio/ch/FileDispatcherImpl;->readv0(Ljava/io/FileDescriptor;JI)J", |t, a| niov(t, a, false)),
    ("Lsun/nio/ch/FileDispatcherImpl;->writev0(Ljava/io/FileDescriptor;JI)J", |t, a| niov(t, a, true)),
    ("Lsun/nio/ch/DatagramDispatcher;->read0(Ljava/io/FileDescriptor;JI)I", |t, a| nio(t, a, false, None)),
    ("Lsun/nio/ch/DatagramDispatcher;->write0(Ljava/io/FileDescriptor;JI)I", |t, a| nio(t, a, true, None)),
    ("Lsun/nio/ch/FileDispatcherImpl;->force0(Ljava/io/FileDescriptor;Z)I", |t, a| { let fd = fd_num(t, a.r(0))?; let r = t.safe(|| posix::fsync(fd)); io_ok(t, r)?; Ok(0) }),
    ("Lsun/nio/ch/FileDispatcherImpl;->size0(Ljava/io/FileDescriptor;)J", |t, a| { let fd = fd_num(t, a.r(0))?; Ok(io_ok(t, posix::fstat(fd))?.size as u64) }),
    ("Lsun/nio/ch/FileDispatcherImpl;->truncate0(Ljava/io/FileDescriptor;J)I", |t, a| { let fd = fd_num(t, a.r(0))?; io_ok(t, posix::ftruncate(fd, a.j(1)))?; Ok(0) }),
    // замки файлов нужны между процессами: процесс здесь один
    ("Lsun/nio/ch/FileDispatcherImpl;->lock0(Ljava/io/FileDescriptor;ZJJZ)I", nop), ("Lsun/nio/ch/FileDispatcherImpl;->release0(Ljava/io/FileDescriptor;JJ)V", nop),
    ("Lsun/nio/ch/FileDispatcherImpl;->close0(Ljava/io/FileDescriptor;)V", |t, a| { let fd = fd_num(t, a.r(0))?; fd_set(t, a.r(0), -1)?; io_ok(t, posix::close(fd))?; Ok(0) }),
    ("Lsun/nio/ch/FileDispatcherImpl;->closeIntFD(I)V", |t, a| { io_ok(t, posix::close(a.i(0)))?; Ok(0) }),
    ("Lsun/nio/ch/FileDispatcherImpl;->preClose0(Ljava/io/FileDescriptor;)V", |t, a| { let fd = fd_num(t, a.r(0))?; let _ = net::with(fd, |s, _| { s.closing(); Ok(()) }); Ok(0) }),
    ("Ljava/nio/MappedByteBuffer;->force0(Ljava/io/FileDescriptor;JJ)V", |_, a| { let _ = msync(a.j(2) as usize); Ok(0) }), ("Ljava/nio/MappedByteBuffer;->isLoaded0(JJI)Z", |_, _| Ok(1)), ("Ljava/nio/MappedByteBuffer;->load0(JJ)V", nop),
    ("Lsun/nio/ch/IOUtil;->iovMax()I", |_, _| Ok(1024)), ("Lsun/nio/ch/IOUtil;->fdLimit()I", |_, _| Ok(32768)),
    ("Lsun/nio/ch/IOUtil;->fdVal(Ljava/io/FileDescriptor;)I", |t, a| Ok(fd_num(t, a.r(0))? as u64)), ("Lsun/nio/ch/IOUtil;->setfdVal(Ljava/io/FileDescriptor;I)V", |t, a| { fd_set(t, a.r(0), a.i(1))?; Ok(0) }),
    ("Lsun/nio/ch/IOUtil;->configureBlocking(Ljava/io/FileDescriptor;Z)V", |t, a| { let fd = fd_num(t, a.r(0))?; let d = io_ok(t, posix::get(fd))?; if a.b(1) { d.flags.fetch_and(!(O_NONBLOCK as u32), Relaxed); } else { d.flags.fetch_or(O_NONBLOCK as u32, Relaxed); } Ok(0) }),
    ("Lsun/nio/ch/IOUtil;->makePipe(Z)J", |t, a| { let (r, w) = io_ok(t, posix::pipe2(if a.b(0) { 0 } else { O_NONBLOCK }))?; Ok((r as u64) << 32 | w as u64) }),
    ("Lsun/nio/ch/IOUtil;->drain(I)Z", |_, a| { let mut b = [0; 128]; let mut any = 0; while let Ok(n) = posix::read(a.i(0), &mut b) { if n == 0 { break; } any = 1; if n < b.len() { break; } } Ok(any) }),
    ("Lsun/nio/ch/IOUtil;->randomBytes([B)Z", |_, a| { posix::random(array_mut::<u8>(a.r(0))); Ok(1) }),
    ("Lsun/nio/ch/NativeThread;->current()J", |t, _| Ok(t.id as u64)), ("Lsun/nio/ch/NativeThread;->signal(J)V", nop),
    ("Lsun/nio/ch/PollArrayWrapper;->poll0(JIJ)I", |t, a| {
        // struct pollfd { int fd; short events, revents; }
        #[repr(C)]
        struct P { fd: i32, ev: i16, rv: i16 }
        let p = unsafe { std::slice::from_raw_parts_mut(a.j(1) as *mut P, a.u(3)) };
        let v: Vec<_> = p.iter().map(|x| (x.fd, x.ev as i32)).collect();
        let mut o = vec![0; v.len()];
        let ms = a.j(4).clamp(-1, i32::MAX as i64) as i32;
        let r = t.safe(|| net::poll_simple(&v, &mut o, ms));
        for (x, r) in p.iter_mut().zip(&o) { x.rv = *r as i16; }
        Ok(io_ok(t, r)? as u64)
    }),
    ("Lsun/nio/ch/PollArrayWrapper;->interrupt(I)V", |t, a| { io_ok(t, posix::write(a.i(0), &[1]))?; Ok(0) }),
    ("Lsun/nio/ch/Net;->isIPv6Available0()Z", |_, _| Ok(1)), ("Lsun/nio/ch/Net;->isExclusiveBindAvailable()I", |_, _| Ok(-1i64 as u64)), ("Lsun/nio/ch/Net;->canIPv6SocketJoinIPv4Group0()Z", |_, _| Ok(1)), ("Lsun/nio/ch/Net;->canJoin6WithIPv4Group0()Z", nop),
    ("Lsun/nio/ch/Net;->pollinValue()S", |_, _| Ok(1)), ("Lsun/nio/ch/Net;->polloutValue()S", |_, _| Ok(4)), ("Lsun/nio/ch/Net;->pollerrValue()S", |_, _| Ok(8)), ("Lsun/nio/ch/Net;->pollhupValue()S", |_, _| Ok(16)), ("Lsun/nio/ch/Net;->pollnvalValue()S", |_, _| Ok(32)), ("Lsun/nio/ch/Net;->pollconnValue()S", |_, _| Ok(4)),
    ("Lsun/nio/ch/Net;->socket0(ZZZZ)I", |t, a| match net::socket(if a.b(0) { 10 } else { 2 }, if a.b(1) { 1 } else { 2 }, 0) { Ok(fd) => { if a.b(2) { let _ = net::with(fd, |s, _| s.set_opt(1, 2, 1)); } Ok(fd as u64) } Err(e) => Err(sock_ex(t, e)) }),
    ("Lsun/nio/ch/Net;->bind0(Ljava/io/FileDescriptor;ZZLjava/net/InetAddress;I)V", |t, a| { let fd = fd_num(t, a.r(0))?; let ip = ip_of(t, a.r(3))?; let p = a.r(4) as u16; match net::with(fd, |s, _| s.bind(if ip.is_unspecified() { any(p, s.v6) } else { SocketAddr::new(ip, p) })) { Ok(()) => Ok(0), Err(e) => Err(sock_ex(t, e)) } }),
    ("Lsun/nio/ch/Net;->listen(Ljava/io/FileDescriptor;I)V", |t, a| { let fd = fd_num(t, a.r(0))?; match net::with(fd, |s, _| s.sk().listen(a.i(1)).map_err(|e| errno(&e))) { Ok(()) => Ok(0), Err(e) => Err(sock_ex(t, e)) } }),
    ("Lsun/nio/ch/Net;->connect0(ZLjava/io/FileDescriptor;Ljava/net/InetAddress;I)I", |t, a| {
        let fd = fd_num(t, a.r(1))?;
        let to = SocketAddr::new(ip_of(t, a.r(2))?, a.r(3) as u16);
        match t.safe(|| net::with(fd, |s, nb| s.connect(to, nb))) { Ok(()) => Ok(1), Err(EINPROGRESS) => Ok(-2i64 as u64), Err(e) => Err(sock_ex(t, e)) }
    }),
    ("Lsun/nio/ch/Net;->shutdown(Ljava/io/FileDescriptor;I)V", |t, a| { let fd = fd_num(t, a.r(0))?; match net::with(fd, |s, _| s.shutdown(a.i(1))) { Ok(()) | Err(ENOTCONN) => Ok(0), Err(e) => Err(sock_ex(t, e)) } }),
    ("Lsun/nio/ch/Net;->localPort(Ljava/io/FileDescriptor;)I", |t, a| { let fd = fd_num(t, a.r(0))?; match net::with(fd, |s, _| s.local()) { Ok(x) => Ok(x.port() as u64), Err(e) => Err(sock_ex(t, e)) } }),
    ("Lsun/nio/ch/Net;->localInetAddress(Ljava/io/FileDescriptor;)Ljava/net/InetAddress;", |t, a| { let fd = fd_num(t, a.r(0))?; match net::with(fd, |s, _| s.local()) { Ok(x) => Ok(inet(t, 0, x.ip())? as u64), Err(e) => Err(sock_ex(t, e)) } }),
    ("Lsun/nio/ch/Net;->remotePort(Ljava/io/FileDescriptor;)I", |t, a| { let fd = fd_num(t, a.r(0))?; match net::with(fd, |s, _| s.peer()) { Ok(x) => Ok(x.port() as u64), Err(e) => Err(sock_ex(t, e)) } }),
    ("Lsun/nio/ch/Net;->remoteInetAddress(Ljava/io/FileDescriptor;)Ljava/net/InetAddress;", |t, a| { let fd = fd_num(t, a.r(0))?; match net::with(fd, |s, _| s.peer()) { Ok(x) => Ok(inet(t, 0, x.ip())? as u64), Err(e) => Err(sock_ex(t, e)) } }),
    ("Lsun/nio/ch/Net;->getIntOption0(Ljava/io/FileDescriptor;ZII)I", |t, a| { let fd = fd_num(t, a.r(0))?; match net::with(fd, |s, _| s.get_opt(a.i(2), a.i(3))) { Ok(v) => Ok(v as u64), Err(e) => Err(sock_ex(t, e)) } }),
    ("Lsun/nio/ch/Net;->setIntOption0(Ljava/io/FileDescriptor;ZIIIZ)V", |t, a| { let fd = fd_num(t, a.r(0))?; match net::with(fd, |s, _| s.set_opt(a.i(2), a.i(3), a.i(4))) { Ok(()) => Ok(0), Err(e) => Err(sock_ex(t, e)) } }),
    ("Lsun/nio/ch/Net;->poll(Ljava/io/FileDescriptor;IJ)I", |t, a| { let fd = fd_num(t, a.r(0))?; let mut o = [0]; let ms = a.j(2).clamp(-1, i32::MAX as i64) as i32; let r = t.safe(|| net::poll_simple(&[(fd, a.i(1))], &mut o, ms)); io_ok(t, r)?; Ok(o[0] as u64) }),
    ("Lsun/nio/ch/SocketChannelImpl;->checkConnect(Ljava/io/FileDescriptor;ZZ)I", |t, a| {
        let fd = fd_num(t, a.r(0))?;
        let mut o = [0];
        let n = { let r = t.safe(|| net::poll_simple(&[(fd, 4)], &mut o, if a.b(1) { -1 } else { 0 })); io_ok(t, r)? };
        if n == 0 { return Ok(-2i64 as u64); }
        match net::with(fd, |s, _| Ok(s.take_error())) { Ok(0) => Ok(1), Ok(e) | Err(e) => Err(sock_ex(t, e)) }
    }),
    ("Lsun/nio/ch/ServerSocketChannelImpl;->accept0(Ljava/io/FileDescriptor;Ljava/io/FileDescriptor;[Ljava/net/InetSocketAddress;)I", |t, a| {
        let fd = fd_num(t, a.r(1))?;
        match t.safe(|| net::with(fd, |s, nb| s.accept(nb))) {
            Ok((n, who)) => { fd_set(t, a.r(2), n)?; if let Some(w) = who { let o = sock_addr_object(t, w)?; array_mut::<Ref>(a.r(3))[0] = o; } Ok(1) }
            Err(EAGAIN) => Ok(-2i64 as u64),
            Err(e) => Err(sock_ex(t, e)),
        }
    }),
];
