//! TLS из com.android.org.conscrypt.NativeCrypto: сокеты (`SSL_do_handshake`, `SSL_read`…) и SSLEngine (`ENGINE_SSL_…`).
use super::crypto::{blob, blobs, bytes, cstr, ex, failed, ptr, sk, some, sure, PKG};
use super::*;
use crate::{conscrypt, heap, joff, net, posix};
use boring_sys as b;
use std::{ffi::{c_char, c_int, c_uint, c_void, CString}, ptr::{null, null_mut}, sync::{atomic::{AtomicBool, Ordering::Relaxed}, Mutex, OnceLock}};

/// Состояние одного соединения рядом с SSL.
struct App {
    /// BoringSSL не любит одновременные вызовы: читают и пишут из разных потоков Java.
    lock: Mutex<()>,
    stop: AtomicBool,
    fd: i32,
    errno: i32,
    /// SSLHandshakeCallbacks текущего вызова.
    callbacks: Ref,
    protocols: Vec<u8>,
    selector: bool,
}
fn index() -> c_int { static I: OnceLock<c_int> = OnceLock::new(); *I.get_or_init(|| unsafe { b::SSL_get_ex_new_index(0, null_mut(), null_mut(), None, None) }) }
unsafe fn app(s: *const b::SSL) -> &'static mut App { &mut *(b::SSL_get_ex_data(s, index()) as *mut App) }

// ---- обратные вызовы в Java ----

fn callback(t: &mut Thread, s: *const b::SSL, name: &str, sig: &str, args: &[u32]) -> R<u64> {
    let o = unsafe { app(s) }.callbacks;
    if o == 0 { return Err(t.npe("sslHandshakeCallbacks == null")); }
    let m = class_of(o).find_method(sym(name.as_bytes()), sym(sig.as_bytes())).unwrap();
    let mut v = vec![o];
    v.extend_from_slice(args);
    t.call_virtual(m, &v)
}
fn long(v: u64) -> [u32; 2] { [v as u32, (v >> 32) as u32] }
unsafe fn buffers(s: *const c_void) -> Vec<Vec<u8>> { sk::<b::CRYPTO_BUFFER>(s as *const _).into_iter().map(|c| std::slice::from_raw_parts(b::CRYPTO_BUFFER_data(c), b::CRYPTO_BUFFER_len(c)).to_vec()).collect() }
unsafe extern "C" fn on_verify(s: *mut b::SSL, alert: *mut u8) -> b::ssl_verify_result_t {
    let t = current();
    let r = (|| -> R<()> {
        let chain = blobs(t, &buffers(b::SSL_get0_peer_certificates(s) as *const c_void))?;
        let c = b::SSL_get_pending_cipher(s);
        let kx = if c.is_null() { "UNKNOWN".into() } else { cstr(b::SSL_CIPHER_get_kx_name(c)) };
        let m = t.string(&kx)?;
        callback(t, s, "verifyCertificateChain", "([[BLjava/lang/String;)V", &[chain, m])?;
        Ok(())
    })();
    if r.is_ok() { return b::ssl_verify_result_t::ssl_verify_ok; }
    *alert = 46; // certificate_unknown
    b::ssl_verify_result_t::ssl_verify_invalid
}
unsafe extern "C" fn on_cert(s: *mut b::SSL, _: *mut c_void) -> c_int {
    let t = current();
    if t.exception != 0 { return 0; }
    let r = (|| -> R<u64> {
        if b::SSL_is_server(s) != 0 { return callback(t, s, "serverCertificateRequested", "()V", &[]); }
        let mut p = null();
        let n = b::SSL_get0_certificate_types(s, &mut p);
        let kinds = t.new_bytes(if n == 0 { &[] } else { std::slice::from_raw_parts(p, n) })?;
        let mut q = null();
        let n = b::SSL_get0_peer_verify_algorithms(s, &mut q);
        let algs = t.array_of("I", n)?;
        for i in 0..n { array_mut::<i32>(algs)[i] = *q.add(i) as i32; }
        let ca = blobs(t, &buffers(b::SSL_get0_server_requested_CAs(s) as *const c_void))?;
        callback(t, s, "clientCertificateRequested", "([B[I[[B)V", &[kinds, algs, ca])
    })();
    r.is_ok() as c_int
}
unsafe extern "C" fn on_info(s: *const b::SSL, kind: c_int, v: c_int) {
    let t = current();
    if t.exception != 0 || (kind != b::SSL_CB_HANDSHAKE_START as c_int && kind != b::SSL_CB_HANDSHAKE_DONE as c_int) || app(s).callbacks == 0 { return; }
    let _ = callback(t, s, "onSSLStateChange", "(II)V", &[kind as u32, v as u32]);
}
unsafe extern "C" fn on_session(s: *mut b::SSL, x: *mut b::SSL_SESSION) -> c_int {
    let t = current();
    if t.exception == 0 && app(s).callbacks != 0 { let _ = callback(t, s, "onNewSessionEstablished", "(J)V", &long(x as u64)); }
    0 // ссылку Java берёт сама
}
unsafe extern "C" fn on_find_session(s: *mut b::SSL, id: *const u8, n: c_int, copy: *mut c_int) -> *mut b::SSL_SESSION {
    let t = current();
    *copy = 0;
    if t.exception != 0 || app(s).callbacks == 0 { return null_mut(); }
    let r = (|| -> R<u64> { let v = t.new_bytes(std::slice::from_raw_parts(id, n as usize))?; callback(t, s, "serverSessionRequested", "([B)J", &[v]) })();
    r.unwrap_or(0) as usize as *mut _
}
unsafe extern "C" fn on_alpn(s: *mut b::SSL, out: *mut *const u8, len: *mut u8, from: *const u8, n: c_uint, _: *mut c_void) -> c_int {
    let (t, x) = (current(), app(s));
    if x.selector {
        let v = std::slice::from_raw_parts(from, n as usize);
        let r = (|| -> R<i32> { let a = t.new_bytes(v)?; Ok(callback(t, s, "selectApplicationProtocol", "([B)I", &[a])? as i32) })();
        let Ok(at) = r else { return b::SSL_TLSEXT_ERR_ALERT_FATAL as c_int };
        if at < 0 || at as usize >= v.len() { return b::SSL_TLSEXT_ERR_NOACK as c_int; }
        *len = v[at as usize];
        *out = from.add(at as usize + 1);
        return b::SSL_TLSEXT_ERR_OK as c_int;
    }
    // порядок предпочтения — сервера
    let mut p = &x.protocols[..];
    let theirs = std::slice::from_raw_parts(from, n as usize);
    while let Some((&k, rest)) = p.split_first() {
        let (name, next) = rest.split_at((k as usize).min(rest.len()));
        let mut q = 0;
        while q < theirs.len() { let k = theirs[q] as usize; if theirs.get(q + 1..q + 1 + k) == Some(name) { *len = k as u8; *out = from.add(q + 1); return b::SSL_TLSEXT_ERR_OK as c_int; } q += 1 + k; }
        p = next;
    }
    b::SSL_TLSEXT_ERR_NOACK as c_int
}
unsafe extern "C" fn on_psk_client(s: *mut b::SSL, hint: *const c_char, id: *mut c_char, id_max: c_uint, key: *mut u8, key_max: c_uint) -> c_uint {
    let t = current();
    let r = (|| -> R<u32> {
        let h = if hint.is_null() { 0 } else { t.string(&cstr(hint))? };
        let (i, k) = (t.array_of("B", id_max as usize)?, t.array_of("B", key_max as usize)?);
        let n = callback(t, s, "clientPSKKeyRequested", "(Ljava/lang/String;[B[B)I", &[h, i, k])? as u32;
        if n == 0 || n > key_max { return Ok(0); }
        std::ptr::copy_nonoverlapping(array::<u8>(i).as_ptr(), id as *mut u8, id_max as usize);
        std::ptr::copy_nonoverlapping(array::<u8>(k).as_ptr(), key, n as usize);
        Ok(n)
    })();
    r.unwrap_or(0)
}
unsafe extern "C" fn on_psk_server(s: *mut b::SSL, id: *const c_char, key: *mut u8, key_max: c_uint) -> c_uint {
    let t = current();
    let r = (|| -> R<u32> {
        let h = b::SSL_get_psk_identity_hint(s);
        let h = if h.is_null() { 0 } else { t.string(&cstr(h))? };
        let i = t.string(&cstr(id))?;
        let k = t.array_of("B", key_max as usize)?;
        let n = callback(t, s, "serverPSKKeyRequested", "(Ljava/lang/String;Ljava/lang/String;[B)I", &[h, i, k])? as u32;
        if n == 0 || n > key_max { return Ok(0); }
        std::ptr::copy_nonoverlapping(array::<u8>(k).as_ptr(), key, n as usize);
        Ok(n)
    })();
    r.unwrap_or(0)
}

