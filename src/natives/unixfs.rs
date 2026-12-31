//! java.nio.file: sun.nio.fs.UnixNativeDispatcher поверх `posix`. Пути приходят адресом строки с нулём на конце.
use super::*;
use crate::{heap, joff, posix::{self, *}};
use std::sync::Mutex;

const EX: &str = "Lsun/nio/fs/UnixException;";
fn fail(t: &mut Thread, e: i32) -> Exc { match new_with(t, EX, "(I)V", &[e as u32]) { Ok(o) => t.throw_ref(o), Err(e) => e } }
fn ok<T>(t: &mut Thread, r: E<T>) -> R<T> { r.map_err(|e| fail(t, e)) }
fn unit(t: &mut Thread, r: E<()>) -> R<u64> { ok(t, r).map(|_| 0) }
fn path(a: A, i: usize) -> String { unsafe { std::ffi::CStr::from_ptr(a.j(i) as usize as *const _) }.to_string_lossy().into_owned() }
fn bytes(t: &mut Thread, r: E<String>) -> R<u64> { let s = ok(t, r)?; Ok(t.new_bytes(s.as_bytes())? as u64) }
fn attrs(t: &mut Thread, o: Ref, r: E<Stat>) -> R<u64> {
    const C: &str = "Lsun/nio/fs/UnixFileAttributes;";
    let s = ok(t, r)?;
    heap::put(o, joff!(t, C, "st_mode", "I"), s.mode);
    heap::put(o, joff!(t, C, "st_ino", "J"), s.ino as i64);
    heap::put(o, joff!(t, C, "st_dev", "J"), s.dev as i64);
    heap::put(o, joff!(t, C, "st_nlink", "I"), s.nlink as i32);
    heap::put(o, joff!(t, C, "st_uid", "I"), s.uid);
    heap::put(o, joff!(t, C, "st_gid", "I"), s.gid);
    heap::put(o, joff!(t, C, "st_size", "J"), s.size);
    heap::put(o, joff!(t, C, "st_atime_sec", "J"), s.atime.0);
    heap::put(o, joff!(t, C, "st_atime_nsec", "J"), s.atime.1);
    heap::put(o, joff!(t, C, "st_mtime_sec", "J"), s.mtime.0);
    heap::put(o, joff!(t, C, "st_mtime_nsec", "J"), s.mtime.1);
    heap::put(o, joff!(t, C, "st_ctime_sec", "J"), s.ctime.0);
    heap::put(o, joff!(t, C, "st_ctime_nsec", "J"), s.ctime.1);
    Ok(0)
}

/// Открытые папки: номер — указатель DIR*, имена выдаются с конца.
static DIRS: Mutex<Vec<Option<Vec<String>>>> = Mutex::new(Vec::new());

macro_rules! d { ($($s:literal => $f:expr),* $(,)?) => { &[$((concat!("Lsun/nio/fs/UnixNativeDispatcher;->", $s), { let n: Native = $f; n })),*] }; }

