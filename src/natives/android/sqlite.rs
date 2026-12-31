//! SQLite: базы приложений и окно курсора.
use super::{geom::{nop_g, yes}, *};
use crate::{heap, joff, posix};
use libsqlite3_sys as q;
use std::{ffi::{c_int, c_void, CStr, CString}, ptr::null_mut, sync::atomic::AtomicBool};

// в готовых описаниях crate функций для UTF-16 нет
unsafe extern "C" {
    fn sqlite3_column_text16(s: *mut q::sqlite3_stmt, i: c_int) -> *const c_void;
    fn sqlite3_column_bytes16(s: *mut q::sqlite3_stmt, i: c_int) -> c_int;
    fn sqlite3_prepare16_v2(d: *mut q::sqlite3, z: *const c_void, n: c_int, s: *mut *mut q::sqlite3_stmt, tail: *mut *const c_void) -> c_int;
    fn sqlite3_bind_text16(s: *mut q::sqlite3_stmt, i: c_int, z: *const c_void, n: c_int, d: q::sqlite3_destructor_type) -> c_int;
}
pub struct Db { h: *mut q::sqlite3, stop: AtomicBool }
fn db(a: A) -> &'static Db { obj(a, 0) }
fn st(a: A) -> *mut q::sqlite3_stmt { a.j(2) as usize as *mut _ }
fn code_name(c: i32) -> (&'static str, &'static str) {
    match c & 255 {
        q::SQLITE_IOERR => ("SQLiteDiskIOException", "SQLITE_IOERR"), q::SQLITE_CORRUPT => ("SQLiteDatabaseCorruptException", "SQLITE_CORRUPT"), q::SQLITE_NOTADB => ("SQLiteDatabaseCorruptException", "SQLITE_NOTADB"), q::SQLITE_CONSTRAINT => ("SQLiteConstraintException", "SQLITE_CONSTRAINT"), q::SQLITE_ABORT => ("SQLiteAbortException", "SQLITE_ABORT"), q::SQLITE_DONE => ("SQLiteDoneException", "SQLITE_DONE"), q::SQLITE_FULL => ("SQLiteFullException", "SQLITE_FULL"),
        q::SQLITE_MISUSE => ("SQLiteMisuseException", "SQLITE_MISUSE"), q::SQLITE_PERM => ("SQLiteAccessPermException", "SQLITE_PERM"), q::SQLITE_BUSY => ("SQLiteDatabaseLockedException", "SQLITE_BUSY"), q::SQLITE_LOCKED => ("SQLiteTableLockedException", "SQLITE_LOCKED"), q::SQLITE_READONLY => ("SQLiteReadOnlyDatabaseException", "SQLITE_READONLY"), q::SQLITE_CANTOPEN => ("SQLiteCantOpenDatabaseException", "SQLITE_CANTOPEN"), q::SQLITE_TOOBIG => ("SQLiteBlobTooBigException", "SQLITE_TOOBIG"),
        q::SQLITE_RANGE => ("SQLiteBindOrColumnIndexOutOfRangeException", "SQLITE_RANGE"), q::SQLITE_NOMEM => ("SQLiteOutOfMemoryException", "SQLITE_NOMEM"), q::SQLITE_MISMATCH => ("SQLiteDatatypeMismatchException", "SQLITE_MISMATCH"), q::SQLITE_ERROR => ("SQLiteException", "SQLITE_ERROR"), q::SQLITE_OK => ("SQLiteException", "SQLITE_OK"), q::SQLITE_AUTH => ("SQLiteException", "SQLITE_AUTH"), q::SQLITE_SCHEMA => ("SQLiteException", "SQLITE_SCHEMA"), _ => ("SQLiteException", "SQLITE_UNKNOWN"),
    }
}
fn cstr(p: *const std::ffi::c_char) -> String { if p.is_null() { String::new() } else { unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned() } }
fn fail_code(t: &mut Thread, c: i32, sql: &str, msg: &str) -> Exc {
    if c & 255 == q::SQLITE_INTERRUPT { return t.throw("Landroid/os/OperationCanceledException;", ""); }
    let (cls, name) = code_name(c);
    let tail = if msg.is_empty() { String::new() } else { format!(": {msg}") };
    t.throw(&format!("Landroid/database/sqlite/{cls};"), &format!("{sql} (code {c} {name}){tail}"))
}
fn fail(t: &mut Thread, h: *mut q::sqlite3, msg: &str) -> Exc { let (c, s) = unsafe { (q::sqlite3_extended_errcode(h), cstr(q::sqlite3_errmsg(h))) }; if c == 0 { fail_code(t, 0, "unknown error", msg) } else { fail_code(t, c, &s, msg) } }
fn check(t: &mut Thread, a: A, r: c_int) -> R<u64> { if r == q::SQLITE_OK { Ok(0) } else { Err(fail(t, db(a).h, "")) } }