// ---- BIO над нашими сокетами ----

unsafe extern "C" fn sock_read(io: *mut b::BIO, out: *mut c_char, n: c_int) -> c_int {
    let x = &mut *(b::BIO_get_data(io) as *mut App);
    b::BIO_clear_retry_flags(io);
    let v = std::slice::from_raw_parts_mut(out as *mut u8, n.max(0) as usize);
    match net::with(x.fd, |s, _| s.recv(v, 0, true)) { Ok((k, _)) => k as c_int, Err(posix::EAGAIN) => { b::BIO_set_retry_read(io); -1 } Err(e) => { x.errno = e; -1 } }
}
unsafe extern "C" fn sock_write(io: *mut b::BIO, from: *const c_char, n: c_int) -> c_int {
    let x = &mut *(b::BIO_get_data(io) as *mut App);
    b::BIO_clear_retry_flags(io);
    let v = std::slice::from_raw_parts(from as *const u8, n.max(0) as usize);
    match net::with(x.fd, |s, _| s.send(v, None, 0, true)) { Ok(k) => k as c_int, Err(posix::EAGAIN) => { b::BIO_set_retry_write(io); -1 } Err(e) => { x.errno = e; -1 } }
}
unsafe extern "C" fn sock_ctrl(_: *mut b::BIO, cmd: c_int, _: std::ffi::c_long, _: *mut c_void) -> std::ffi::c_long { (cmd == b::BIO_CTRL_FLUSH as c_int) as _ }
unsafe extern "C" fn sock_new(io: *mut b::BIO) -> c_int { b::BIO_set_init(io, 1); 1 }
unsafe fn sock_bio(x: *mut App) -> *mut b::BIO {
    static M: OnceLock<usize> = OnceLock::new();
    let m = *M.get_or_init(|| { let m = b::BIO_meth_new(101, c"posix".as_ptr()); b::BIO_meth_set_read(m, Some(sock_read)); b::BIO_meth_set_write(m, Some(sock_write)); b::BIO_meth_set_ctrl(m, Some(sock_ctrl)); b::BIO_meth_set_create(m, Some(sock_new)); m as usize });
    let io = b::BIO_new(m as *const b::BIO_METHOD);
    b::BIO_set_data(io, x as *mut c_void);
    io
}