pub static TABLE: Table = d! {
    // только futimes: без openat Java ходит по полным путям
    "init()I" => |_, _| Ok(4),
    "getcwd()[B" => |t, _| Ok(t.new_bytes(posix::cwd().as_bytes())? as u64),
    "strerror(I)[B" => |t, a| Ok(t.new_bytes(posix::error_name(a.i(0)).as_bytes())? as u64),
    "open0(JII)I" => |t, a| { let r = posix::open(&path(a, 0), a.i(2), a.i(3)); Ok(ok(t, r)? as u32 as u64) },
    "close(I)V" => |t, a| unit(t, posix::close(a.i(0))),
    "dup(I)I" => |t, a| Ok(ok(t, posix::dup(a.i(0)))? as u32 as u64),
    "read(IJI)I" => |t, a| { let b = unsafe { std::slice::from_raw_parts_mut(a.j(1) as usize as *mut u8, a.u(3)) }; let r = t.safe(|| posix::read(a.i(0), b)); Ok(ok(t, r)? as u64) },
    "write(IJI)I" => |t, a| { let b = unsafe { std::slice::from_raw_parts(a.j(1) as usize as *const u8, a.u(3)) }; let r = t.safe(|| posix::write(a.i(0), b)); Ok(ok(t, r)? as u64) },
    "access0(JI)V" => |t, a| unit(t, posix::access(&path(a, 0), a.i(2))),
    "stat0(JLsun/nio/fs/UnixFileAttributes;)V" => |t, a| attrs(t, a.r(2), posix::stat(&path(a, 0), true)),
    "lstat0(JLsun/nio/fs/UnixFileAttributes;)V" => |t, a| attrs(t, a.r(2), posix::stat(&path(a, 0), false)),
    "fstat(ILsun/nio/fs/UnixFileAttributes;)V" => |t, a| attrs(t, a.r(1), posix::fstat(a.i(0))),
    "chmod0(JI)V" => |t, a| unit(t, posix::chmod(&path(a, 0), a.r(2))),
    "fchmod(II)V" => |_, _| Ok(0),
    "chown0(JII)V" => |_, _| Ok(0),
    "lchown0(JII)V" => |_, _| Ok(0),
    "fchown(III)V" => |_, _| Ok(0),
    "utimes0(JJJ)V" => |t, a| unit(t, posix::set_path_times(&path(a, 0), a.j(2), a.j(4))),
    "futimes(IJJ)V" => |t, a| unit(t, posix::set_times(a.i(0), a.j(1), a.j(3))),
    "mkdir0(JI)V" => |t, a| unit(t, posix::mkdir(&path(a, 0))),
    "rmdir0(J)V" => |t, a| { let p = path(a, 0); let r = posix::stat(&p, false).and_then(|s| if s.mode & 0o170000 == 0o040000 { posix::remove(&p) } else { Err(ENOTDIR) }); unit(t, r) },
    "unlink0(J)V" => |t, a| unit(t, posix::unlink(&path(a, 0))),
    "rename0(JJ)V" => |t, a| unit(t, posix::rename(&path(a, 0), &path(a, 2))),
    "link0(JJ)V" => |t, a| unit(t, posix::link(&path(a, 0), &path(a, 2))),
    "symlink0(JJ)V" => |t, a| unit(t, posix::symlink(&path(a, 0), &path(a, 2))),
    "readlink0(J)[B" => |t, a| bytes(t, posix::readlink(&path(a, 0))),
    "realpath0(J)[B" => |t, a| bytes(t, posix::realpath(&path(a, 0))),
    "opendir0(J)J" => |t, a| {
        let mut v = ok(t, posix::list(&path(a, 0)))?;
        v.reverse();
        let mut d = DIRS.lock().unwrap();
        let i = d.iter().position(|x| x.is_none()).unwrap_or_else(|| { d.push(None); d.len() - 1 });
        d[i] = Some(v);
        Ok(i as u64 + 1)
    },
    "readdir(J)[B" => |t, a| { let n = DIRS.lock().unwrap()[a.j(0) as usize - 1].as_mut().and_then(|v| v.pop()); match n { Some(n) => Ok(t.new_bytes(n.as_bytes())? as u64), None => Ok(0) } },
    "closedir(J)V" => |_, a| { DIRS.lock().unwrap()[a.j(0) as usize - 1] = None; Ok(0) },
    "statvfs0(JLsun/nio/fs/UnixFileStoreAttributes;)V" => |t, a| {
        const C: &str = "Lsun/nio/fs/UnixFileStoreAttributes;";
        let (total, free) = ok(t, posix::space(&path(a, 0)))?;
        heap::put(a.r(2), joff!(t, C, "f_frsize", "J"), 4096i64);
        heap::put(a.r(2), joff!(t, C, "f_blocks", "J"), total / 4096);
        heap::put(a.r(2), joff!(t, C, "f_bfree", "J"), free / 4096);
        heap::put(a.r(2), joff!(t, C, "f_bavail", "J"), free / 4096);
        Ok(0)
    },
    "pathconf0(JI)J" => |_, _| Ok(255),
    "fpathconf(II)J" => |_, _| Ok(255),
    "getpwuid(I)[B" => |t, a| Ok(t.new_bytes(user(a.i(0)).as_bytes())? as u64),
    "getgrgid(I)[B" => |t, a| Ok(t.new_bytes(user(a.i(0)).as_bytes())? as u64),
    "getpwnam0(J)I" => |_, a| Ok(uid(&path(a, 0)) as u32 as u64),
    "getgrnam0(J)I" => |_, a| Ok(uid(&path(a, 0)) as u32 as u64),
    "mknod0(JIJ)V" => |t, _| Err(fail(t, EPERM)),
    "fopen0(JJ)J" => |t, _| Err(fail(t, ENOENT)),
    "fclose(J)V" => |_, _| Ok(0),
};
/// Имя пользователя Android: u0_a123 — приложение.
fn user(id: i32) -> String { match id { 0 => "root".into(), 1000 => "system".into(), 2000 => "shell".into(), n if n >= 10000 => format!("u{}_a{}", n / 100000, n % 100000 - 10000), n => n.to_string() } }
fn uid(n: &str) -> i32 { match n { "root" => 0, "system" => 1000, "shell" => 2000, _ => n.strip_prefix("u0_a").and_then(|x| x.parse::<i32>().ok()).map_or(-1, |x| x + 10000) } }