/// Файлы SQLite. Любое имя — из open, ATTACH, VACUUM INTO — сначала проходит через xFullPathname: здесь путь внутри
/// телефона превращается в путь на диске, мимо таблицы папок базу не открыть.
fn files() -> *const std::ffi::c_char {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        // `file:…?vfs=unix` выбрал бы родные файлы SQLite и обошёл проверку: ссылки выключены, родных наборов в списке нет
        assert_eq!(q::sqlite3_config(q::SQLITE_CONFIG_URI, 0 as c_int), q::SQLITE_OK);
        assert_eq!(q::sqlite3_initialize(), q::SQLITE_OK);
        let base = q::sqlite3_vfs_find(std::ptr::null());
        BASE.store(base, std::sync::atomic::Ordering::Release);
        let mut v = std::ptr::read(base);
        v.pNext = null_mut();
        v.zName = c"droid".as_ptr();
        v.xFullPathname = Some(full_path);
        loop { let old = q::sqlite3_vfs_find(std::ptr::null()); if old.is_null() { break } q::sqlite3_vfs_unregister(old); }
        q::sqlite3_vfs_register(Box::into_raw(Box::new(v)), 1);
    });
    c"droid".as_ptr()
}
/// Прагмы, которые называют файл или папку сами, мимо xFullPathname, — запрещены.
unsafe extern "C" fn allow(_: *mut c_void, what: c_int, a: *const std::ffi::c_char, _: *const std::ffi::c_char, _: *const std::ffi::c_char, _: *const std::ffi::c_char) -> c_int {
    if what != q::SQLITE_PRAGMA || a.is_null() { return q::SQLITE_OK }
    let n = unsafe { CStr::from_ptr(a) }.to_bytes();
    if [&b"lock_proxy_file"[..], b"temp_store_directory", b"data_store_directory"].iter().any(|x| n.eq_ignore_ascii_case(x)) { q::SQLITE_DENY } else { q::SQLITE_OK }
}
static BASE: std::sync::atomic::AtomicPtr<q::sqlite3_vfs> = std::sync::atomic::AtomicPtr::new(null_mut());
unsafe extern "C" fn full_path(_: *mut q::sqlite3_vfs, name: *const std::ffi::c_char, n: c_int, out: *mut std::ffi::c_char) -> c_int {
    let Ok(p) = unsafe { CStr::from_ptr(name) }.to_str() else { return q::SQLITE_CANTOPEN };
    let Ok(c) = CString::new(match posix::writable(p, true) { Ok(h) => h, Err(_) => return q::SQLITE_CANTOPEN }.to_string_lossy().into_owned()) else { return q::SQLITE_CANTOPEN };
    unsafe { let base = BASE.load(std::sync::atomic::Ordering::Acquire); (*base).xFullPathname.unwrap()(base, c.as_ptr(), n, out) }
}
#[test]
fn attach_stays_inside() {
    let d = std::env::temp_dir().join(format!("droid-sql-{}", std::process::id()));
    std::fs::create_dir_all(d.join("data")).unwrap();
    posix::mount("/sql-test", d.clone()); // своя точка: корень переставляют соседние тесты
    let out = std::env::temp_dir().join(format!("droid-out-{}.db", std::process::id()));
    unsafe {
        let mut h = null_mut();
        assert_eq!(q::sqlite3_open_v2(c"/sql-test/data/a.db".as_ptr(), &mut h, q::SQLITE_OPEN_READWRITE | q::SQLITE_OPEN_CREATE, files()), 0);
        q::sqlite3_set_authorizer(h, Some(allow), null_mut());
        let run = |s: String| { let c = CString::new(s).unwrap(); q::sqlite3_exec(h, c.as_ptr(), None, null_mut(), null_mut()) };
        assert_eq!(run("create table t(a); attach '/sql-test/data/b.db' as b; create table b.u(a)".into()), 0);
        run(format!("attach '{}' as c; create table c.x(a)", out.display()));
        run(format!("vacuum into '{}'", out.display()));
        assert_ne!(run(format!("pragma lock_proxy_file='{}'", out.display())), 0);
        assert_ne!(run(format!("PRAGMA main.LOCK_PROXY_FILE='{}'", out.display())), 0);
        run("insert into t values(1)".into());
        for v in ["", "?vfs=unix", "?vfs=unix-none", "?vfs=win32"] {
            run(format!("attach 'file:{}{v}' as d; create table d.x(a); detach d", out.display()));
            run(format!("vacuum into 'file:{}{v}'", out.display()));
            let (mut g, name) = (null_mut(), CString::new(format!("file:{}{v}", out.display())).unwrap());
            q::sqlite3_open_v2(name.as_ptr(), &mut g, q::SQLITE_OPEN_READWRITE | q::SQLITE_OPEN_CREATE, files());
            q::sqlite3_exec(g, c"create table x(a)".as_ptr(), None, null_mut(), null_mut());
            q::sqlite3_close(g);
        }
        assert!(q::sqlite3_vfs_find(c"unix".as_ptr()).is_null() && q::sqlite3_vfs_find(c"win32".as_ptr()).is_null());
        q::sqlite3_close(h);
    }
    assert!(d.join("data/a.db").exists() && d.join("data/b.db").exists());
    assert!(!out.exists());
    let _ = std::fs::remove_dir_all(&d);
}