const HANDSHAKE: &str = "Ljavax/net/ssl/SSLHandshakeException;";
const PROTOCOL: &str = "Ljavax/net/ssl/SSLProtocolException;";
const PLAIN: &str = "Ljavax/net/ssl/SSLException;";
/// Что пошло не так, словами conscrypt.
unsafe fn broken(t: &mut Thread, s: *mut b::SSL, code: c_int, what: &str, class: &str) -> Exc {
    if t.exception != 0 { b::ERR_clear_error(); return Exc; }
    let mut class = class;
    let why = match code as i64 {
        6 => "SSL shutdown gracefully".to_string(),
        5 => { if class == PROTOCOL { class = PLAIN; } match app(s).errno { 0 => "I/O error during system call, Connection closed by peer".into(), e => format!("I/O error during system call, {}", posix::error_name(e)) } }
        1 => "Failure in SSL library, usually a protocol error".into(),
        c => format!("Unknown SSL error {c}"),
    };
    let mut m = format!("{what}: ssl={s:?}: {why}");
    loop {
        let (mut f, mut l) = (null(), 0);
        let e = b::ERR_get_error_line(&mut f, &mut l);
        if e == 0 { break; }
        let mut v = [0i8; 256];
        b::ERR_error_string_n(e, v.as_mut_ptr() as *mut _, 256);
        m.push_str(&format!("\n{} ({}:{l})", cstr(v.as_ptr() as *const _), cstr(f).rsplit('/').next().unwrap_or("")));
    }
    ex(t, class, &m)
}
fn ssl(t: &mut Thread, a: A) -> R<*mut b::SSL> { ptr(t, a, 0) }
fn handle(t: &mut Thread, r: Ref) -> R<i32> {
    if r == 0 { return Err(t.npe("fd == null")); }
    let fd: i32 = heap::get(r, joff!(t, "Ljava/io/FileDescriptor;", "descriptor", "I"));
    if fd < 0 { return Err(ex(t, "Ljava/net/SocketException;", "Socket is closed")); }
    Ok(fd)
}
/// Подождать сокет после WANT_READ / WANT_WRITE.
unsafe fn wait(t: &mut Thread, s: *mut b::SSL, code: c_int, ms: i32, until: &mut Option<std::time::Instant>, what: &str) -> R<()> {
    let x = app(s);
    let ev = if code == b::SSL_ERROR_WANT_WRITE as c_int { 4 } else { 1 };
    let ms = if ms <= 0 { -1 } else { let u = *until.get_or_insert_with(|| std::time::Instant::now() + std::time::Duration::from_millis(ms as u64)); u.saturating_duration_since(std::time::Instant::now()).as_millis() as i32 };
    let (fd, stop) = (x.fd, &x.stop);
    let r = t.safe(|| net::poll(&[(fd, ev)], &mut [0], ms, stop));
    if x.stop.load(Relaxed) { return Err(ex(t, "Ljava/net/SocketException;", "Socket closed")); }
    match r { Ok(0) => Err(ex(t, "Ljava/net/SocketTimeoutException;", what)), Ok(_) => Ok(()), Err(e) => Err(ex(t, PLAIN, posix::error_name(e))) }
}
/// Вызов BoringSSL под замком соединения: (результат, код SSL_ERROR).
unsafe fn step(t: &mut Thread, s: *mut b::SSL, cb: Ref, f: impl FnOnce() -> c_int) -> (c_int, c_int) {
    let x = app(s);
    let g = t.lock(&x.lock);
    let before = std::mem::replace(&mut app(s).callbacks, cb);
    app(s).errno = 0;
    b::ERR_clear_error();
    let r = f();
    let code = b::SSL_get_error(s, r);
    app(s).callbacks = before;
    drop(g);
    (r, code)
}
const READ: c_int = 2;
const WRITE: c_int = 3;
const ZERO: c_int = 6;
/// Результат ENGINE_…: сколько байт, минус код «подожди», либо исключение.
unsafe fn engine(t: &mut Thread, s: *mut b::SSL, (r, code): (c_int, c_int), what: &str) -> R<u64> {
    if t.exception != 0 { b::ERR_clear_error(); return Err(Exc); }
    match code { 0 => Ok(r as u32 as u64), READ | WRITE | ZERO => Ok(-code as u32 as u64), 5 if app(s).errno == 0 && b::ERR_peek_error() == 0 => Err(ex(t, PLAIN, "Connection closed by peer")), c => Err(broken(t, s, c, what, PROTOCOL)) }
}
unsafe fn out(t: &mut Thread, f: impl FnOnce(*mut *const u8, *mut usize)) -> R<u64> { let (mut p, mut n) = (null(), 0); f(&mut p, &mut n); if n == 0 || p.is_null() { return Ok(0); } let v = std::slice::from_raw_parts(p, n).to_vec(); blob(t, &v) }
unsafe fn suite(t: &mut Thread, c: *const b::SSL_CIPHER) -> R<u64> { if c.is_null() { return Ok(0); } let s = cstr(b::SSL_CIPHER_standard_name(c)); Ok(t.string(&s)? as u64) }
unsafe fn session(t: &mut Thread, s: *mut b::SSL) -> R<*mut b::SSL_SESSION> { let x = b::SSL_get_session(s); if x.is_null() { Err(failed(t, "SSL_get_session")) } else { Ok(x) } }
unsafe fn slice(t: &mut Thread, r: Ref, off: i32, n: i32) -> R<&'static mut [u8]> { let v = bytes(t, r)?; if off < 0 || n < 0 || off as usize + n as usize > v.len() { return Err(ex(t, "Ljava/lang/ArrayIndexOutOfBoundsException;", "byteOffset")); } Ok(&mut v[off as usize..][..n as usize]) }