macro_rules! more { ($($s:literal => $f:expr),* $(,)?) => { &[$(($s, { let n: Native = $f; n })),*] }; }
pub static MORE: Table = more! {
    "Lsun/nio/fs/LinuxNativeDispatcher;->init()V" => |_, _| Ok(0),
    "Lsun/nio/fs/LinuxNativeDispatcher;->setmntent0(JJ)J" => |t, _| Err(fail(t, ENOENT)),
    "Lsun/nio/fs/LinuxNativeDispatcher;->fgetxattr0(IJJI)I" => |t, _| Err(fail(t, EOPNOTSUPP)),
    "Lsun/nio/fs/LinuxNativeDispatcher;->flistxattr(IJI)I" => |t, _| Err(fail(t, EOPNOTSUPP)),
    "Lsun/nio/fs/LinuxNativeDispatcher;->fsetxattr0(IJJI)V" => |t, _| Err(fail(t, EOPNOTSUPP)),
    "Lsun/nio/fs/LinuxNativeDispatcher;->fremovexattr0(IJ)V" => |t, _| Err(fail(t, EOPNOTSUPP)),
    "Lsun/nio/fs/UnixCopyFile;->transfer(IIJ)V" => |t, a| {
        let r = t.safe(|| -> E<()> {
            let mut b = vec![0u8; 64 << 10];
            loop {
                let n = posix::read(a.i(1), &mut b)?;
                if n == 0 { return Ok(()); }
                let mut done = 0;
                while done < n { done += posix::write(a.i(0), &b[done..n])?; }
            }
        });
        unit(t, r)
    },
    "Lsun/nio/ch/FileKey;->init(Ljava/io/FileDescriptor;)V" => |t, a| {
        let fd = io::fd_num(t, a.r(1))?;
        let s = match posix::fstat(fd) { Ok(s) => s, Err(e) => return Err(t.throw("Ljava/io/IOException;", posix::error_name(e))) };
        heap::put(a.r(0), joff!(t, "Lsun/nio/ch/FileKey;", "st_dev", "J"), s.dev as i64);
        heap::put(a.r(0), joff!(t, "Lsun/nio/ch/FileKey;", "st_ino", "J"), s.ino as i64);
        Ok(0)
    },
};