unsafe extern "C" fn stopped(p: *mut c_void) -> c_int { unsafe { &*(p as *const Db) }.stop.load(SeqCst) as c_int }
/// Порядок строк для LOCALIZED и UNICODE: без учёта регистра, ё рядом с е.
unsafe extern "C" fn compare(_: *mut c_void, n: c_int, a: *const c_void, m: c_int, b: *const c_void) -> c_int {
    let f = |p: *const c_void, n: c_int| String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(p as *const u8, n as usize) }).into_owned();
    let k = |s: &str| -> Vec<(char, bool)> { s.chars().flat_map(|c| c.to_lowercase()).map(|c| if c == 'ё' { ('е', true) } else { (c, false) }).collect() };
    let (x, y) = (if n == 0 { String::new() } else { f(a, n) }, if m == 0 { String::new() } else { f(b, m) });
    k(&x).cmp(&k(&y)).then_with(|| y.cmp(&x)) as c_int
}
fn collate(h: *mut q::sqlite3, n: &CStr) { unsafe { q::sqlite3_create_collation_v2(h, n.as_ptr(), q::SQLITE_UTF8, null_mut(), Some(compare), None); } }
fn step(t: &mut Thread, a: A) -> c_int { let s = st(a) as usize; t.safe(move || unsafe { q::sqlite3_step(s as *mut _) }) }
/// Команда без строк в ответе.
fn done(t: &mut Thread, a: A) -> R<()> {
    match step(t, a) { q::SQLITE_DONE => Ok(()), q::SQLITE_ROW => Err(fail_code(t, 0, "unknown error", "Queries can be performed using SQLiteDatabase query or rawQuery methods only.")), _ => Err(fail(t, db(a).h, "")) }
}
fn one_row(t: &mut Thread, a: A) -> R<()> { match step(t, a) { q::SQLITE_ROW => Ok(()), _ => Err(fail(t, db(a).h, "")) } }
fn forever() -> q::sqlite3_destructor_type { q::SQLITE_TRANSIENT() }
fn col_text(s: *mut q::sqlite3_stmt, i: i32) -> Vec<u16> { unsafe { let p = sqlite3_column_text16(s, i) as *const u16; let n = sqlite3_column_bytes16(s, i) as usize / 2; if p.is_null() { vec![] } else { std::slice::from_raw_parts(p, n).to_vec() } } }
fn col_blob(s: *mut q::sqlite3_stmt, i: i32, text: bool) -> Vec<u8> { unsafe { let p = if text { q::sqlite3_column_text(s, i) } else { q::sqlite3_column_blob(s, i) as *const u8 }; let n = q::sqlite3_column_bytes(s, i) as usize; if p.is_null() { vec![] } else { std::slice::from_raw_parts(p, n).to_vec() } } }