pub static TABLE: &[(&str, Native)] = conscrypt! {
    "get_cipher_names(Ljava/lang/String;)[Ljava/lang/String;" => |t, a| {
        let c = b::SSL_CTX_new(b::TLS_with_buffers_method());
        let sel = CString::new(text(a.r(0))).unwrap_or_default();
        let ok = b::SSL_CTX_set_cipher_list(c, sel.as_ptr());
        let mut v = vec![];
        for x in sk::<b::SSL_CIPHER>(b::SSL_CTX_get_ciphers(c) as *const _) { v.push(cstr(b::SSL_CIPHER_standard_name(x))); v.push(cstr(b::SSL_CIPHER_get_name(x))); }
        b::SSL_CTX_free(c);
        if ok == 0 { return Err(failed(t, "SSL_CTX_set_cipher_list")); }
        Ok(t.string_array(&v)? as u64)
    },
    "SSL_CTX_new()J" => |t, _a| {
        let c = b::SSL_CTX_new(b::TLS_with_buffers_method());
        if c.is_null() { return Err(failed(t, "SSL_CTX_new")); }
        b::SSL_CTX_set_mode(c, (b::SSL_MODE_ENABLE_PARTIAL_WRITE | b::SSL_MODE_ACCEPT_MOVING_WRITE_BUFFER | b::SSL_MODE_RELEASE_BUFFERS | b::SSL_MODE_CBC_RECORD_SPLITTING) as _);
        b::SSL_CTX_set_session_cache_mode(c, (b::SSL_SESS_CACHE_BOTH | b::SSL_SESS_CACHE_NO_INTERNAL) as c_int);
        b::SSL_CTX_set_info_callback(c, Some(on_info));
        b::SSL_CTX_set_cert_cb(c, Some(on_cert), null_mut());
        b::SSL_CTX_sess_set_new_cb(c, Some(on_session));
        b::SSL_CTX_sess_set_get_cb(c, Some(on_find_session));
        Ok(c as u64)
    },
    "SSL_CTX_free(J·AbstractSessionContext;)V" => |_t, a| { b::SSL_CTX_free(a.j(0) as usize as *mut _); Ok(0) },
    "SSL_CTX_set_session_id_context(J·AbstractSessionContext;[B)V" => |t, a| { let v = bytes(t, a.r(3))?; let r = b::SSL_CTX_set_session_id_context(ptr(t, a, 0)?, v.as_ptr(), v.len()); sure(t, r, "session id context") },
    "SSL_CTX_set_timeout(J·AbstractSessionContext;J)J" => |t, a| Ok(b::SSL_CTX_set_timeout(ptr(t, a, 0)?, a.j(3) as _) as u64),
    "SSL_new(J·AbstractSessionContext;)J" => |t, a| {
        let s = b::SSL_new(ptr(t, a, 0)?);
        if s.is_null() { return Err(failed(t, "Unable to create SSL structure")); }
        let x = Box::new(App { lock: Mutex::new(()), stop: AtomicBool::new(false), fd: -1, errno: 0, callbacks: 0, protocols: vec![], selector: false });
        b::SSL_set_ex_data(s, index(), Box::into_raw(x) as *mut c_void);
        b::SSL_set_custom_verify(s, b::SSL_VERIFY_PEER as c_int, Some(on_verify));
        Ok(s as u64)
    },
    "SSL_free(J·NativeSsl;)V" => |t, a| { let s = ssl(t, a)?; let x = b::SSL_get_ex_data(s, index()) as *mut App; b::SSL_free(s); if !x.is_null() { drop(Box::from_raw(x)); } Ok(0) },
    "SSL_interrupt(J·NativeSsl;)V" => |_t, a| { if a.j(0) != 0 { app(a.j(0) as usize as *const _).stop.store(true, Relaxed); net::changed(); } Ok(0) },
    "SSL_clear_error()V" => |_t, _a| { b::ERR_clear_error(); Ok(0) },

    // настройка
    "SSL_accept_renegotiations(J·NativeSsl;)V" => |t, a| { b::SSL_set_renegotiate_mode(ssl(t, a)?, b::ssl_renegotiate_mode_t::ssl_renegotiate_freely); Ok(0) },
    "SSL_set_connect_state(J·NativeSsl;)V" => |t, a| { b::SSL_set_connect_state(ssl(t, a)?); Ok(0) },
    "SSL_set_accept_state(J·NativeSsl;)V" => |t, a| { b::SSL_set_accept_state(ssl(t, a)?); Ok(0) },
    "SSL_set_session_creation_enabled(J·NativeSsl;Z)V" => |_t, _a| Ok(0),
    "SSL_get_mode(J·NativeSsl;)J" => |t, a| Ok(b::SSL_get_mode(ssl(t, a)?) as u64),
    "SSL_set_mode(J·NativeSsl;J)J" => |t, a| Ok(b::SSL_set_mode(ssl(t, a)?, a.j(3) as _) as u64),
    "SSL_clear_mode(J·NativeSsl;J)J" => |t, a| Ok(b::SSL_clear_mode(ssl(t, a)?, a.j(3) as _) as u64),
    "SSL_get_options(J·NativeSsl;)J" => |t, a| Ok(b::SSL_get_options(ssl(t, a)?) as u64),
    "SSL_set_options(J·NativeSsl;J)J" => |t, a| Ok(b::SSL_set_options(ssl(t, a)?, a.j(3) as _) as u64),
    "SSL_clear_options(J·NativeSsl;J)J" => |t, a| Ok(b::SSL_clear_options(ssl(t, a)?, a.j(3) as _) as u64),
    "SSL_set_protocol_versions(J·NativeSsl;II)I" => |t, a| { let s = ssl(t, a)?; let ok = b::SSL_set_min_proto_version(s, a.r(3) as u16) != 0 && b::SSL_set_max_proto_version(s, a.r(4) as u16) != 0; b::ERR_clear_error(); Ok(ok as u64) },
    "SSL_set_cipher_lists(J·NativeSsl;[Ljava/lang/String;)V" => |t, a| {
        let s = ssl(t, a)?;
        if a.r(3) == 0 { return Err(t.npe("cipherSuites == null")); }
        let v: Vec<String> = array::<Ref>(a.r(3)).iter().map(|&x| if x == 0 { String::new() } else { text(x) }).collect();
        if v.is_empty() { b::SSL_set_cipher_list(s, c"".as_ptr()); b::ERR_clear_error(); return Ok(0); }
        let c = CString::new(v.join(":")).unwrap_or_default();
        if b::SSL_set_strict_cipher_list(s, c.as_ptr()) == 0 { b::ERR_clear_error(); return Err(ex(t, "Ljava/lang/IllegalArgumentException;", "Illegal cipher suite strings.")); }
        Ok(0)
    },
    "SSL_get_ciphers(J·NativeSsl;)[J" => |t, a| { let v = sk::<c_void>(b::SSL_get_ciphers(ssl(t, a)?) as *const _); let r = t.array_of("J", v.len())?; for (i, p) in v.iter().enumerate() { array_mut::<i64>(r)[i] = *p as i64; } Ok(r as u64) },
    "SSL_CIPHER_get_kx_name(J)Ljava/lang/String;" => |t, a| { let s = cstr(b::SSL_CIPHER_get_kx_name(ptr(t, a, 0)?)); Ok(t.string(&s)? as u64) },
    "SSL_set_verify(J·NativeSsl;I)V" => |t, a| { b::SSL_set_custom_verify(ssl(t, a)?, a.i(3), Some(on_verify)); Ok(0) },
    "SSL_set_tlsext_host_name(J·NativeSsl;Ljava/lang/String;)V" => |t, a| { let n = CString::new(text(a.r(3))).unwrap_or_default(); let r = b::SSL_set_tlsext_host_name(ssl(t, a)?, n.as_ptr()); sure(t, r, "SNI") },
    "SSL_get_servername(J·NativeSsl;)Ljava/lang/String;" => |t, a| { let p = b::SSL_get_servername(ssl(t, a)?, 0); if p.is_null() { return Ok(0); } let s = cstr(p); Ok(t.string(&s)? as u64) },
    "SSL_enable_ocsp_stapling(J·NativeSsl;)V" => |t, a| { b::SSL_enable_ocsp_stapling(ssl(t, a)?); Ok(0) },
    "SSL_get_ocsp_response(J·NativeSsl;)[B" => |t, a| { let s = ssl(t, a)?; out(t, |p, n| b::SSL_get0_ocsp_response(s, p, n)) },
    "SSL_set_ocsp_response(J·NativeSsl;[B)V" => |t, a| { let v = bytes(t, a.r(3))?; let r = b::SSL_set_ocsp_response(ssl(t, a)?, v.as_ptr(), v.len()); sure(t, r, "ocsp") },
    "SSL_enable_signed_cert_timestamps(J·NativeSsl;)V" => |t, a| { b::SSL_enable_signed_cert_timestamps(ssl(t, a)?); Ok(0) },
    "SSL_get_signed_cert_timestamp_list(J·NativeSsl;)[B" => |t, a| { let s = ssl(t, a)?; out(t, |p, n| b::SSL_get0_signed_cert_timestamp_list(s, p, n)) },
    "SSL_set_signed_cert_timestamp_list(J·NativeSsl;[B)V" => |t, a| { let v = bytes(t, a.r(3))?; let r = b::SSL_set_signed_cert_timestamp_list(ssl(t, a)?, v.as_ptr(), v.len()); sure(t, r, "sct") },
    "SSL_enable_tls_channel_id(J·NativeSsl;)V" => |t, a| { b::SSL_enable_tls_channel_id(ssl(t, a)?); Ok(0) },
    "SSL_get_tls_channel_id(J·NativeSsl;)[B" => |t, a| { let mut v = [0u8; 64]; if b::SSL_get_tls_channel_id(ssl(t, a)?, v.as_mut_ptr(), 64) != 64 { return Ok(0); } blob(t, &v) },
    "SSL_set1_tls_channel_id(J·NativeSsl;·NativeRef$EVP_PKEY;)V" => |t, a| { let k: i64 = heap::get(a.r(3), joff!(t, "Lcom/android/org/conscrypt/NativeRef;", "address", "J")); let r = b::SSL_set1_tls_channel_id(ssl(t, a)?, k as usize as *mut _); sure(t, r, "channel id") },
    "SSL_get_tls_unique(J·NativeSsl;)[B" => |t, a| { let mut v = [0u8; 64]; let mut n = 0; if b::SSL_get_tls_unique(ssl(t, a)?, v.as_mut_ptr(), &mut n, 64) != 1 { b::ERR_clear_error(); return Ok(0); } blob(t, &v[..n]) },
    "SSL_export_keying_material(J·NativeSsl;[B[BI)[B" => |t, a| {
        let (s, l) = (ssl(t, a)?, bytes(t, a.r(3))?);
        let c: &[u8] = if a.r(4) == 0 { &[] } else { array::<u8>(a.r(4)) };
        let mut v = vec![0u8; a.u(5)];
        if b::SSL_export_keying_material(s, v.as_mut_ptr(), v.len(), l.as_ptr() as *const _, l.len(), c.as_ptr(), c.len(), (a.r(4) != 0) as c_int) != 1 { return Err(failed(t, "SSL_export_keying_material")); }
        blob(t, &v)
    },
    "SSL_use_psk_identity_hint(J·NativeSsl;Ljava/lang/String;)V" => |t, a| { let s = ssl(t, a)?; let h = CString::new(if a.r(3) == 0 { String::new() } else { text(a.r(3)) }).unwrap_or_default(); let r = b::SSL_use_psk_identity_hint(s, if a.r(3) == 0 { null() } else { h.as_ptr() }); sure(t, r, "psk hint") },
    "set_SSL_psk_client_callback_enabled(J·NativeSsl;Z)V" => |t, a| { b::SSL_set_psk_client_callback(ssl(t, a)?, if a.b(3) { Some(on_psk_client) } else { None }); Ok(0) },
    "set_SSL_psk_server_callback_enabled(J·NativeSsl;Z)V" => |t, a| { b::SSL_set_psk_server_callback(ssl(t, a)?, if a.b(3) { Some(on_psk_server) } else { None }); Ok(0) },
    "SSL_get_signature_algorithm_key_type(I)I" => |_t, a| Ok(b::SSL_get_signature_algorithm_key_type(a.r(0) as u16) as u64),
    "setLocalCertsAndPrivateKey(J·NativeSsl;[[B·NativeRef$EVP_PKEY;)V" => |t, a| {
        let s = ssl(t, a)?;
        if a.r(3) == 0 || a.r(4) == 0 { return Err(t.npe("certificates == null")); }
        let k: i64 = heap::get(a.r(4), joff!(t, "Lcom/android/org/conscrypt/NativeRef;", "address", "J"));
        let v: Vec<*mut b::CRYPTO_BUFFER> = array::<Ref>(a.r(3)).iter().map(|&x| { let d = array::<u8>(x); b::CRYPTO_BUFFER_new(d.as_ptr(), d.len(), null_mut()) }).collect();
        let r = b::SSL_set_chain_and_key(s, v.as_ptr() as *const _, v.len(), k as usize as *mut _, null());
        for x in v { b::CRYPTO_BUFFER_free(x); }
        if r == 0 { return Err(failed(t, "Error configuring certificate")); }
        Ok(0)
    },
    "SSL_set_client_CA_list(J·NativeSsl;[[B)V" => |t, a| {
        let s = ssl(t, a)?;
        if a.r(3) == 0 { return Err(t.npe("principals == null")); }
        let st = b::OPENSSL_sk_new_null();
        for &x in array::<Ref>(a.r(3)) { let d = array::<u8>(x); b::OPENSSL_sk_push(st, b::CRYPTO_BUFFER_new(d.as_ptr(), d.len(), null_mut()) as *mut c_void); }
        b::SSL_set0_client_CAs(s, st as *mut _);
        Ok(0)
    },
    "setApplicationProtocols(J·NativeSsl;Z[B)V" => |t, a| {
        let (s, v) = (ssl(t, a)?, bytes(t, a.r(4))?);
        if a.b(3) { if b::SSL_set_alpn_protos(s, v.as_ptr(), v.len()) != 0 { return Err(failed(t, "Unable to set ALPN protocols for client")); } }
        else { app(s).protocols = v.to_vec(); b::SSL_CTX_set_alpn_select_cb(b::SSL_get_SSL_CTX(s), Some(on_alpn), null_mut()); }
        Ok(0)
    },
    "setHasApplicationProtocolSelector(J·NativeSsl;Z)V" => |t, a| { let s = ssl(t, a)?; app(s).selector = a.b(3); if a.b(3) { b::SSL_CTX_set_alpn_select_cb(b::SSL_get_SSL_CTX(s), Some(on_alpn), null_mut()); } Ok(0) },
    "getApplicationProtocol(J·NativeSsl;)[B" => |t, a| { let s = ssl(t, a)?; let mut k: c_uint = 0; out(t, |p, n| { b::SSL_get0_alpn_selected(s, p, &mut k); *n = k as usize; }) },

    // сведения о соединении
    "SSL_get_current_cipher(J·NativeSsl;)Ljava/lang/String;" => |t, a| { let c = b::SSL_get_current_cipher(ssl(t, a)?); suite(t, c) },
    "SSL_get_version(J·NativeSsl;)Ljava/lang/String;" => |t, a| { let s = cstr(b::SSL_get_version(ssl(t, a)?)); Ok(t.string(&s)? as u64) },
    "SSL_get0_peer_certificates(J·NativeSsl;)[[B" => |t, a| { let p = b::SSL_get0_peer_certificates(ssl(t, a)?); if p.is_null() { return Ok(0); } Ok(blobs(t, &buffers(p as *const c_void))? as u64) },
    "SSL_get_shutdown(J·NativeSsl;)I" => |t, a| Ok(b::SSL_get_shutdown(ssl(t, a)?) as u64),
    "SSL_get_error(J·NativeSsl;I)I" => |t, a| Ok(b::SSL_get_error(ssl(t, a)?, a.i(3)) as u64),
    "SSL_max_seal_overhead(J·NativeSsl;)I" => |t, a| Ok(b::SSL_max_seal_overhead(ssl(t, a)?) as u64),
    "SSL_pending_readable_bytes(J·NativeSsl;)I" => |t, a| Ok(b::SSL_pending(ssl(t, a)?) as u64),
    "SSL_pending_written_bytes_in_BIO(J)I" => |t, a| Ok(b::BIO_ctrl_pending(ptr(t, a, 0)?) as u64),
    "SSL_session_id(J·NativeSsl;)[B" => |t, a| { let s = ssl(t, a)?; let x = b::SSL_get_session(s); if x.is_null() { return blob(t, &[]); } let mut n = 0; let p = b::SSL_SESSION_get_id(x, &mut n); let v = if n == 0 { vec![] } else { std::slice::from_raw_parts(p, n as usize).to_vec() }; blob(t, &v) },
    "SSL_session_reused(J·NativeSsl;)Z" => |t, a| Ok(b::SSL_session_reused(ssl(t, a)?) as u64),
    "SSL_get_time(J·NativeSsl;)J" => |t, a| { let s = ssl(t, a)?; let x = b::SSL_get_session(s); Ok(if x.is_null() { 0 } else { b::SSL_SESSION_get_time(x) as u64 * 1000 }) },
    "SSL_get_timeout(J·NativeSsl;)J" => |t, a| { let s = ssl(t, a)?; let x = b::SSL_get_session(s); Ok(if x.is_null() { 0 } else { b::SSL_SESSION_get_timeout(x) as u64 * 1000 }) },
    "SSL_set_timeout(J·NativeSsl;J)J" => |t, a| { let s = ssl(t, a)?; let x = session(t, s)?; Ok(b::SSL_SESSION_set_timeout(x, (a.j(3) / 1000) as _) as u64) },
    "SSL_get1_session(J·NativeSsl;)J" => |t, a| Ok(b::SSL_get1_session(ssl(t, a)?) as u64),
    "SSL_set_session(J·NativeSsl;J)V" => |t, a| { let s = ssl(t, a)?; if a.j(3) != 0 && b::SSL_set_session(s, a.j(3) as usize as *mut _) == 0 { return Err(failed(t, "SSL_set_session")); } Ok(0) },

    // сохранённые сеансы
    "SSL_SESSION_cipher(J)Ljava/lang/String;" => |t, a| { let c = b::SSL_SESSION_get0_cipher(ptr(t, a, 0)?); suite(t, c) },
    "SSL_SESSION_free(J)V" => |t, a| { b::SSL_SESSION_free(ptr(t, a, 0)?); Ok(0) },
    "SSL_SESSION_up_ref(J)V" => |t, a| { b::SSL_SESSION_up_ref(ptr(t, a, 0)?); Ok(0) },
    "SSL_SESSION_get_time(J)J" => |t, a| Ok(b::SSL_SESSION_get_time(ptr(t, a, 0)?) as u64 * 1000),
    "SSL_SESSION_get_timeout(J)J" => |t, a| Ok(b::SSL_SESSION_get_timeout(ptr(t, a, 0)?) as u64 * 1000),
    "SSL_SESSION_get_version(J)Ljava/lang/String;" => |t, a| { let s = cstr(b::SSL_SESSION_get_version(ptr(t, a, 0)?)); Ok(t.string(&s)? as u64) },
    "SSL_SESSION_session_id(J)[B" => |t, a| { let mut n = 0; let p = b::SSL_SESSION_get_id(ptr(t, a, 0)?, &mut n); let v = if n == 0 { vec![] } else { std::slice::from_raw_parts(p, n as usize).to_vec() }; blob(t, &v) },
    "SSL_SESSION_should_be_single_use(J)Z" => |t, a| Ok(b::SSL_SESSION_should_be_single_use(ptr(t, a, 0)?) as u64),
    "i2d_SSL_SESSION(J)[B" => |t, a| { let (mut p, mut n) = (null_mut(), 0); if b::SSL_SESSION_to_bytes(ptr(t, a, 0)?, &mut p, &mut n) == 0 { return Err(failed(t, "i2d_SSL_SESSION")); } let v = std::slice::from_raw_parts(p, n).to_vec(); b::OPENSSL_free(p as *mut c_void); blob(t, &v) },
    "d2i_SSL_SESSION([B)J" => |t, a| { let v = bytes(t, a.r(0))?; let mut p = v.as_ptr(); let x = b::d2i_SSL_SESSION(null_mut(), &mut p, v.len() as _); if x.is_null() { b::ERR_clear_error(); return Err(ex(t, "Ljava/io/IOException;", "Error decoding session")); } some(t, x, "session") },

    // поверх сокета
    "SSL_do_handshake(J·NativeSsl;Ljava/io/FileDescriptor;·NativeCrypto$SSLHandshakeCallbacks;I)V" => |t, a| {
        let s = ssl(t, a)?;
        let (fd, cb, ms) = (handle(t, a.r(3))?, a.r(4), a.i(5));
        let x = app(s);
        x.fd = fd;
        let io = sock_bio(x);
        b::SSL_set_bio(s, io, io);
        let mut until = None;
        loop {
            let (r, code) = step(t, s, cb, || b::SSL_do_handshake(s));
            if t.exception != 0 { b::ERR_clear_error(); return Err(Exc); }
            match code { 0 if r == 1 => return Ok(0), READ | WRITE => wait(t, s, code, ms, &mut until, "SSL handshake timed out")?, 5 if app(s).errno == 0 && b::ERR_peek_error() == 0 => return Err(ex(t, HANDSHAKE, "connection closed")), c => return Err(broken(t, s, c, "SSL handshake aborted", HANDSHAKE)) }
        }
    },
    "SSL_read(J·NativeSsl;Ljava/io/FileDescriptor;·NativeCrypto$SSLHandshakeCallbacks;[BIII)I" => |t, a| {
        let s = ssl(t, a)?;
        handle(t, a.r(3))?;
        let (cb, v, ms) = (a.r(4), slice(t, a.r(5), a.i(6), a.i(7))?, a.i(8));
        if v.is_empty() { return Ok(0); }
        let mut until = None;
        loop {
            let (r, code) = step(t, s, cb, || b::SSL_read(s, v.as_mut_ptr() as *mut c_void, v.len() as c_int));
            if t.exception != 0 { b::ERR_clear_error(); return Err(Exc); }
            match code { 0 if r > 0 => return Ok(r as u64), READ | WRITE => wait(t, s, code, ms, &mut until, "Read timed out")?, ZERO => return Ok(u32::MAX as u64), 5 if app(s).errno == 0 && b::ERR_peek_error() == 0 => return Ok(u32::MAX as u64), c => return Err(broken(t, s, c, "Read error", PROTOCOL)) }
        }
    },
    "SSL_write(J·NativeSsl;Ljava/io/FileDescriptor;·NativeCrypto$SSLHandshakeCallbacks;[BIII)V" => |t, a| {
        let s = ssl(t, a)?;
        handle(t, a.r(3))?;
        let (cb, mut v, ms) = (a.r(4), &*slice(t, a.r(5), a.i(6), a.i(7))?, a.i(8));
        let mut until = None;
        while !v.is_empty() {
            let (r, code) = step(t, s, cb, || b::SSL_write(s, v.as_ptr() as *const c_void, v.len() as c_int));
            if t.exception != 0 { b::ERR_clear_error(); return Err(Exc); }
            match code { 0 if r > 0 => v = &v[r as usize..], READ | WRITE => wait(t, s, code, ms, &mut until, "Write timed out")?, c => return Err(broken(t, s, c, "Write error", PROTOCOL)) }
        }
        Ok(0)
    },
    "SSL_shutdown(J·NativeSsl;Ljava/io/FileDescriptor;·NativeCrypto$SSLHandshakeCallbacks;)V" => |t, a| { if a.j(0) == 0 { return Ok(0); } let s = ssl(t, a)?; step(t, s, a.r(4), || b::SSL_shutdown(s)); b::ERR_clear_error(); if t.exception != 0 { Err(Exc) } else { Ok(0) } },

    // SSLEngine: сеть у него своя, данные ходят через пару BIO
    "SSL_BIO_new(J·NativeSsl;)J" => |t, a| { let s = ssl(t, a)?; let (mut i, mut n) = (null_mut(), null_mut()); if b::BIO_new_bio_pair(&mut i, 0, &mut n, 0) != 1 { return Err(failed(t, "BIO_new_bio_pair failed")); } b::SSL_set_bio(s, i, i); Ok(n as u64) },
    "ENGINE_SSL_do_handshake(J·NativeSsl;·NativeCrypto$SSLHandshakeCallbacks;)I" => |t, a| {
        let s = ssl(t, a)?;
        let (r, code) = step(t, s, a.r(3), || b::SSL_do_handshake(s));
        if t.exception != 0 { b::ERR_clear_error(); return Err(Exc); }
        match code { 0 if r > 0 => Ok(0), READ | WRITE => Ok(code as u64), 5 if app(s).errno == 0 && b::ERR_peek_error() == 0 => Err(ex(t, HANDSHAKE, "Handshake failed: connection closed")), c => Err(broken(t, s, c, "SSL handshake aborted", HANDSHAKE)) }
    },
    "ENGINE_SSL_force_read(J·NativeSsl;·NativeCrypto$SSLHandshakeCallbacks;)V" => |t, a| { let s = ssl(t, a)?; let mut c = 0u8; let (_, code) = step(t, s, a.r(3), || b::SSL_peek(s, &mut c as *mut u8 as *mut c_void, 1)); if t.exception != 0 { return Err(Exc); } match code { 0 | READ | WRITE | ZERO => Ok(0), 5 if b::ERR_peek_error() == 0 => Ok(0), c => Err(broken(t, s, c, "Error reading", PROTOCOL)) } },
    "ENGINE_SSL_read_direct(J·NativeSsl;JI·NativeCrypto$SSLHandshakeCallbacks;)I" => |t, a| { let s = ssl(t, a)?; let r = step(t, s, a.r(6), || b::SSL_read(s, a.j(3) as usize as *mut c_void, a.i(5))); engine(t, s, r, "Read error") },
    "ENGINE_SSL_write_direct(J·NativeSsl;JI·NativeCrypto$SSLHandshakeCallbacks;)I" => |t, a| { let s = ssl(t, a)?; let r = step(t, s, a.r(6), || b::SSL_write(s, a.j(3) as usize as *const c_void, a.i(5))); engine(t, s, r, "Write error") },
    "ENGINE_SSL_read_BIO_direct(J·NativeSsl;JJI·NativeCrypto$SSLHandshakeCallbacks;)I" => |t, a| { let s = ssl(t, a)?; let (r, _) = step(t, s, a.r(8), || b::BIO_read(a.j(3) as usize as *mut _, a.j(5) as usize as *mut c_void, a.i(7))); Ok(r as u32 as u64) },
    "ENGINE_SSL_write_BIO_direct(J·NativeSsl;JJI·NativeCrypto$SSLHandshakeCallbacks;)I" => |t, a| { let s = ssl(t, a)?; let (r, _) = step(t, s, a.r(8), || b::BIO_write(a.j(3) as usize as *mut _, a.j(5) as usize as *const c_void, a.i(7))); Ok(r as u32 as u64) },
    "ENGINE_SSL_read_BIO_heap(J·NativeSsl;J[BII·NativeCrypto$SSLHandshakeCallbacks;)I" => |t, a| { let s = ssl(t, a)?; let v = slice(t, a.r(5), a.i(6), a.i(7))?; let (r, _) = step(t, s, a.r(8), || b::BIO_read(a.j(3) as usize as *mut _, v.as_mut_ptr() as *mut c_void, v.len() as c_int)); Ok(r as u32 as u64) },
    "ENGINE_SSL_write_BIO_heap(J·NativeSsl;J[BII·NativeCrypto$SSLHandshakeCallbacks;)I" => |t, a| { let s = ssl(t, a)?; let v = slice(t, a.r(5), a.i(6), a.i(7))?; let (r, _) = step(t, s, a.r(8), || b::BIO_write(a.j(3) as usize as *mut _, v.as_ptr() as *const c_void, v.len() as c_int)); Ok(r as u32 as u64) },
    "ENGINE_SSL_shutdown(J·NativeSsl;·NativeCrypto$SSLHandshakeCallbacks;)V" => |t, a| { if a.j(0) == 0 { return Ok(0); } let s = ssl(t, a)?; step(t, s, a.r(3), || b::SSL_shutdown(s)); b::ERR_clear_error(); if t.exception != 0 { Err(Exc) } else { Ok(0) } },
};
#[allow(dead_code)]
const _PKG: &str = PKG;