macro_rules! sq { ($($n:literal => $f:expr),* $(,)?) => { &[$((concat!("Landroid/database/sqlite/SQLiteConnection;->", $n), { let f: Native = $f; f })),*] as Table }; }
pub static SQLITE: Table = sq!(
    "nativeOpen(Ljava/lang/String;ILjava/lang/String;ZZII)J" => |t, a| {
        let (p, f) = (text(a.r(0)), a.i(1));
        let flags = if f & 0x10000000 != 0 { q::SQLITE_OPEN_READWRITE | q::SQLITE_OPEN_CREATE } else if f & 1 != 0 { q::SQLITE_OPEN_READONLY } else { q::SQLITE_OPEN_READWRITE };
        let mut h = null_mut();
        let c = CString::new(p).unwrap_or_default();
        unsafe {
            let r = q::sqlite3_open_v2(c.as_ptr(), &mut h, flags | q::SQLITE_OPEN_FULLMUTEX, files());
            if r != q::SQLITE_OK { let e = q::sqlite3_extended_errcode(h); let m = cstr(q::sqlite3_errmsg(h)); q::sqlite3_close(h); return Err(fail_code(t, if e == 0 { r } else { e }, &m, "Could not open database")); }
            if flags & q::SQLITE_OPEN_READWRITE != 0 && q::sqlite3_db_readonly(h, std::ptr::null()) != 0 { q::sqlite3_close(h); return Err(fail_code(t, q::SQLITE_CANTOPEN, "unknown error", "Could not open the database in read/write mode.")); }
            q::sqlite3_set_authorizer(h, Some(allow), null_mut());
            q::sqlite3_busy_timeout(h, 2500);
            q::sqlite3_extended_result_codes(h, 1);
        }
        collate(h, c"UNICODE");
        boxed(Db { h, stop: AtomicBool::new(false) })
    },
    "nativeClose(J)V" => |t, a| { let r = unsafe { q::sqlite3_close(db(a).h) }; if r != q::SQLITE_OK { return Err(fail(t, db(a).h, "Count not close db.")); } drop_box::<Db>(a.j(0) as usize); Ok(0) },
    "nativeRegisterLocalizedCollators(JLjava/lang/String;)V" => |_, a| { collate(db(a).h, c"LOCALIZED"); Ok(0) },
    "nativePrepareStatement(JLjava/lang/String;)J" => |t, a| { let s = chars(a.r(2)); let mut o = null_mut(); let r = unsafe { sqlite3_prepare16_v2(db(a).h, s.as_ptr() as *const c_void, s.len() as i32 * 2, &mut o, null_mut()) }; if r != q::SQLITE_OK { let m = format!(", while compiling: {}", text(a.r(2))); return Err(fail(t, db(a).h, &m)); } Ok(o as u64) },
    "nativeFinalizeStatement(JJ)V" => |_, a| { unsafe { q::sqlite3_finalize(st(a)); } Ok(0) }, "nativeGetParameterCount(JJ)I" => |_, a| Ok(unsafe { q::sqlite3_bind_parameter_count(st(a)) } as u64), "nativeIsReadOnly(JJ)Z" => |_, a| yes(unsafe { q::sqlite3_stmt_readonly(st(a)) } != 0),
    "nativeGetColumnCount(JJ)I" => |_, a| Ok(unsafe { q::sqlite3_column_count(st(a)) } as u64), "nativeGetColumnName(JJI)Ljava/lang/String;" => |t, a| { let n = cstr(unsafe { q::sqlite3_column_name(st(a), a.i(4)) }); Ok(t.string(&n)? as u64) },
    "nativeBindNull(JJI)V" => |t, a| { let r = unsafe { q::sqlite3_bind_null(st(a), a.i(4)) }; check(t, a, r) }, "nativeBindLong(JJIJ)V" => |t, a| { let r = unsafe { q::sqlite3_bind_int64(st(a), a.i(4), a.j(5)) }; check(t, a, r) }, "nativeBindDouble(JJID)V" => |t, a| { let r = unsafe { q::sqlite3_bind_double(st(a), a.i(4), a.d(5)) }; check(t, a, r) },
    "nativeBindString(JJILjava/lang/String;)V" => |t, a| { let s = chars(a.r(5)); let p = if s.is_empty() { [0u16].as_ptr() } else { s.as_ptr() }; let r = unsafe { sqlite3_bind_text16(st(a), a.i(4), p as *const c_void, s.len() as i32 * 2, forever()) }; check(t, a, r) },
    "nativeBindBlob(JJI[B)V" => |t, a| { let b = array::<u8>(a.r(5)); let p = if b.is_empty() { [0u8].as_ptr() } else { b.as_ptr() }; let r = unsafe { q::sqlite3_bind_blob(st(a), a.i(4), p as *const c_void, b.len() as i32, forever()) }; check(t, a, r) },
    "nativeResetStatementAndClearBindings(JJ)V" => |t, a| { let r = unsafe { let r = q::sqlite3_reset(st(a)); if r == 0 { q::sqlite3_clear_bindings(st(a)) } else { r } }; check(t, a, r) },
    "nativeExecute(JJ)V" => |t, a| { done(t, a)?; Ok(0) }, "nativeExecuteForLong(JJ)J" => |t, a| { one_row(t, a)?; Ok(unsafe { q::sqlite3_column_int64(st(a), 0) } as u64) },
    "nativeExecuteForString(JJ)Ljava/lang/String;" => |t, a| { one_row(t, a)?; if unsafe { q::sqlite3_column_type(st(a), 0) } == q::SQLITE_NULL { return Ok(0); } let s = col_text(st(a), 0); Ok(t.string16(&s)? as u64) }, "nativeExecuteForBlobFileDescriptor(JJ)I" => |_, _| Ok(-1i32 as u32 as u64),
    "nativeExecuteForChangedRowCount(JJ)I" => |t, a| { done(t, a)?; Ok(unsafe { q::sqlite3_changes(db(a).h) } as u64) }, "nativeExecuteForLastInsertedRowId(JJ)J" => |t, a| { done(t, a)?; let h = db(a).h; Ok(unsafe { if q::sqlite3_changes(h) > 0 { q::sqlite3_last_insert_rowid(h) as u64 } else { -1i64 as u64 } }) },
    "nativeGetDbLookaside(J)I" => nop_g, "nativeCancel(J)V" => |_, a| { db(a).stop.store(true, SeqCst); Ok(0) }, "nativeResetCancel(JZ)V" => |_, a| { let d = db(a); d.stop.store(false, SeqCst); unsafe { q::sqlite3_progress_handler(d.h, if a.b(2) { 4 } else { 0 }, if a.b(2) { Some(stopped) } else { None }, d as *const Db as *mut c_void); } Ok(0) },
    "nativeExecuteForCursorWindow(JJJIIZ)J" => |t, a| {
        let (s, w) = (st(a), obj::<Win>(a, 4));
        let (mut from, need, all) = (a.i(6), a.i(7), a.b(8));
        w.clear();
        w.cols = unsafe { q::sqlite3_column_count(s) } as usize;
        let (mut total, mut added, mut full, mut tries) = (0, 0, false, 0);
        let mut bad = None;
        while !full || all {
            match step(t, a) {
                q::SQLITE_ROW => {
                    tries = 0;
                    total += 1;
                    if from >= total || full { continue; }
                    let row = read_row(s, w.cols);
                    let mut k = w.push(row);
                    if let Err(row) = k {
                        // строка не влезла: если до нужной ещё не дошли — начинаем окно заново с неё
                        if added > 0 && from + added <= need { w.clear(); from += added; added = 0; k = w.push(row); } else { k = Err(vec![]); }
                    }
                    if k.is_ok() { added += 1; } else { full = true; }
                }
                q::SQLITE_DONE => break,
                r if (r & 255 == q::SQLITE_LOCKED || r & 255 == q::SQLITE_BUSY) && tries < 50 => { tries += 1; t.safe(|| std::thread::sleep(std::time::Duration::from_millis(1))); }
                _ => { bad = Some(fail(t, db(a).h, "")); break; }
            }
        }
        unsafe { q::sqlite3_reset(s); }
        if let Some(e) = bad { return Err(e); }
        Ok((from as u32 as u64) << 32 | total as u32 as u64)
    },
);

// ---- окно курсора ----
enum Val { Null, Int(i64), Real(f64), Text(Vec<u8>), Blob(Vec<u8>) }
pub struct Win { name: String, rows: Vec<Vec<Val>>, cols: usize, used: usize, max: usize }
fn read_row(s: *mut q::sqlite3_stmt, n: usize) -> Vec<Val> { (0..n as i32).map(|i| unsafe { match q::sqlite3_column_type(s, i) { q::SQLITE_INTEGER => Val::Int(q::sqlite3_column_int64(s, i)), q::SQLITE_FLOAT => Val::Real(q::sqlite3_column_double(s, i)), q::SQLITE_TEXT => Val::Text(col_blob(s, i, true)), q::SQLITE_BLOB => Val::Blob(col_blob(s, i, false)), _ => Val::Null } }).collect() }
impl Win {
    fn clear(&mut self) { self.rows.clear(); self.used = 0; self.cols = 0.max(self.cols); }
    fn weigh(v: &Val) -> usize { match v { Val::Text(b) => b.len() + 1, Val::Blob(b) => b.len(), _ => 0 } }
    fn push(&mut self, r: Vec<Val>) -> Result<(), Vec<Val>> { let n = self.cols * 16 + 4 + r.iter().map(Win::weigh).sum::<usize>(); if self.used + n > self.max { return Err(r); } self.used += n; self.rows.push(r); Ok(()) }
    fn put(&mut self, r: usize, c: usize, v: Val) -> bool { let n = Win::weigh(&v); if self.used + n > self.max { return false; } let Some(x) = self.rows.get_mut(r).and_then(|r| r.get_mut(c)) else { return false }; self.used += n; *x = v; true }
}
fn wn(a: A) -> &'static mut Win { obj(a, 0) }
fn cell(t: &mut Thread, a: A) -> R<&'static Val> { let (r, c) = (a.i(2), a.i(3)); match wn(a).rows.get(r as usize).and_then(|r| r.get(c as usize)) { Some(v) => Ok(v), None => Err(t.throw("Ljava/lang/IllegalStateException;", &format!("Couldn't read row {r}, col {c} from CursorWindow.  Make sure the Cursor is initialized correctly before accessing data from it."))) } }
fn real(v: f64) -> String { let mut b = [0u8; 64]; unsafe { q::sqlite3_snprintf(64, b.as_mut_ptr() as *mut _, c"%.15g".as_ptr(), v); } CStr::from_bytes_until_nul(&b).map_or(String::new(), |s| s.to_string_lossy().into_owned()) }
fn blob_as(t: &mut Thread, what: &str) -> Exc { t.throw("Landroid/database/sqlite/SQLiteException;", &format!("unknown error (code 0 SQLITE_OK): Unable to convert BLOB to {what}")) }
fn words(t: &mut Thread, v: &Val) -> R<Option<String>> { Ok(Some(match v { Val::Text(b) => String::from_utf8_lossy(b).into_owned(), Val::Int(i) => i.to_string(), Val::Real(f) => real(*f), Val::Null => return Ok(None), Val::Blob(_) => return Err(blob_as(t, "string")) })) }
/// Число в начале строки, как strtoll и strtod.
fn number(s: &[u8]) -> f64 { let s = String::from_utf8_lossy(s); let s = s.trim_start(); let mut n = 0; for (i, _) in s.char_indices().map(|(i, c)| (i + c.len_utf8(), c)) { if s[..i].parse::<f64>().is_ok() { n = i; } else if i > n + 3 { break; } } s[..n].parse().unwrap_or(0.) }
fn whole(s: &[u8]) -> i64 { let s = String::from_utf8_lossy(s); let s = s.trim_start(); let (neg, d) = match s.strip_prefix('-') { Some(r) => (true, r), None => (false, s.strip_prefix('+').unwrap_or(s)) }; let mut v = 0i128; for c in d.bytes().take_while(u8::is_ascii_digit) { v = (v * 10 + (c - b'0') as i128).min(i64::MAX as i128 + 1); } (if neg { -v } else { v }).clamp(i64::MIN as i128, i64::MAX as i128) as i64 }
macro_rules! cw { ($($n:literal => $f:expr),* $(,)?) => { &[$((concat!("Landroid/database/CursorWindow;->", $n), { let f: Native = $f; f })),*] as Table }; }
pub static WINDOW: Table = cw!(
    "nativeCreate(Ljava/lang/String;I)J" => |_, a| boxed(Win { name: text(a.r(0)), rows: vec![], cols: 0, used: 0, max: a.i(1).max(0) as usize }), "nativeDispose(J)V" => |_, a| { drop_box::<Win>(a.j(0) as usize); Ok(0) }, "nativeGetName(J)Ljava/lang/String;" => |t, a| Ok(t.string(&wn(a).name)? as u64), "nativeClear(J)V" => |_, a| { let w = wn(a); w.clear(); w.cols = 0; Ok(0) },
    "nativeGetNumRows(J)I" => |_, a| Ok(wn(a).rows.len() as u64), "nativeSetNumColumns(JI)Z" => |_, a| { let w = wn(a); let n = a.u(2); if w.cols != 0 && w.cols != n || !w.rows.is_empty() { return yes(w.cols == n); } w.cols = n; Ok(1) }, "nativeAllocRow(J)Z" => |_, a| { let w = wn(a); let r = (0..w.cols).map(|_| Val::Null).collect(); yes(w.push(r).is_ok()) }, "nativeFreeLastRow(J)V" => |_, a| { let w = wn(a); if let Some(r) = w.rows.pop() { w.used = w.used.saturating_sub(w.cols * 16 + 4 + r.iter().map(Win::weigh).sum::<usize>()); } Ok(0) },
    "nativeGetType(JII)I" => |t, a| Ok(match cell(t, a)? { Val::Null => 0, Val::Int(_) => 1, Val::Real(_) => 2, Val::Text(_) => 3, Val::Blob(_) => 4 }),
    "nativeGetString(JII)Ljava/lang/String;" => |t, a| { let v = cell(t, a)?; match words(t, v)? { Some(s) => Ok(t.string(&s)? as u64), None => Ok(0) } },
    "nativeGetLong(JII)J" => |t, a| Ok(match cell(t, a)? { Val::Int(i) => *i, Val::Real(f) => *f as i64, Val::Text(b) => whole(b), Val::Null => 0, Val::Blob(_) => return Err(blob_as(t, "long")) } as u64),
    "nativeGetDouble(JII)D" => |t, a| Ok(match cell(t, a)? { Val::Int(i) => *i as f64, Val::Real(f) => *f, Val::Text(b) => number(b), Val::Null => 0., Val::Blob(_) => return Err(blob_as(t, "double")) }.to_bits()),
    "nativeGetBlob(JII)[B" => |t, a| match cell(t, a)? { Val::Blob(b) => Ok(t.new_bytes(b)? as u64), Val::Text(b) => { let mut b = b.clone(); b.push(0); Ok(t.new_bytes(&b)? as u64) } Val::Null => Ok(0), Val::Int(_) => Err(t.throw("Landroid/database/sqlite/SQLiteException;", "unknown error (code 0 SQLITE_OK): INTEGER data in nativeGetBlob ")), Val::Real(_) => Err(t.throw("Landroid/database/sqlite/SQLiteException;", "unknown error (code 0 SQLITE_OK): FLOAT data in nativeGetBlob ")) },
    "nativeCopyStringToBuffer(JIILandroid/database/CharArrayBuffer;)V" => |t, a| {
        let v = cell(t, a)?;
        let s: Vec<u16> = words(t, v)?.unwrap_or_default().encode_utf16().collect();
        let (fd, fs) = (joff!(t, "Landroid/database/CharArrayBuffer;", "data", "[C"), joff!(t, "Landroid/database/CharArrayBuffer;", "sizeCopied", "I"));
        let mut d: Ref = heap::get(a.r(4), fd);
        if d == 0 || array_len(d) < s.len() { d = t.array_of("C", s.len())?; heap::put(a.r(4), fd, d); }
        array_mut::<u16>(d)[..s.len()].copy_from_slice(&s);
        heap::put(a.r(4), fs, s.len() as i32);
        Ok(0)
    },
    "nativePutNull(JII)Z" => |_, a| yes(wn(a).put(a.u(2), a.u(3), Val::Null)), "nativePutLong(JJII)Z" => |_, a| yes(wn(a).put(a.u(4), a.u(5), Val::Int(a.j(2)))), "nativePutDouble(JDII)Z" => |_, a| yes(wn(a).put(a.u(4), a.u(5), Val::Real(a.d(2)))), "nativePutString(JLjava/lang/String;II)Z" => |_, a| yes(wn(a).put(a.u(3), a.u(4), Val::Text(text(a.r(2)).into_bytes()))), "nativePutBlob(J[BII)Z" => |_, a| yes(wn(a).put(a.u(3), a.u(4), Val::Blob(array::<u8>(a.r(2)).to_vec()))),
);
