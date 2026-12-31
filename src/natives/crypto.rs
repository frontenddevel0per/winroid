//! com.android.org.conscrypt.NativeCrypto: хеши, шифры, ключи, сертификаты — тонкая прослойка над BoringSSL. TLS — в `tls`.
use super::*;
use crate::{heap, jmethod, joff};
use boring_sys as b;
use std::{ffi::{c_int, c_void, CStr, CString}, ptr::{null, null_mut}};

/// `·` в именах — пакет conscrypt.
pub const PKG: &str = "Lcom/android/org/conscrypt/";
#[macro_export]
macro_rules! conscrypt {
    ($($s:literal => |$t:ident, $a:ident| $e:expr),* $(,)?) => { &[$(($s, { let n: Native = |$t, $a| unsafe { let _ = (&$t, &$a); $e }; n })),*] };
}
/// Таблица с полными именами.
pub fn full(v: &[(&str, Native)]) -> Vec<(&'static str, Native)> {
    v.iter().map(|(n, f)| (&*Box::leak(format!("{PKG}NativeCrypto;->{}", n.replace('·', PKG)).into_boxed_str()), *f)).collect()
}

// ---- ошибки ----

pub fn ex(t: &mut Thread, class: &str, msg: &str) -> Exc { t.throw(class, msg) }
/// Первая ошибка из очереди BoringSSL → исключение Java того же вида, что у conscrypt.
pub fn failed(t: &mut Thread, what: &str) -> Exc { failed_as(t, what, "Ljava/lang/RuntimeException;") }
pub fn failed_as(t: &mut Thread, what: &str, other: &str) -> Exc {
    unsafe {
        let e = b::ERR_get_error();
        b::ERR_clear_error();
        if e == 0 { return ex(t, other, what); }
        let (lib, reason) = ((e >> 24 & 0xff) as i32, cstr(b::ERR_reason_error_string(e)));
        let mut buf = [0i8; 256];
        b::ERR_error_string_n(e, buf.as_mut_ptr() as *mut _, buf.len());
        let msg = cstr(buf.as_ptr() as *const _);
        let lib_name = cstr(b::ERR_lib_error_string(e));
        let _ = lib;
        let class = match (lib_name.as_str(), reason.as_str()) {
            (_, "malloc failure") => "Ljava/lang/OutOfMemoryError;",
            (_, "BLOCK_TYPE_IS_NOT_01" | "BLOCK_TYPE_IS_NOT_02" | "PKCS_DECODING_ERROR" | "PADDING_CHECK_FAILED" | "OAEP_DECODING_ERROR") => "Ljavax/crypto/BadPaddingException;",
            (_, "BAD_SIGNATURE" | "INVALID_MESSAGE_LENGTH" | "WRONG_SIGNATURE_LENGTH") => "Ljava/security/SignatureException;",
            (_, "UNKNOWN_ALGORITHM_TYPE" | "UNSUPPORTED_ALGORITHM" | "UNKNOWN_DIGEST") => "Ljava/security/NoSuchAlgorithmException;",
            (_, "MODULUS_TOO_LARGE" | "NO_PUBLIC_EXPONENT" | "BAD_KEY_LENGTH" | "UNSUPPORTED_KEY_SIZE" | "MISSING_PARAMETERS" | "INVALID_KEY" | "KEY_SIZE_TOO_SMALL" | "BAD_E_VALUE" | "DATA_TOO_LARGE_FOR_KEY_SIZE") => "Ljava/security/InvalidKeyException;",
            (_, "WRONG_FINAL_BLOCK_LENGTH" | "DATA_NOT_MULTIPLE_OF_BLOCK_LENGTH") => "Ljavax/crypto/IllegalBlockSizeException;",
            ("Cipher functions" | "cipher", "BAD_DECRYPT") | (_, "BAD_DECRYPT") => "Ljavax/crypto/BadPaddingException;",
            ("public key routines", "DECODE_ERROR") => "Ljava/security/InvalidKeyException;",
            _ => other,
        };
        ex(t, class, &msg)
    }
}
pub unsafe fn cstr(p: *const std::ffi::c_char) -> String { if p.is_null() { String::new() } else { CStr::from_ptr(p).to_string_lossy().into_owned() } }
fn parsing(t: &mut Thread, what: &str) -> Exc { failed_as(t, what, "Lcom/android/org/conscrypt/OpenSSLX509CertificateFactory$ParsingException;") }

// ---- общее ----

/// Адрес из NativeRef.
fn at<T>(t: &mut Thread, o: Ref) -> R<*mut T> {
    if o == 0 { return Err(t.npe("ref == null")); }
    let p: i64 = heap::get(o, joff!(t, "Lcom/android/org/conscrypt/NativeRef;", "address", "J"));
    if p == 0 { return Err(t.npe("address == 0")); }
    Ok(p as usize as *mut T)
}
pub fn ptr<T>(t: &mut Thread, a: A, i: usize) -> R<*mut T> { let p = a.j(i); if p == 0 { return Err(t.npe("ref == 0")); } Ok(p as usize as *mut T) }
pub fn bytes(t: &mut Thread, r: Ref) -> R<&'static mut [u8]> { if r == 0 { Err(t.npe("array == null")) } else { Ok(array_mut::<u8>(r)) } }
fn opt(r: Ref) -> &'static [u8] { if r == 0 { &[] } else { array::<u8>(r) } }
fn part(t: &mut Thread, r: Ref, off: i32, len: i32) -> R<&'static mut [u8]> {
    let v = bytes(t, r)?;
    if off < 0 || len < 0 || off as usize + len as usize > v.len() { return Err(t.throw("Ljava/lang/ArrayIndexOutOfBoundsException;", &format!("length={}; regionStart={off}; regionLength={len}", v.len()))); }
    Ok(&mut v[off as usize..][..len as usize])
}
unsafe fn raw(a: A, i: usize, n: usize) -> &'static [u8] { let n = a.u(n); if n == 0 { &[] } else { std::slice::from_raw_parts(a.j(i) as usize as *const u8, n) } }
pub fn sure(t: &mut Thread, r: c_int, what: &str) -> R<u64> { if r > 0 { Ok(0) } else { Err(failed(t, what)) } }
pub fn some<T>(t: &mut Thread, p: *const T, what: &str) -> R<u64> { if p.is_null() { Err(failed(t, what)) } else { Ok(p as u64) } }
pub fn blob(t: &mut Thread, v: &[u8]) -> R<u64> { Ok(t.new_bytes(v)? as u64) }
/// Массив byte[][].
pub fn blobs(t: &mut Thread, v: &[Vec<u8>]) -> R<Ref> { let a = t.array_of("[B", v.len())?; for (i, x) in v.iter().enumerate() { let o = t.new_bytes(x)?; array_mut::<Ref>(a)[i] = o; } Ok(a) }
/// Собрать DER функцией, которая пишет в CBB.
unsafe fn build(t: &mut Thread, what: &str, f: impl FnOnce(*mut b::CBB) -> c_int) -> R<u64> {
    let mut c: b::CBB = std::mem::zeroed();
    let (mut p, mut n) = (null_mut(), 0);
    if b::CBB_init(&mut c, 64) == 0 || f(&mut c) == 0 || b::CBB_finish(&mut c, &mut p, &mut n) == 0 { b::CBB_cleanup(&mut c); return Err(failed(t, what)); }
    let v = std::slice::from_raw_parts(p, n).to_vec();
    b::OPENSSL_free(p as *mut c_void);
    blob(t, &v)
}
/// DER от функции i2d_….
unsafe fn der(f: impl Fn(*mut *mut u8) -> c_int) -> Option<Vec<u8>> {
    let n = f(null_mut());
    if n < 0 { return None; }
    let mut v = vec![0u8; n as usize];
    let mut p = v.as_mut_ptr();
    if f(&mut p) < 0 { return None; }
    Some(v)
}
unsafe fn der_out(t: &mut Thread, what: &str, f: impl Fn(*mut *mut u8) -> c_int) -> R<u64> { match der(f) { Some(v) => blob(t, &v), None => Err(failed(t, what)) } }
unsafe fn cbs(v: &[u8]) -> b::CBS { let mut c: b::CBS = std::mem::zeroed(); c.data = v.as_ptr(); c.len = v.len(); c }

/// BigInteger.toByteArray(): со знаковым байтом впереди.
unsafe fn from_bn(n: *const b::BIGNUM) -> Vec<u8> {
    let k = b::BN_num_bytes(n) as usize;
    let mut v = vec![0u8; k + 1];
    b::BN_bn2bin(n, v[1..].as_mut_ptr());
    if b::BN_is_negative(n) != 0 { let mut carry = true; for x in v.iter_mut().rev() { *x = !*x; if carry { let (y, c) = x.overflowing_add(1); *x = y; carry = c; } } }
    v
}
unsafe fn bn_out(t: &mut Thread, n: *const b::BIGNUM) -> R<Ref> { if n.is_null() { return Ok(0); } t.new_bytes(&from_bn(n)) }
struct Bn(*mut b::BIGNUM);
impl Bn { unsafe fn take(&mut self) -> *mut b::BIGNUM { std::mem::replace(&mut self.0, null_mut()) } }
impl Drop for Bn { fn drop(&mut self) { unsafe { b::BN_free(self.0) } } }
unsafe fn bn(v: &[u8]) -> Bn {
    if v.first().is_some_and(|x| x & 0x80 != 0) {
        let mut w: Vec<u8> = v.iter().map(|x| !x).collect();
        for x in w.iter_mut().rev() { let (y, c) = x.overflowing_add(1); *x = y; if !c { break; } }
        let n = b::BN_bin2bn(w.as_ptr(), w.len(), null_mut());
        b::BN_set_negative(n, 1);
        return Bn(n);
    }
    Bn(b::BN_bin2bn(v.as_ptr(), v.len(), null_mut()))
}
unsafe fn bn_opt(r: Ref) -> Bn { if r == 0 { Bn(null_mut()) } else { bn(array::<u8>(r)) } }
unsafe fn bns(t: &mut Thread, v: &[*const b::BIGNUM]) -> R<u64> { let a = t.array_of("[B", v.len())?; for (i, &n) in v.iter().enumerate() { let o = bn_out(t, n)?; array_mut::<Ref>(a)[i] = o; } Ok(a as u64) }

// ---- BIO над потоками Java ----

/// Сколько прочитал поток Java: число пришло из чужого кода, больше буфера быть не может.
fn given(t: &mut Thread, k: i32, room: i32) -> R<i32> { if k > room { Err(ex(t, "Ljava/io/IOException;", "read returned more than requested")) } else { Ok(k.max(0)) } }
unsafe extern "C" fn java_read(io: *mut b::BIO, out: *mut std::ffi::c_char, n: c_int) -> c_int {
    let t = current();
    let o = crate::gc::global_get(b::BIO_get_data(io) as usize as u32);
    if n <= 0 || t.exception != 0 { return 0; }
    let r = (|| -> R<c_int> {
        let a = t.array_of("B", n as usize)?;
        let m = class_of(o).find_method(sym(b"read"), sym(b"([B)I")).unwrap();
        let k = t.call_virtual(m, &[o, a])? as i32;
        let k = given(t, k, n)?;
        std::ptr::copy_nonoverlapping(array::<u8>(a).as_ptr(), out as *mut u8, k as usize);
        Ok(k)
    })();
    r.unwrap_or(-1)
}
unsafe extern "C" fn java_gets(io: *mut b::BIO, out: *mut std::ffi::c_char, n: c_int) -> c_int {
    let t = current();
    let o = crate::gc::global_get(b::BIO_get_data(io) as usize as u32);
    if n <= 0 || t.exception != 0 { return 0; }
    let r = (|| -> R<c_int> {
        let a = t.array_of("B", n as usize - 1)?;
        let m = class_of(o).find_method(sym(b"gets"), sym(b"([B)I")).unwrap();
        let k = t.call_virtual(m, &[o, a])? as i32;
        let k = given(t, k, n - 1)?;
        std::ptr::copy_nonoverlapping(array::<u8>(a).as_ptr(), out as *mut u8, k as usize);
        *out.add(k as usize) = 0;
        Ok(k)
    })();
    r.unwrap_or(-1)
}
unsafe extern "C" fn java_write(io: *mut b::BIO, src: *const std::ffi::c_char, n: c_int) -> c_int {
    let t = current();
    let o = crate::gc::global_get(b::BIO_get_data(io) as usize as u32);
    if n <= 0 || t.exception != 0 { return 0; }
    let r = (|| -> R<c_int> { let a = t.new_bytes(std::slice::from_raw_parts(src as *const u8, n as usize))?; let m = jmethod!(t, "Ljava/io/OutputStream;", "write", "([B)V"); t.call_virtual(m, &[o, a])?; Ok(n) })();
    r.unwrap_or(-1)
}
unsafe extern "C" fn java_ctrl(_: *mut b::BIO, cmd: c_int, _: std::ffi::c_long, _: *mut c_void) -> std::ffi::c_long { if cmd == b::BIO_CTRL_FLUSH as c_int { 1 } else { 0 } }
unsafe extern "C" fn java_new(io: *mut b::BIO) -> c_int { b::BIO_set_init(io, 1); 1 }
unsafe extern "C" fn java_free(io: *mut b::BIO) -> c_int { crate::gc::global_free(b::BIO_get_data(io) as usize as u32); 1 }
unsafe fn java_bio(o: Ref) -> *mut b::BIO {
    static M: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let m = *M.get_or_init(|| {
        let m = b::BIO_meth_new(100, c"java".as_ptr());
        b::BIO_meth_set_read(m, Some(java_read)); b::BIO_meth_set_write(m, Some(java_write)); b::BIO_meth_set_gets(m, Some(java_gets));
        b::BIO_meth_set_ctrl(m, Some(java_ctrl)); b::BIO_meth_set_create(m, Some(java_new)); b::BIO_meth_set_destroy(m, Some(java_free));
        m as usize
    });
    let io = b::BIO_new(m as *const b::BIO_METHOD);
    b::BIO_set_data(io, crate::gc::global(o) as usize as *mut c_void);
    io
}

/// Текст, который BoringSSL печатает в BIO.
unsafe fn printed(t: &mut Thread, f: impl FnOnce(*mut b::BIO) -> c_int) -> R<u64> {
    let io = b::BIO_new(b::BIO_s_mem());
    let ok = f(io);
    let (mut p, mut n) = (null(), 0usize);
    b::BIO_mem_contents(io, &mut p, &mut n);
    let s = if n == 0 { String::new() } else { String::from_utf8_lossy(std::slice::from_raw_parts(p, n)).into_owned() };
    b::BIO_free_all(io);
    if ok <= 0 { return Err(failed(t, "print")); }
    Ok(t.string(&s)? as u64)
}

// ---- ASN.1 и сертификаты ----

unsafe fn oid(o: *const b::ASN1_OBJECT) -> String { let mut v = [0i8; 128]; let n = b::OBJ_obj2txt(v.as_mut_ptr() as *mut _, 128, o, 1); if n <= 0 { String::new() } else { cstr(v.as_ptr() as *const _) } }
unsafe fn object(s: &str) -> *mut b::ASN1_OBJECT { let c = CString::new(s).unwrap_or_default(); b::OBJ_txt2obj(c.as_ptr(), 1) }
unsafe fn string_bytes(s: *const b::ASN1_STRING) -> Vec<u8> { if s.is_null() { return vec![]; } let n = b::ASN1_STRING_length(s) as usize; if n == 0 { vec![] } else { std::slice::from_raw_parts(b::ASN1_STRING_get0_data(s), n).to_vec() } }
/// BIT STRING → boolean[].
unsafe fn bits(t: &mut Thread, s: *const b::ASN1_BIT_STRING) -> R<u64> {
    if s.is_null() { return Ok(0); }
    let v = string_bytes(s as *const _);
    let mut unused = 0u8;
    if b::ASN1_BIT_STRING_num_bytes(s, &mut 0) == 0 { let d = der(|p| b::i2d_ASN1_BIT_STRING(s as *mut _, p)).unwrap_or_default(); if d.len() > 2 { unused = d[2] & 7; } }
    let n = v.len() * 8 - unused as usize;
    let a = t.array_of("Z", n)?;
    for i in 0..n { array_mut::<u8>(a)[i] = v[i / 8] >> (7 - i % 8) & 1; }
    Ok(a as u64)
}
unsafe fn alg(t: &mut Thread, a: *const b::X509_ALGOR, param: bool) -> R<u64> {
    let (mut o, mut kind, mut v) = (null(), 0, null());
    b::X509_ALGOR_get0(&mut o, &mut kind, &mut v, a);
    if !param { return Ok(t.string(&oid(o))? as u64); }
    if kind == b::V_ASN1_UNDEF as c_int { return Ok(0); }
    let x = b::ASN1_TYPE_new();
    b::ASN1_TYPE_set1(x, kind, v);
    let d = der(|p| b::i2d_ASN1_TYPE(x, p));
    b::ASN1_TYPE_free(x);
    match d { Some(v) => blob(t, &v), None => Err(failed(t, "algorithm")) }
}
type Exts = *const b::stack_st_X509_EXTENSION;
unsafe fn exts(x: Exts) -> Vec<*mut b::X509_EXTENSION> { if x.is_null() { return vec![]; } (0..b::X509v3_get_ext_count(x)).map(|i| b::X509v3_get_ext(x, i)).collect() }
unsafe fn ext_oids(t: &mut Thread, x: Exts, critical: i32) -> R<u64> {
    let v: Vec<String> = exts(x).into_iter().filter(|&e| b::X509_EXTENSION_get_critical(e) == critical).map(|e| oid(b::X509_EXTENSION_get_object(e))).collect();
    Ok(t.string_array(&v)? as u64)
}
unsafe fn ext_find(x: Exts, name: &str) -> *mut b::X509_EXTENSION { exts(x).into_iter().find(|&e| oid(b::X509_EXTENSION_get_object(e)) == name).unwrap_or(null_mut()) }
unsafe fn ext_value(t: &mut Thread, x: Exts, name: Ref) -> R<u64> {
    let e = ext_find(x, &text(name));
    if e.is_null() { return Ok(0); }
    let v = b::X509_EXTENSION_get_data(e);
    der_out(t, "extension", |p| b::i2d_ASN1_OCTET_STRING(v, p))
}
type Sk = *const b::OPENSSL_STACK;
pub unsafe fn sk<T>(s: Sk) -> Vec<*mut T> { if s.is_null() { return vec![]; } (0..b::OPENSSL_sk_num(s)).map(|i| b::OPENSSL_sk_value(s, i) as *mut T).collect() }
unsafe fn long_array(t: &mut Thread, v: &[i64]) -> R<u64> { let a = t.array_of("J", v.len())?; array_mut::<i64>(a).copy_from_slice(v); Ok(a as u64) }

/// Имена из расширения subjectAltName / issuerAltName: пары (вид, значение).
unsafe fn general_names(t: &mut Thread, x: *mut b::X509, which: i32) -> R<u64> {
    let nid = if which == 1 { b::NID_subject_alt_name } else { b::NID_issuer_alt_name };
    let s = b::X509_get_ext_d2i(x, nid as c_int, null_mut(), null_mut()) as *mut b::GENERAL_NAMES;
    if s.is_null() { b::ERR_clear_error(); return Ok(0); }
    let v: Vec<*mut b::GENERAL_NAME> = sk(s as Sk);
    let r = (|| -> R<u64> {
        let out = t.array_of("[Ljava/lang/Object;", v.len())?;
        let mut n = 0;
        for &g in &v {
            let kind = (*g).type_;
            let data = (*g).d;
            let val = match kind as i64 {
                1 | 2 | 6 => { let b = string_bytes(data.ia5 as *const _); if b.contains(&0) { continue; } t.string(&String::from_utf8_lossy(&b))? }
                4 => t.string(&name_text(data.directoryName))?,
                7 => { let b = string_bytes(data.ip as *const _); let ip = match b.len() { 4 => std::net::IpAddr::from(<[u8; 4]>::try_from(&b[..]).unwrap()), 16 => std::net::IpAddr::from(<[u8; 16]>::try_from(&b[..]).unwrap()), _ => continue }; t.string(&ip.to_string())? }
                8 => t.string(&oid(data.registeredID))?,
                _ => match der(|p| b::i2d_GENERAL_NAME(g, p)) { Some(d) => t.new_bytes(&d)?, None => continue },
            };
            let pair = t.array_of("Ljava/lang/Object;", 2)?;
            array_mut::<Ref>(pair)[1] = val;
            let k = reflect::boxed(t, b'I', kind as u64)?;
            array_mut::<Ref>(pair)[0] = k;
            array_mut::<Ref>(out)[n] = pair;
            n += 1;
        }
        if n == v.len() { return Ok(out as u64); }
        let short = t.array_of("[Ljava/lang/Object;", n)?;
        array_mut::<Ref>(short).copy_from_slice(&array::<Ref>(out)[..n]);
        Ok(short as u64)
    })();
    b::GENERAL_NAMES_free(s);
    r
}
unsafe fn name_text(n: *mut b::X509_NAME) -> String {
    let io = b::BIO_new(b::BIO_s_mem());
    b::X509_NAME_print_ex(io, n, 0, b::XN_FLAG_RFC2253 as _);
    let (mut p, mut k) = (null(), 0usize);
    b::BIO_mem_contents(io, &mut p, &mut k);
    let s = if k == 0 { String::new() } else { String::from_utf8_lossy(std::slice::from_raw_parts(p, k)).into_owned() };
    b::BIO_free_all(io);
    s
}
unsafe fn calendar(t: &mut Thread, s: *const b::ASN1_TIME, cal: Ref) -> R<u64> {
    let g = b::ASN1_TIME_to_generalizedtime(s, null_mut());
    if g.is_null() { return Err(failed_as(t, "ASN1_TIME", "Lcom/android/org/conscrypt/OpenSSLX509CertificateFactory$ParsingException;")); }
    let v = string_bytes(g as *const _);
    b::ASN1_GENERALIZEDTIME_free(g);
    if v.len() < 14 { return Err(t.npe("ASN1_TIME")); }
    let n = |a: usize, k: usize| v[a..a + k].iter().fold(0u32, |x, c| x * 10 + (c - b'0') as u32);
    let m = jmethod!(t, "Ljava/util/Calendar;", "set", "(IIIIII)V");
    t.call_virtual(m, &[cal, n(0, 4), n(4, 2) - 1, n(6, 2), n(8, 2), n(10, 2), n(12, 2)])?;
    Ok(0)
}
unsafe fn load_x509(t: &mut Thread, v: &[u8]) -> R<u64> { let mut p = v.as_ptr(); let x = b::d2i_X509(null_mut(), &mut p, v.len() as _); if x.is_null() { Err(parsing(t, "Error parsing certificate")) } else { Ok(x as u64) } }
unsafe fn verify(t: &mut Thread, r: c_int) -> R<u64> { if r == 1 { Ok(0) } else { Err(failed_as(t, "signature", "Ljava/security/cert/CertificateException;")) } }
/// Весь BIO в память: PKCS#7 разбирается целиком.
unsafe fn drain(io: *mut b::BIO) -> Vec<u8> { let mut v = vec![]; let mut buf = [0u8; 4096]; loop { let n = b::BIO_read(io, buf.as_mut_ptr() as *mut c_void, 4096); if n <= 0 { return v; } v.extend_from_slice(&buf[..n as usize]); } }
unsafe fn pkcs7(t: &mut Thread, a: A, pem: bool) -> R<u64> {
    let io: *mut b::BIO = ptr(t, a, 0)?;
    let st = b::OPENSSL_sk_new_null();
    let ok = match (pem, a.i(2)) {
        (true, 1) => b::PKCS7_get_PEM_certificates(st as *mut _, io),
        (true, _) => b::PKCS7_get_PEM_CRLs(st as *mut _, io),
        (false, which) => { let v = drain(io); let mut c = cbs(&v); if which == 1 { b::PKCS7_get_certificates(st as *mut _, &mut c) } else { b::PKCS7_get_CRLs(st as *mut _, &mut c) } }
    };
    if t.exception != 0 { return Err(Exc); }
    if ok == 0 { b::OPENSSL_sk_free(st); return Err(parsing(t, "PKCS7")); }
    let v: Vec<i64> = sk::<c_void>(st).into_iter().map(|p| p as i64).collect();
    b::OPENSSL_sk_free(st);
    long_array(t, &v)
}
fn alive<T>(t: &mut Thread, p: *mut T, what: &str) -> R<u64> { if t.exception != 0 { return Err(Exc); } if p.is_null() { return Err(parsing(t, what)); } Ok(p as u64) }

// ---- ключи ----

unsafe fn rsa(t: &mut Thread, k: *mut b::EVP_PKEY) -> R<*mut b::RSA> { let r = b::EVP_PKEY_get0_RSA(k); if r.is_null() { Err(failed(t, "RSA")) } else { Ok(r) } }
unsafe fn ec(t: &mut Thread, k: *mut b::EVP_PKEY) -> R<*mut b::EC_KEY> { let r = b::EVP_PKEY_get0_EC_KEY(k); if r.is_null() { Err(failed(t, "EC_KEY")) } else { Ok(r) } }
type RsaFn = unsafe extern "C" fn(usize, *const u8, *mut u8, *mut b::RSA, c_int) -> c_int;
unsafe fn rsa_op(t: &mut Thread, a: A, f: RsaFn, other: &str) -> R<u64> {
    let k = at(t, a.r(3))?;
    let r = rsa(t, k)?;
    let (from, to) = (part(t, a.r(1), 0, a.i(0))?, bytes(t, a.r(2))?);
    if to.len() < b::RSA_size(r) as usize { return Err(ex(t, "Ljavax/crypto/ShortBufferException;", "output too small")); }
    let n = f(from.len(), from.as_ptr(), to.as_mut_ptr(), r, a.i(4));
    if n < 0 { return Err(failed_as(t, "RSA", other)); }
    Ok(n as u64)
}
unsafe fn sign_init(t: &mut Thread, a: A, f: unsafe extern "C" fn(*mut b::EVP_MD_CTX, *mut *mut b::EVP_PKEY_CTX, *const b::EVP_MD, *mut b::ENGINE, *const b::EVP_PKEY) -> c_int) -> R<u64> {
    let (c, k) = (at(t, a.r(0))?, at(t, a.r(3))?);
    let mut p = null_mut();
    if f(c, &mut p, a.j(1) as usize as *const _, null_mut(), k) <= 0 { return Err(failed(t, "DigestInit")); }
    Ok(p as u64)
}
unsafe fn pkey_crypt(t: &mut Thread, a: A, f: unsafe extern "C" fn(*mut b::EVP_PKEY_CTX, *mut u8, *mut usize, *const u8, usize) -> c_int) -> R<u64> {
    let c = at(t, a.r(0))?;
    let (out, from) = (bytes(t, a.r(1))?, part(t, a.r(3), a.i(4), a.i(5))?);
    if a.u(2) > out.len() { return Err(ex(t, "Ljavax/crypto/ShortBufferException;", "outOffset")); }
    let out = &mut out[a.u(2)..];
    let mut n = out.len();
    if f(c, out.as_mut_ptr(), &mut n, from.as_ptr(), from.len()) <= 0 { return Err(failed_as(t, "EVP_PKEY", "Ljavax/crypto/BadPaddingException;")); }
    Ok(n as u64)
}
unsafe fn pkey_ctx(t: &mut Thread, a: A, f: unsafe extern "C" fn(*mut b::EVP_PKEY_CTX) -> c_int) -> R<u64> {
    let k = at(t, a.r(0))?;
    let c = b::EVP_PKEY_CTX_new(k, null_mut());
    if c.is_null() || f(c) <= 0 { b::EVP_PKEY_CTX_free(c); return Err(failed_as(t, "EVP_PKEY_CTX", "Ljava/security/InvalidKeyException;")); }
    Ok(c as u64)
}
unsafe fn aead(t: &mut Thread, a: A, seal: bool) -> R<u64> {
    let kind = a.j(0) as usize as *const b::EVP_AEAD;
    let (key, tag, out, at, nonce, from, ad) = (bytes(t, a.r(2))?, a.u(3), bytes(t, a.r(4))?, a.u(5), bytes(t, a.r(6))?, part(t, a.r(7), a.i(8), a.i(9))?, opt(a.r(10)));
    if at > out.len() { return Err(t.throw("Ljava/lang/ArrayIndexOutOfBoundsException;", "out")); }
    let c = b::EVP_AEAD_CTX_new(kind, key.as_ptr(), key.len(), tag);
    if c.is_null() { return Err(failed(t, "EVP_AEAD_CTX_init")); }
    let from = from.to_vec(); // вход и выход могут пересекаться
    let (dst, mut n) = (out[at..].as_mut_ptr(), 0usize);
    let f = if seal { b::EVP_AEAD_CTX_seal } else { b::EVP_AEAD_CTX_open };
    let r = f(c, dst, &mut n, out.len() - at, nonce.as_ptr(), nonce.len(), from.as_ptr(), from.len(), ad.as_ptr(), ad.len());
    b::EVP_AEAD_CTX_free(c);
    if r == 0 {
        let e = b::ERR_peek_error();
        let why = cstr(b::ERR_reason_error_string(e));
        if why == "BUFFER_TOO_SMALL" { b::ERR_clear_error(); return Err(ex(t, "Ljavax/crypto/ShortBufferException;", "output buffer too small")); }
        if why == "BAD_DECRYPT" { let mut m = [0i8; 256]; b::ERR_error_string_n(e, m.as_mut_ptr() as *mut _, 256); b::ERR_clear_error(); return Err(ex(t, "Ljavax/crypto/AEADBadTagException;", &cstr(m.as_ptr() as *const _))); }
        return Err(failed(t, "EVP_AEAD_CTX"));
    }
    Ok(n as u64)
}
fn cipher(n: &str) -> *const b::EVP_CIPHER {
    unsafe {
        match n.to_ascii_lowercase().as_str() {
            "aes-128-cbc" => b::EVP_aes_128_cbc(), "aes-192-cbc" => b::EVP_aes_192_cbc(), "aes-256-cbc" => b::EVP_aes_256_cbc(), "aes-128-ctr" => b::EVP_aes_128_ctr(), "aes-192-ctr" => b::EVP_aes_192_ctr(), "aes-256-ctr" => b::EVP_aes_256_ctr(),
            "aes-128-ecb" => b::EVP_aes_128_ecb(), "aes-192-ecb" => b::EVP_aes_192_ecb(), "aes-256-ecb" => b::EVP_aes_256_ecb(), "aes-128-gcm" => b::EVP_aes_128_gcm(), "aes-192-gcm" => b::EVP_aes_192_gcm(), "aes-256-gcm" => b::EVP_aes_256_gcm(),
            "des-cbc" => b::EVP_des_cbc(), "des-ecb" => b::EVP_des_ecb(), "des-ede3" | "des-ede3-ecb" => b::EVP_des_ede3(), "des-ede3-cbc" => b::EVP_des_ede3_cbc(), "des-ede-cbc" => b::EVP_des_ede_cbc(), "rc4" => b::EVP_rc4(),
            _ => null(),
        }
    }
}
unsafe fn cbs_at(t: &mut Thread, a: A) -> R<*mut b::CBS> { ptr(t, a, 0) }
fn io_ex(t: &mut Thread, m: &str) -> Exc { unsafe { b::ERR_clear_error(); } ex(t, "Ljava/io/IOException;", m) }
unsafe fn cbs_child(t: &mut Thread, a: A, tag: u32) -> R<u64> {
    let c = cbs_at(t, a)?;
    let n = Box::new(std::mem::zeroed::<b::CBS>());
    let n = Box::into_raw(n);
    let ok = if tag == 0 { let mut got = 0; b::CBS_get_any_asn1(c, n, &mut got) } else { b::CBS_get_asn1(c, n, tag) };
    if ok == 0 { drop(Box::from_raw(n)); return Err(io_ex(t, "Error reading ASN.1 encoding")); }
    Ok(n as u64)
}
unsafe fn cbb_child(t: &mut Thread, a: A, tag: u32) -> R<u64> {
    let c: *mut b::CBB = ptr(t, a, 0)?;
    let n = Box::into_raw(Box::new(std::mem::zeroed::<b::CBB>()));
    if b::CBB_add_asn1(c, n, tag) == 0 { drop(Box::from_raw(n)); return Err(io_ex(t, "Error writing ASN.1 encoding")); }
    Ok(n as u64)
}
fn wrote(t: &mut Thread, r: c_int) -> R<u64> { if r == 0 { Err(io_ex(t, "Error writing ASN.1 encoding")) } else { Ok(0) } }
const SEQUENCE: u32 = 0x2000_0010;
const CONSTRUCTED: u32 = 0x2000_0000;
const CONTEXT: u32 = 0x8000_0000;

pub static TABLE: &[(&str, Native)] = conscrypt! {
    "clinit()V" => |_t, _a| Ok(0),
    "getDirectBufferAddress(Ljava/nio/Buffer;)J" => |t, a| Ok(if a.r(0) == 0 { 0 } else { heap::get::<i64>(a.r(0), joff!(t, "Ljava/nio/Buffer;", "address", "J")) as u64 }),
    "RAND_bytes([B)V" => |t, a| { let v = bytes(t, a.r(0))?; b::RAND_bytes(v.as_mut_ptr(), v.len()); Ok(0) },

    // хеши
    "EVP_get_digestbyname(Ljava/lang/String;)J" => |t, a| { if a.r(0) == 0 { return Err(t.npe("algorithm == null")); } let n = CString::new(text(a.r(0))).unwrap_or_default(); let m = b::EVP_get_digestbyname(n.as_ptr()); if m.is_null() { return Err(ex(t, "Ljava/lang/RuntimeException;", "Hash algorithm not found")); } Ok(m as u64) },
    "EVP_MD_size(J)I" => |t, a| Ok(b::EVP_MD_size(ptr(t, a, 0)?) as u64),
    "EVP_MD_CTX_create()J" => |_t, _a| Ok(b::EVP_MD_CTX_new() as u64),
    "EVP_MD_CTX_cleanup(·NativeRef$EVP_MD_CTX;)V" => |t, a| { b::EVP_MD_CTX_cleanup(at(t, a.r(0))?); Ok(0) },
    "EVP_MD_CTX_destroy(J)V" => |_t, a| { b::EVP_MD_CTX_free(a.j(0) as usize as *mut _); Ok(0) },
    "EVP_MD_CTX_copy_ex(·NativeRef$EVP_MD_CTX;·NativeRef$EVP_MD_CTX;)I" => |t, a| { let (x, y) = (at(t, a.r(0))?, at::<b::EVP_MD_CTX>(t, a.r(1))?); let r = b::EVP_MD_CTX_copy_ex(x, y); if r == 0 { return Err(failed(t, "EVP_MD_CTX_copy_ex")); } Ok(1) },
    "EVP_DigestInit_ex(·NativeRef$EVP_MD_CTX;J)I" => |t, a| { let c = at(t, a.r(0))?; let r = b::EVP_DigestInit_ex(c, ptr(t, a, 1)?, null_mut()); if r == 0 { return Err(failed(t, "EVP_DigestInit_ex")); } Ok(1) },
    "EVP_DigestUpdate(·NativeRef$EVP_MD_CTX;[BII)V" => |t, a| { let c = at(t, a.r(0))?; let v = part(t, a.r(1), a.i(2), a.i(3))?; let r = b::EVP_DigestUpdate(c, v.as_ptr() as *const _, v.len()); sure(t, r, "EVP_DigestUpdate") },
    "EVP_DigestUpdateDirect(·NativeRef$EVP_MD_CTX;JI)V" => |t, a| { let c = at(t, a.r(0))?; let v = raw(a, 1, 3); let r = b::EVP_DigestUpdate(c, v.as_ptr() as *const _, v.len()); sure(t, r, "EVP_DigestUpdate") },
    "EVP_DigestFinal_ex(·NativeRef$EVP_MD_CTX;[BI)I" => |t, a| { let c = at(t, a.r(0))?; let mut v = [0u8; 64]; let mut n = 0; if b::EVP_DigestFinal_ex(c, v.as_mut_ptr(), &mut n) == 0 { return Err(failed(t, "EVP_DigestFinal_ex")); } part(t, a.r(1), a.i(2), n as i32)?.copy_from_slice(&v[..n as usize]); Ok(n as u64) },
    "EVP_DigestSignInit(·NativeRef$EVP_MD_CTX;J·NativeRef$EVP_PKEY;)J" => |t, a| sign_init(t, a, b::EVP_DigestSignInit),
    "EVP_DigestVerifyInit(·NativeRef$EVP_MD_CTX;J·NativeRef$EVP_PKEY;)J" => |t, a| sign_init(t, a, b::EVP_DigestVerifyInit),
    "EVP_DigestSignUpdate(·NativeRef$EVP_MD_CTX;[BII)V" => |t, a| { let c = at(t, a.r(0))?; let v = part(t, a.r(1), a.i(2), a.i(3))?; let r = b::EVP_DigestSignUpdate(c, v.as_ptr() as *const _, v.len()); sure(t, r, "EVP_DigestSignUpdate") },
    "EVP_DigestSignUpdateDirect(·NativeRef$EVP_MD_CTX;JI)V" => |t, a| { let c = at(t, a.r(0))?; let v = raw(a, 1, 3); let r = b::EVP_DigestSignUpdate(c, v.as_ptr() as *const _, v.len()); sure(t, r, "EVP_DigestSignUpdate") },
    "EVP_DigestVerifyUpdate(·NativeRef$EVP_MD_CTX;[BII)V" => |t, a| { let c = at(t, a.r(0))?; let v = part(t, a.r(1), a.i(2), a.i(3))?; let r = b::EVP_DigestVerifyUpdate(c, v.as_ptr() as *const _, v.len()); sure(t, r, "EVP_DigestVerifyUpdate") },
    "EVP_DigestVerifyUpdateDirect(·NativeRef$EVP_MD_CTX;JI)V" => |t, a| { let c = at(t, a.r(0))?; let v = raw(a, 1, 3); let r = b::EVP_DigestVerifyUpdate(c, v.as_ptr() as *const _, v.len()); sure(t, r, "EVP_DigestVerifyUpdate") },
    "EVP_DigestSignFinal(·NativeRef$EVP_MD_CTX;)[B" => |t, a| { let c = at(t, a.r(0))?; let mut n = 0; if b::EVP_DigestSignFinal(c, null_mut(), &mut n) != 1 { return Err(failed(t, "EVP_DigestSignFinal")); } let mut v = vec![0u8; n]; if b::EVP_DigestSignFinal(c, v.as_mut_ptr(), &mut n) != 1 { return Err(failed(t, "EVP_DigestSignFinal")); } blob(t, &v[..n]) },
    "EVP_DigestVerifyFinal(·NativeRef$EVP_MD_CTX;[BII)Z" => |t, a| { let c = at(t, a.r(0))?; let v = part(t, a.r(1), a.i(2), a.i(3))?; let r = b::EVP_DigestVerifyFinal(c, v.as_ptr(), v.len()); b::ERR_clear_error(); Ok((r == 1) as u64) },
    "HMAC_CTX_new()J" => |_t, _a| Ok(b::HMAC_CTX_new() as u64),
    "HMAC_CTX_free(J)V" => |_t, a| { b::HMAC_CTX_free(a.j(0) as usize as *mut _); Ok(0) },
    "HMAC_Init_ex(·NativeRef$HMAC_CTX;[BJ)V" => |t, a| { let c = at(t, a.r(0))?; let k = bytes(t, a.r(1))?; let r = b::HMAC_Init_ex(c, k.as_ptr() as *const _, k.len(), a.j(2) as usize as *const _, null_mut()); sure(t, r, "HMAC_Init_ex") },
    "HMAC_Update(·NativeRef$HMAC_CTX;[BII)V" => |t, a| { let c = at(t, a.r(0))?; let v = part(t, a.r(1), a.i(2), a.i(3))?; let r = b::HMAC_Update(c, v.as_ptr(), v.len()); sure(t, r, "HMAC_Update") },
    "HMAC_UpdateDirect(·NativeRef$HMAC_CTX;JI)V" => |t, a| { let c = at(t, a.r(0))?; let v = raw(a, 1, 3); let r = b::HMAC_Update(c, v.as_ptr(), v.len()); sure(t, r, "HMAC_Update") },
    "HMAC_Final(·NativeRef$HMAC_CTX;)[B" => |t, a| { let c = at(t, a.r(0))?; let mut v = [0u8; 64]; let mut n = 0; if b::HMAC_Final(c, v.as_mut_ptr(), &mut n) == 0 { return Err(failed(t, "HMAC_Final")); } blob(t, &v[..n as usize]) },

    // шифры
    "EVP_get_cipherbyname(Ljava/lang/String;)J" => |t, a| { if a.r(0) == 0 { return Err(t.npe("algorithm == null")); } Ok(cipher(&text(a.r(0))) as u64) },
    "EVP_CIPHER_iv_length(J)I" => |t, a| Ok(b::EVP_CIPHER_iv_length(ptr(t, a, 0)?) as u64),
    "EVP_CIPHER_CTX_new()J" => |_t, _a| Ok(b::EVP_CIPHER_CTX_new() as u64),
    "EVP_CIPHER_CTX_free(J)V" => |_t, a| { b::EVP_CIPHER_CTX_free(a.j(0) as usize as *mut _); Ok(0) },
    "EVP_CIPHER_CTX_block_size(·NativeRef$EVP_CIPHER_CTX;)I" => |t, a| Ok(b::EVP_CIPHER_CTX_block_size(at(t, a.r(0))?) as u64),
    "EVP_CIPHER_CTX_set_key_length(·NativeRef$EVP_CIPHER_CTX;I)V" => |t, a| { let r = b::EVP_CIPHER_CTX_set_key_length(at(t, a.r(0))?, a.r(1) as _); sure(t, r, "key length") },
    "EVP_CIPHER_CTX_set_padding(·NativeRef$EVP_CIPHER_CTX;Z)V" => |t, a| { b::EVP_CIPHER_CTX_set_padding(at(t, a.r(0))?, a.b(1) as c_int); Ok(0) },
    "get_EVP_CIPHER_CTX_buf_len(·NativeRef$EVP_CIPHER_CTX;)I" => |t, a| { let c: *mut b::EVP_CIPHER_CTX = at(t, a.r(0))?; Ok((*c).buf_len as u32 as u64) },
    "get_EVP_CIPHER_CTX_final_used(·NativeRef$EVP_CIPHER_CTX;)Z" => |t, a| { let c: *mut b::EVP_CIPHER_CTX = at(t, a.r(0))?; Ok(((*c).final_used != 0) as u64) },
    "EVP_CipherInit_ex(·NativeRef$EVP_CIPHER_CTX;J[B[BZ)V" => |t, a| {
        let c = at(t, a.r(0))?;
        let p = |r: Ref| if r == 0 { null() } else { array::<u8>(r).as_ptr() };
        let r = b::EVP_CipherInit_ex(c, a.j(1) as usize as *const _, null_mut(), p(a.r(3)), p(a.r(4)), a.b(5) as c_int);
        sure(t, r, "EVP_CipherInit_ex")
    },
    "EVP_CipherUpdate(·NativeRef$EVP_CIPHER_CTX;[BI[BII)I" => |t, a| {
        let c = at(t, a.r(0))?;
        let from = part(t, a.r(3), a.i(4), a.i(5))?.to_vec();
        let out = bytes(t, a.r(1))?;
        let at = a.u(2);
        let block = b::EVP_CIPHER_CTX_block_size(c) as usize;
        // EVP_CipherUpdate пишет не больше вход + блок - 1
        if at > out.len() || (block > 1 && out.len() - at < from.len() / block * block) || (block <= 1 && out.len() - at < from.len()) { return Err(ex(t, "Ljavax/crypto/ShortBufferException;", "output buffer too small")); }
        let mut whole = vec![0u8; from.len() + block];
        let mut n = 0;
        if b::EVP_CipherUpdate(c, whole.as_mut_ptr(), &mut n, from.as_ptr(), from.len() as c_int) == 0 { return Err(failed(t, "EVP_CipherUpdate")); }
        let Some(to) = out.get_mut(at..at + n as usize) else { return Err(ex(t, "Ljavax/crypto/ShortBufferException;", "output buffer too small")) };
        to.copy_from_slice(&whole[..n as usize]);
        Ok(n as u64)
    },
    "EVP_CipherFinal_ex(·NativeRef$EVP_CIPHER_CTX;[BI)I" => |t, a| { let c = at(t, a.r(0))?; let mut n = 0; let mut v = [0u8; 64]; if b::EVP_CipherFinal_ex(c, v.as_mut_ptr(), &mut n) == 0 { return Err(failed(t, "EVP_CipherFinal_ex")); } if n > 0 { part(t, a.r(1), a.i(2), n)?.copy_from_slice(&v[..n as usize]); } Ok(n as u64) },
    "EVP_aead_aes_128_gcm()J" => |_t, _a| Ok(b::EVP_aead_aes_128_gcm() as u64),
    "EVP_aead_aes_256_gcm()J" => |_t, _a| Ok(b::EVP_aead_aes_256_gcm() as u64),
    "EVP_aead_chacha20_poly1305()J" => |_t, _a| Ok(b::EVP_aead_chacha20_poly1305() as u64),
    "EVP_aead_aes_128_gcm_siv()J" => |_t, _a| Ok(b::EVP_aead_aes_128_gcm_siv() as u64),
    "EVP_aead_aes_256_gcm_siv()J" => |_t, _a| Ok(b::EVP_aead_aes_256_gcm_siv() as u64),
    "EVP_AEAD_max_overhead(J)I" => |t, a| Ok(b::EVP_AEAD_max_overhead(ptr(t, a, 0)?) as u64),
    "EVP_AEAD_nonce_length(J)I" => |t, a| Ok(b::EVP_AEAD_nonce_length(ptr(t, a, 0)?) as u64),
    "EVP_AEAD_CTX_seal(J[BI[BI[B[BII[B)I" => |t, a| aead(t, a, true),
    "EVP_AEAD_CTX_open(J[BI[BI[B[BII[B)I" => |t, a| aead(t, a, false),
    "EVP_has_aes_hardware()I" => |_t, _a| Ok(b::EVP_has_aes_hardware() as u64),
    "chacha20_encrypt_decrypt([BI[BII[B[BI)V" => |t, a| {
        let from = part(t, a.r(0), a.i(1), a.i(4))?.to_vec();
        let (key, nonce) = (bytes(t, a.r(5))?, bytes(t, a.r(6))?);
        let to = part(t, a.r(2), a.i(3), a.i(4))?;
        if key.len() < 32 || nonce.len() < 12 { return Err(ex(t, "Ljava/lang/IllegalArgumentException;", "chacha20")); }
        b::CRYPTO_chacha_20(to.as_mut_ptr(), from.as_ptr(), from.len(), key.as_ptr(), nonce.as_ptr(), a.r(7));
        Ok(0)
    },

    // ключи
    "EVP_PKEY_free(J)V" => |_t, a| { b::EVP_PKEY_free(a.j(0) as usize as *mut _); Ok(0) },
    "EVP_PKEY_type(·NativeRef$EVP_PKEY;)I" => |t, a| Ok(b::EVP_PKEY_id(at(t, a.r(0))?) as u64),
    "EVP_PKEY_cmp(·NativeRef$EVP_PKEY;·NativeRef$EVP_PKEY;)I" => |t, a| { let (x, y) = (at::<b::EVP_PKEY>(t, a.r(0))?, at::<b::EVP_PKEY>(t, a.r(1))?); Ok(b::EVP_PKEY_cmp(x, y) as u32 as u64) },
    "EVP_PKEY_print_public(·NativeRef$EVP_PKEY;)Ljava/lang/String;" => |t, a| { let k = at::<b::EVP_PKEY>(t, a.r(0))?; printed(t, |io| b::EVP_PKEY_print_public(io, k, 0, null_mut())) },
    "EVP_PKEY_print_params(·NativeRef$EVP_PKEY;)Ljava/lang/String;" => |t, a| { let k = at::<b::EVP_PKEY>(t, a.r(0))?; printed(t, |io| b::EVP_PKEY_print_params(io, k, 0, null_mut())) },
    "EVP_marshal_private_key(·NativeRef$EVP_PKEY;)[B" => |t, a| { let k = at::<b::EVP_PKEY>(t, a.r(0))?; build(t, "EVP_marshal_private_key", |c| b::EVP_marshal_private_key(c, k)) },
    "EVP_marshal_public_key(·NativeRef$EVP_PKEY;)[B" => |t, a| { let k = at::<b::EVP_PKEY>(t, a.r(0))?; build(t, "EVP_marshal_public_key", |c| b::EVP_marshal_public_key(c, k)) },
    "EVP_parse_private_key([B)J" => |t, a| { let mut c = cbs(bytes(t, a.r(0))?); let k = b::EVP_parse_private_key(&mut c); if k.is_null() || c.len != 0 { b::EVP_PKEY_free(k); return Err(parsing(t, "Error parsing private key")); } Ok(k as u64) },
    "EVP_parse_public_key([B)J" => |t, a| { let mut c = cbs(bytes(t, a.r(0))?); let k = b::EVP_parse_public_key(&mut c); if k.is_null() || c.len != 0 { b::EVP_PKEY_free(k); return Err(parsing(t, "Error parsing public key")); } Ok(k as u64) },
    "PEM_read_bio_PUBKEY(J)J" => |t, a| { let k = b::PEM_read_bio_PUBKEY(ptr(t, a, 0)?, null_mut(), None, null_mut()); alive(t, k, "PUBKEY") },
    "PEM_read_bio_PrivateKey(J)J" => |t, a| { let k = b::PEM_read_bio_PrivateKey(ptr(t, a, 0)?, null_mut(), None, null_mut()); alive(t, k, "PrivateKey") },
    "getRSAPrivateKeyWrapper(Ljava/security/PrivateKey;[B)J" => |t, _a| Err(ex(t, "Ljava/lang/UnsupportedOperationException;", "RSA key wrapper")),
    "getECPrivateKeyWrapper(Ljava/security/PrivateKey;·NativeRef$EC_GROUP;)J" => |t, _a| Err(ex(t, "Ljava/lang/UnsupportedOperationException;", "EC key wrapper")),
    "EVP_PKEY_new_RSA([B[B[B[B[B[B[B[B)J" => |t, a| {
        // n, e, d, p, q, dmp1, dmq1, iqmp
        if a.r(0) == 0 || (a.r(1) == 0 && a.r(2) == 0) { return Err(ex(t, "Ljava/lang/RuntimeException;", "RSA key: modulus and exponent required")); }
        let mut v: Vec<Bn> = (0..8).map(|i| bn_opt(a.r(i))).collect();
        let r = b::RSA_new();
        let n = [v[0].take(), v[1].take(), v[2].take()];
        if b::RSA_set0_key(r, n[0], n[1], n[2]) == 0 { b::RSA_free(r); return Err(failed(t, "RSA_set0_key")); }
        if a.r(3) != 0 && a.r(4) != 0 { let n = [v[3].take(), v[4].take()]; b::RSA_set0_factors(r, n[0], n[1]); }
        if a.r(5) != 0 && a.r(6) != 0 && a.r(7) != 0 { let n = [v[5].take(), v[6].take(), v[7].take()]; b::RSA_set0_crt_params(r, n[0], n[1], n[2]); }
        if a.r(2) != 0 && b::RSA_check_key(r) == 0 && a.r(3) != 0 { b::RSA_free(r); return Err(failed(t, "RSA_check_key")); }
        b::ERR_clear_error();
        let k = b::EVP_PKEY_new();
        b::EVP_PKEY_assign_RSA(k, r);
        Ok(k as u64)
    },
    "RSA_generate_key_ex(I[B)J" => |t, a| {
        let e = bn(bytes(t, a.r(1))?);
        let r = b::RSA_new();
        let (r2, e2, n) = (r as usize, e.0 as usize, a.i(0));
        // секунды работы: остальные потоки не должны ждать сборку мусора из-за неё
        let ok = t.safe(|| b::RSA_generate_key_ex(r2 as *mut _, n, e2 as *const _, null_mut()));
        if ok == 0 { b::RSA_free(r); return Err(failed(t, "RSA_generate_key_ex")); }
        let k = b::EVP_PKEY_new();
        b::EVP_PKEY_assign_RSA(k, r);
        Ok(k as u64)
    },
    "RSA_size(·NativeRef$EVP_PKEY;)I" => |t, a| { let k = at(t, a.r(0))?; Ok(b::RSA_size(rsa(t, k)?) as u64) },
    "RSA_private_encrypt(I[B[B·NativeRef$EVP_PKEY;I)I" => |t, a| rsa_op(t, a, b::RSA_private_encrypt, "Ljava/lang/RuntimeException;"),
    "RSA_public_decrypt(I[B[B·NativeRef$EVP_PKEY;I)I" => |t, a| rsa_op(t, a, b::RSA_public_decrypt, "Ljava/lang/RuntimeException;"),
    "RSA_public_encrypt(I[B[B·NativeRef$EVP_PKEY;I)I" => |t, a| rsa_op(t, a, b::RSA_public_encrypt, "Ljava/lang/RuntimeException;"),
    "RSA_private_decrypt(I[B[B·NativeRef$EVP_PKEY;I)I" => |t, a| rsa_op(t, a, b::RSA_private_decrypt, "Ljava/lang/RuntimeException;"),
    "get_RSA_public_params(·NativeRef$EVP_PKEY;)[[B" => |t, a| { let k = at(t, a.r(0))?; let r = rsa(t, k)?; let (mut n, mut e) = (null(), null()); b::RSA_get0_key(r, &mut n, &mut e, null_mut()); bns(t, &[n, e]) },
    "get_RSA_private_params(·NativeRef$EVP_PKEY;)[[B" => |t, a| {
        let k = at(t, a.r(0))?;
        let r = rsa(t, k)?;
        let mut v = [null(); 8];
        let p = v.as_mut_ptr();
        b::RSA_get0_key(r, p, p.add(1), p.add(2));
        b::RSA_get0_factors(r, p.add(3), p.add(4));
        b::RSA_get0_crt_params(r, p.add(5), p.add(6), p.add(7));
        bns(t, &v)
    },
    "EVP_PKEY_encrypt_init(·NativeRef$EVP_PKEY;)J" => |t, a| pkey_ctx(t, a, b::EVP_PKEY_encrypt_init),
    "EVP_PKEY_decrypt_init(·NativeRef$EVP_PKEY;)J" => |t, a| pkey_ctx(t, a, b::EVP_PKEY_decrypt_init),
    "EVP_PKEY_encrypt(·NativeRef$EVP_PKEY_CTX;[BI[BII)I" => |t, a| pkey_crypt(t, a, b::EVP_PKEY_encrypt),
    "EVP_PKEY_decrypt(·NativeRef$EVP_PKEY_CTX;[BI[BII)I" => |t, a| pkey_crypt(t, a, b::EVP_PKEY_decrypt),
    "EVP_PKEY_CTX_free(J)V" => |_t, a| { b::EVP_PKEY_CTX_free(a.j(0) as usize as *mut _); Ok(0) },
    "EVP_PKEY_CTX_set_rsa_padding(JI)V" => |t, a| { let r = b::EVP_PKEY_CTX_set_rsa_padding(ptr(t, a, 0)?, a.i(2)); if r <= 0 { return Err(failed_as(t, "padding", "Ljava/security/InvalidAlgorithmParameterException;")); } Ok(0) },
    "EVP_PKEY_CTX_set_rsa_pss_saltlen(JI)V" => |t, a| { let r = b::EVP_PKEY_CTX_set_rsa_pss_saltlen(ptr(t, a, 0)?, a.i(2)); if r <= 0 { return Err(failed_as(t, "saltlen", "Ljava/security/InvalidAlgorithmParameterException;")); } Ok(0) },
    "EVP_PKEY_CTX_set_rsa_mgf1_md(JJ)V" => |t, a| { let r = b::EVP_PKEY_CTX_set_rsa_mgf1_md(ptr(t, a, 0)?, ptr(t, a, 2)?); if r <= 0 { return Err(failed_as(t, "mgf1", "Ljava/security/InvalidAlgorithmParameterException;")); } Ok(0) },
    "EVP_PKEY_CTX_set_rsa_oaep_md(JJ)V" => |t, a| { let r = b::EVP_PKEY_CTX_set_rsa_oaep_md(ptr(t, a, 0)?, ptr(t, a, 2)?); if r <= 0 { return Err(failed_as(t, "oaep", "Ljava/security/InvalidAlgorithmParameterException;")); } Ok(0) },
    "EVP_PKEY_CTX_set_rsa_oaep_label(J[B)V" => |t, a| { let v = bytes(t, a.r(2))?; let p = b::OPENSSL_malloc(v.len()) as *mut u8; std::ptr::copy_nonoverlapping(v.as_ptr(), p, v.len()); let r = b::EVP_PKEY_CTX_set0_rsa_oaep_label(ptr(t, a, 0)?, p, v.len()); sure(t, r, "oaep label") },

    // эллиптические кривые
    "EC_GROUP_new_by_curve_name(Ljava/lang/String;)J" => |t, a| {
        if a.r(0) == 0 { return Err(t.npe("curveName == null")); }
        let nid = match text(a.r(0)).as_str() { "secp224r1" | "P-224" => b::NID_secp224r1, "prime256v1" | "secp256r1" | "P-256" => b::NID_X9_62_prime256v1, "secp384r1" | "P-384" => b::NID_secp384r1, "secp521r1" | "P-521" => b::NID_secp521r1, _ => 0 };
        if nid == 0 { return Ok(0); }
        Ok(b::EC_GROUP_new_by_curve_name(nid as c_int) as u64)
    },
    "EC_GROUP_new_arbitrary([B[B[B[B[B[BI)J" => |t, a| {
        // p, a, b, x, y, order, cofactor
        let v: Vec<Bn> = (0..6).map(|i| bn_opt(a.r(i))).collect();
        let c = Bn(b::BN_new());
        b::BN_set_word(c.0, a.r(6) as _);
        let g = b::EC_GROUP_new_curve_GFp(v[0].0, v[1].0, v[2].0, null_mut());
        if g.is_null() { return Err(failed(t, "EC_GROUP_new_curve_GFp")); }
        let p = b::EC_POINT_new(g);
        let ok = b::EC_POINT_set_affine_coordinates_GFp(g, p, v[3].0, v[4].0, null_mut()) != 0 && b::EC_GROUP_set_generator(g, p, v[5].0, c.0) != 0;
        b::EC_POINT_free(p);
        if !ok { b::EC_GROUP_free(g); return Err(failed(t, "EC_GROUP_set_generator")); }
        Ok(g as u64)
    },
    "EC_GROUP_clear_free(J)V" => |_t, a| { b::EC_GROUP_free(a.j(0) as usize as *mut _); Ok(0) },
    "EC_GROUP_get_curve_name(·NativeRef$EC_GROUP;)Ljava/lang/String;" => |t, a| { let n = b::EC_GROUP_get_curve_name(at(t, a.r(0))?); if n == 0 { return Ok(0); } let s = cstr(b::OBJ_nid2sn(n)); Ok(t.string(&s)? as u64) },
    "EC_GROUP_get_curve(·NativeRef$EC_GROUP;)[[B" => |t, a| { let g = at(t, a.r(0))?; let v: Vec<Bn> = (0..3).map(|_| Bn(b::BN_new())).collect(); if b::EC_GROUP_get_curve_GFp(g, v[0].0, v[1].0, v[2].0, null_mut()) == 0 { return Err(failed(t, "EC_GROUP_get_curve")); } bns(t, &[v[0].0, v[1].0, v[2].0]) },
    "EC_GROUP_get_order(·NativeRef$EC_GROUP;)[B" => |t, a| { let n = b::EC_GROUP_get0_order(at(t, a.r(0))?); Ok(bn_out(t, n)? as u64) },
    "EC_GROUP_get_degree(·NativeRef$EC_GROUP;)I" => |t, a| Ok(b::EC_GROUP_get_degree(at(t, a.r(0))?) as u64),
    "EC_GROUP_get_cofactor(·NativeRef$EC_GROUP;)[B" => |t, a| { let g = at(t, a.r(0))?; let n = Bn(b::BN_new()); if b::EC_GROUP_get_cofactor(g, n.0, null_mut()) == 0 { return Err(failed(t, "cofactor")); } Ok(bn_out(t, n.0)? as u64) },
    "EC_GROUP_get_generator(·NativeRef$EC_GROUP;)J" => |t, a| { let g = at(t, a.r(0))?; Ok(b::EC_POINT_dup(b::EC_GROUP_get0_generator(g), g) as u64) },
    "EC_POINT_new(·NativeRef$EC_GROUP;)J" => |t, a| Ok(b::EC_POINT_new(at(t, a.r(0))?) as u64),
    "EC_POINT_clear_free(J)V" => |_t, a| { b::EC_POINT_free(a.j(0) as usize as *mut _); Ok(0) },
    "EC_POINT_set_affine_coordinates(·NativeRef$EC_GROUP;·NativeRef$EC_POINT;[B[B)V" => |t, a| { let (g, p) = (at::<b::EC_GROUP>(t, a.r(0))?, at(t, a.r(1))?); let (x, y) = (bn(bytes(t, a.r(2))?), bn(bytes(t, a.r(3))?)); let r = b::EC_POINT_set_affine_coordinates_GFp(g, p, x.0, y.0, null_mut()); sure(t, r, "EC_POINT_set_affine_coordinates") },
    "EC_POINT_get_affine_coordinates(·NativeRef$EC_GROUP;·NativeRef$EC_POINT;)[[B" => |t, a| { let (g, p) = (at::<b::EC_GROUP>(t, a.r(0))?, at::<b::EC_POINT>(t, a.r(1))?); let (x, y) = (Bn(b::BN_new()), Bn(b::BN_new())); if b::EC_POINT_get_affine_coordinates_GFp(g, p, x.0, y.0, null_mut()) == 0 { return Err(failed(t, "EC_POINT_get_affine_coordinates")); } bns(t, &[x.0, y.0]) },
    "EC_KEY_generate_key(·NativeRef$EC_GROUP;)J" => |t, a| {
        let g = at::<b::EC_GROUP>(t, a.r(0))?;
        let e = b::EC_KEY_new();
        if b::EC_KEY_set_group(e, g) == 0 || b::EC_KEY_generate_key(e) == 0 { b::EC_KEY_free(e); return Err(failed(t, "EC_KEY_generate_key")); }
        let k = b::EVP_PKEY_new();
        b::EVP_PKEY_assign_EC_KEY(k, e);
        Ok(k as u64)
    },
    "EC_KEY_get1_group(·NativeRef$EVP_PKEY;)J" => |t, a| { let k = at(t, a.r(0))?; Ok(b::EC_GROUP_dup(b::EC_KEY_get0_group(ec(t, k)?)) as u64) },
    "EC_KEY_get_private_key(·NativeRef$EVP_PKEY;)[B" => |t, a| { let k = at(t, a.r(0))?; let n = b::EC_KEY_get0_private_key(ec(t, k)?); if n.is_null() { return Err(ex(t, "Ljava/lang/NullPointerException;", "private key")); } Ok(bn_out(t, n)? as u64) },
    "EC_KEY_get_public_key(·NativeRef$EVP_PKEY;)J" => |t, a| { let k = at(t, a.r(0))?; let e = ec(t, k)?; Ok(b::EC_POINT_dup(b::EC_KEY_get0_public_key(e), b::EC_KEY_get0_group(e)) as u64) },
    "EC_KEY_marshal_curve_name(·NativeRef$EC_GROUP;)[B" => |t, a| { let g = at::<b::EC_GROUP>(t, a.r(0))?; build(t, "EC_KEY_marshal_curve_name", |c| b::EC_KEY_marshal_curve_name(c, g)) },
    "EC_KEY_parse_curve_name([B)J" => |t, a| { let mut c = cbs(bytes(t, a.r(0))?); let g = b::EC_KEY_parse_curve_name(&mut c); if g.is_null() { return Err(failed_as(t, "Error parsing curve", "Ljava/io/IOException;")); } Ok(g as u64) },
    "EVP_PKEY_new_EC_KEY(·NativeRef$EC_GROUP;·NativeRef$EC_POINT;[B)J" => |t, a| {
        let g = at::<b::EC_GROUP>(t, a.r(0))?;
        let e = b::EC_KEY_new();
        let mut ok = b::EC_KEY_set_group(e, g) != 0;
        if a.r(1) != 0 { ok = ok && b::EC_KEY_set_public_key(e, at(t, a.r(1))?) != 0; }
        if a.r(2) != 0 { let n = bn(array::<u8>(a.r(2))); ok = ok && b::EC_KEY_set_private_key(e, n.0) != 0; }
        if ok && a.r(1) == 0 && a.r(2) != 0 {
            // открытый ключ по закрытому
            let p = b::EC_POINT_new(g);
            ok = b::EC_POINT_mul(g, p, b::EC_KEY_get0_private_key(e), null(), null(), null_mut()) != 0 && b::EC_KEY_set_public_key(e, p) != 0;
            b::EC_POINT_free(p);
        }
        if !ok || b::EC_KEY_check_key(e) == 0 { b::EC_KEY_free(e); return Err(failed(t, "EVP_PKEY_new_EC_KEY")); }
        let k = b::EVP_PKEY_new();
        b::EVP_PKEY_assign_EC_KEY(k, e);
        Ok(k as u64)
    },
    "ECDH_compute_key([BI·NativeRef$EVP_PKEY;·NativeRef$EVP_PKEY;)I" => |t, a| {
        let (p, s) = (at(t, a.r(2))?, at(t, a.r(3))?);
        let (p, s) = (ec(t, p)?, ec(t, s)?);
        let out = bytes(t, a.r(0))?;
        if a.u(1) > out.len() { return Err(ex(t, "Ljava/lang/ArrayIndexOutOfBoundsException;", "outOffset")); }
        let n = b::ECDH_compute_key(out[a.u(1)..].as_mut_ptr() as *mut _, out.len() - a.u(1), b::EC_KEY_get0_public_key(p), s, None);
        if n < 0 { return Err(failed(t, "ECDH_compute_key")); }
        Ok(n as u64)
    },
    "ECDSA_size(·NativeRef$EVP_PKEY;)I" => |t, a| { let k = at(t, a.r(0))?; Ok(b::ECDSA_size(ec(t, k)?) as u64) },
    "ECDSA_sign([B[B·NativeRef$EVP_PKEY;)I" => |t, a| { let k = at(t, a.r(2))?; let e = ec(t, k)?; let (d, s) = (bytes(t, a.r(0))?, bytes(t, a.r(1))?); let mut n = 0; if s.len() < b::ECDSA_size(e) { return Err(ex(t, "Ljavax/crypto/ShortBufferException;", "signature buffer")); } if b::ECDSA_sign(0, d.as_ptr(), d.len(), s.as_mut_ptr(), &mut n, e) == 0 { return Err(failed(t, "ECDSA_sign")); } Ok(n as u64) },
    "ECDSA_verify([B[B·NativeRef$EVP_PKEY;)I" => |t, a| { let k = at(t, a.r(2))?; let e = ec(t, k)?; let (d, s) = (bytes(t, a.r(0))?, bytes(t, a.r(1))?); let r = b::ECDSA_verify(0, d.as_ptr(), d.len(), s.as_ptr(), s.len(), e); b::ERR_clear_error(); Ok(r as u64) },

    // чтение и запись ASN.1
    "asn1_read_init([B)J" => |t, a| { let v = bytes(t, a.r(0))?; let n = v.len(); let copy = b::OPENSSL_malloc(n + 1) as *mut u8; std::ptr::copy_nonoverlapping(v.as_ptr(), copy, n); let mut c = Box::new(std::mem::zeroed::<b::CBS>()); c.data = copy; c.len = n; let p = Box::into_raw(c); CBS_DATA.lock().unwrap().insert(p as usize, copy as usize); Ok(p as u64) },
    "asn1_read_free(J)V" => |_t, a| { let p = a.j(0) as usize; if p != 0 { drop(Box::from_raw(p as *mut b::CBS)); if let Some(d) = CBS_DATA.lock().unwrap().remove(&p) { b::OPENSSL_free(d as *mut c_void); } } Ok(0) },
    "asn1_read_sequence(J)J" => |t, a| cbs_child(t, a, SEQUENCE),
    "asn1_read_tagged(J)J" => |t, a| cbs_child(t, a, 0).and_then(|n| { let c = n as usize as *mut b::CBS; let mut inner = std::mem::zeroed(); let mut tag = 0; let mut copy = std::ptr::read(c); if b::CBS_get_any_asn1(&mut copy, &mut inner, &mut tag) != 0 { *c = inner; } Ok(n) }),
    "asn1_read_next_tag_is(JI)Z" => |t, a| Ok(b::CBS_peek_asn1_tag(cbs_at(t, a)?, a.r(2) | CONTEXT | CONSTRUCTED) as u64),
    "asn1_read_is_empty(J)Z" => |t, a| Ok(((*cbs_at(t, a)?).len == 0) as u64),
    "asn1_read_null(J)V" => |t, a| { let mut n: b::CBS = std::mem::zeroed(); if b::CBS_get_asn1(cbs_at(t, a)?, &mut n, 5) == 0 || n.len != 0 { return Err(io_ex(t, "Error reading ASN.1 encoding")); } Ok(0) },
    "asn1_read_octetstring(J)[B" => |t, a| { let mut n: b::CBS = std::mem::zeroed(); if b::CBS_get_asn1(cbs_at(t, a)?, &mut n, 4) == 0 { return Err(io_ex(t, "Error reading ASN.1 encoding")); } let v = std::slice::from_raw_parts(n.data, n.len).to_vec(); blob(t, &v) },
    "asn1_read_uint64(J)J" => |t, a| { let mut n = 0; if b::CBS_get_asn1_uint64(cbs_at(t, a)?, &mut n) == 0 { return Err(io_ex(t, "Error reading ASN.1 encoding")); } Ok(n) },
    "asn1_read_oid(J)Ljava/lang/String;" => |t, a| { let mut n: b::CBS = std::mem::zeroed(); if b::CBS_get_asn1(cbs_at(t, a)?, &mut n, 6) == 0 { return Err(io_ex(t, "Error reading ASN.1 encoding")); } let p = b::CBS_asn1_oid_to_text(&n); if p.is_null() { return Err(io_ex(t, "Error reading ASN.1 encoding")); } let s = cstr(p); b::OPENSSL_free(p as *mut c_void); Ok(t.string(&s)? as u64) },
    "asn1_write_init()J" => |_t, _a| { let c = Box::into_raw(Box::new(std::mem::zeroed::<b::CBB>())); b::CBB_init(c, 128); Ok(c as u64) },
    "asn1_write_sequence(J)J" => |t, a| cbb_child(t, a, SEQUENCE),
    "asn1_write_tag(JI)J" => |t, a| cbb_child(t, a, a.r(2) | CONTEXT | CONSTRUCTED),
    "asn1_write_octetstring(J[B)V" => |t, a| { let v = bytes(t, a.r(2))?; let r = b::CBB_add_asn1_octet_string(ptr(t, a, 0)?, v.as_ptr(), v.len()); wrote(t, r) },
    "asn1_write_uint64(JJ)V" => |t, a| { let r = b::CBB_add_asn1_uint64(ptr(t, a, 0)?, a.j(2) as u64); wrote(t, r) },
    "asn1_write_null(J)V" => |t, a| { let mut n = std::mem::zeroed(); let p = ptr(t, a, 0)?; let r = b::CBB_add_asn1(p, &mut n, 5); if r != 0 { b::CBB_flush(p); } wrote(t, r) },
    "asn1_write_oid(JLjava/lang/String;)V" => |t, a| { let s = text(a.r(2)); let p = ptr(t, a, 0)?; let mut n = std::mem::zeroed(); let r = (b::CBB_add_asn1(p, &mut n, 6) != 0 && b::CBB_add_asn1_oid_from_text(&mut n, s.as_ptr() as *const _, s.len()) != 0 && b::CBB_flush(p) != 0) as c_int; wrote(t, r) },
    "asn1_write_flush(J)V" => |t, a| { let r = b::CBB_flush(ptr(t, a, 0)?); wrote(t, r) },
    "asn1_write_cleanup(J)V" => |t, a| { b::CBB_cleanup(ptr(t, a, 0)?); Ok(0) },
    "asn1_write_finish(J)[B" => |t, a| { let (mut p, mut n) = (null_mut(), 0); if b::CBB_finish(ptr(t, a, 0)?, &mut p, &mut n) == 0 { return Err(io_ex(t, "Error writing ASN.1 encoding")); } let v = std::slice::from_raw_parts(p, n).to_vec(); b::OPENSSL_free(p as *mut c_void); blob(t, &v) },
    "asn1_write_free(J)V" => |_t, a| { if a.j(0) != 0 { drop(Box::from_raw(a.j(0) as usize as *mut b::CBB)); } Ok(0) },

    // BIO
    "create_BIO_InputStream(·OpenSSLBIOInputStream;Z)J" => |t, a| { if a.r(0) == 0 { return Err(t.npe("stream == null")); } Ok(java_bio(a.r(0)) as u64) },
    "create_BIO_OutputStream(Ljava/io/OutputStream;)J" => |t, a| { if a.r(0) == 0 { return Err(t.npe("stream == null")); } Ok(java_bio(a.r(0)) as u64) },
    "BIO_free_all(J)V" => |t, a| { b::BIO_free_all(ptr(t, a, 0)?); Ok(0) },
    "BIO_read(J[B)I" => |t, a| { let v = bytes(t, a.r(2))?; let n = b::BIO_read(ptr(t, a, 0)?, v.as_mut_ptr() as *mut _, v.len() as c_int); if t.exception != 0 { return Err(Exc); } if n <= 0 { return Err(io_ex(t, "BIO_read")); } Ok(n as u64) },
    "BIO_write(J[BII)V" => |t, a| { let v = part(t, a.r(2), a.i(3), a.i(4))?; let n = b::BIO_write(ptr(t, a, 0)?, v.as_ptr() as *const _, v.len() as c_int); if t.exception != 0 { return Err(Exc); } if n <= 0 { return Err(io_ex(t, "BIO_write")); } Ok(0) },

    // сертификаты
    "d2i_X509([B)J" => |t, a| { let v = bytes(t, a.r(0))?; load_x509(t, v) },
    "d2i_X509_bio(J)J" => |t, a| { let x = b::d2i_X509_bio(ptr(t, a, 0)?, null_mut()); alive(t, x, "Error parsing certificate") },
    "PEM_read_bio_X509(J)J" => |t, a| { let x = b::PEM_read_bio_X509(ptr(t, a, 0)?, null_mut(), None, null_mut()); if x.is_null() && t.exception == 0 { let _ = failed(t, "x"); t.exception = 0; return Ok(0); } alive(t, x, "certificate") },
    "PEM_read_bio_X509_CRL(J)J" => |t, a| { let x = b::PEM_read_bio_X509_CRL(ptr(t, a, 0)?, null_mut(), None, null_mut()); if x.is_null() && t.exception == 0 { b::ERR_clear_error(); return Ok(0); } alive(t, x, "crl") },
    "PEM_read_bio_PKCS7(JI)[J" => |t, a| pkcs7(t, a, true),
    "d2i_PKCS7_bio(JI)[J" => |t, a| pkcs7(t, a, false),
    "i2d_PKCS7([J)[B" => |t, a| { let st = b::OPENSSL_sk_new_null(); for &p in array::<i64>(a.r(0)) { b::OPENSSL_sk_push(st, p as usize as *mut _); } let r = build(t, "PKCS7_bundle_certificates", |c| b::PKCS7_bundle_certificates(c, st as *const _)); b::OPENSSL_sk_free(st); r },
    "ASN1_seq_pack_X509([J)[B" => |t, a| {
        let v: Vec<Vec<u8>> = array::<i64>(a.r(0)).iter().map(|&p| der(|o| b::i2d_X509(p as usize as *mut _, o)).unwrap_or_default()).collect();
        build(t, "ASN1_seq_pack_X509", |c| { let mut s = std::mem::zeroed(); (b::CBB_add_asn1(c, &mut s, SEQUENCE) != 0 && v.iter().all(|x| b::CBB_add_bytes(&mut s, x.as_ptr(), x.len()) != 0) && b::CBB_flush(c) != 0) as c_int })
    },
    "ASN1_seq_unpack_X509_bio(J)[J" => |t, a| {
        let v = drain(ptr(t, a, 0)?);
        if t.exception != 0 { return Err(Exc); }
        let (mut c, mut s): (b::CBS, b::CBS) = (cbs(&v), std::mem::zeroed());
        if b::CBS_get_asn1(&mut c, &mut s, SEQUENCE) == 0 { return Err(parsing(t, "Error reading X.509 data")); }
        let mut out = vec![];
        while s.len > 0 {
            let mut p = s.data;
            let from = p;
            let x = b::d2i_X509(null_mut(), &mut p, s.len as _);
            if x.is_null() { for x in out { b::X509_free(x as usize as *mut _); } return Err(parsing(t, "Error reading X.509 data")); }
            b::CBS_skip(&mut s, p as usize - from as usize);
            out.push(x as i64);
        }
        long_array(t, &out)
    },
    "X509_free(J·OpenSSLX509Certificate;)V" => |t, a| { b::X509_free(ptr(t, a, 0)?); Ok(0) },
    "X509_dup(J·OpenSSLX509Certificate;)J" => |t, a| Ok(b::X509_dup(ptr(t, a, 0)?) as u64),
    "X509_cmp(J·OpenSSLX509Certificate;J·OpenSSLX509Certificate;)I" => |t, a| Ok(b::X509_cmp(ptr(t, a, 0)?, ptr(t, a, 3)?) as u32 as u64),
    "i2d_X509(J·OpenSSLX509Certificate;)[B" => |t, a| { let x = ptr(t, a, 0)?; der_out(t, "i2d_X509", |p| b::i2d_X509(x, p)) },
    "i2d_X509_PUBKEY(J·OpenSSLX509Certificate;)[B" => |t, a| { let x: *mut b::X509 = ptr(t, a, 0)?; let k = b::X509_get_X509_PUBKEY(x); der_out(t, "i2d_X509_PUBKEY", |p| b::i2d_X509_PUBKEY(k as *mut _, p)) },
    "get_X509_cert_info_enc(J·OpenSSLX509Certificate;)[B" => |t, a| { let x: *mut b::X509 = ptr(t, a, 0)?; der_out(t, "i2d_X509_tbs", |p| b::i2d_X509_tbs(x, p)) },
    "X509_get_version(J·OpenSSLX509Certificate;)J" => |t, a| Ok(b::X509_get_version(ptr(t, a, 0)?) as i64 as u64),
    "X509_get_serialNumber(J·OpenSSLX509Certificate;)[B" => |t, a| { let n = Bn(b::ASN1_INTEGER_to_BN(b::X509_get_serialNumber(ptr(t, a, 0)?), null_mut())); Ok(bn_out(t, n.0)? as u64) },
    "X509_get_issuer_name(J·OpenSSLX509Certificate;)[B" => |t, a| { let n = b::X509_get_issuer_name(ptr(t, a, 0)?); der_out(t, "i2d_X509_NAME", |p| b::i2d_X509_NAME(n, p)) },
    "X509_get_subject_name(J·OpenSSLX509Certificate;)[B" => |t, a| { let n = b::X509_get_subject_name(ptr(t, a, 0)?); der_out(t, "i2d_X509_NAME", |p| b::i2d_X509_NAME(n, p)) },
    "X509_get_notBefore(J·OpenSSLX509Certificate;)J" => |t, a| Ok(b::X509_get0_notBefore(ptr(t, a, 0)?) as u64),
    "X509_get_notAfter(J·OpenSSLX509Certificate;)J" => |t, a| Ok(b::X509_get0_notAfter(ptr(t, a, 0)?) as u64),
    "ASN1_TIME_to_Calendar(JLjava/util/Calendar;)V" => |t, a| { let s = ptr(t, a, 0)?; calendar(t, s, a.r(2)) },
    "X509_get_pubkey(J·OpenSSLX509Certificate;)J" => |t, a| { let k = b::X509_get_pubkey(ptr(t, a, 0)?); if k.is_null() { return Err(failed_as(t, "X509_get_pubkey", "Ljava/security/NoSuchAlgorithmException;")); } Ok(k as u64) },
    "get_X509_pubkey_oid(J·OpenSSLX509Certificate;)Ljava/lang/String;" => |t, a| { let mut o = null_mut(); b::X509_PUBKEY_get0_param(&mut o, null_mut(), null_mut(), null_mut(), b::X509_get_X509_PUBKEY(ptr(t, a, 0)?) as *mut _); Ok(t.string(&oid(o))? as u64) },
    "get_X509_sig_alg_oid(J·OpenSSLX509Certificate;)Ljava/lang/String;" => |t, a| { let mut g = null(); b::X509_get0_signature(null_mut(), &mut g, ptr(t, a, 0)?); alg(t, g, false) },
    "get_X509_sig_alg_parameter(J·OpenSSLX509Certificate;)[B" => |t, a| { let mut g = null(); b::X509_get0_signature(null_mut(), &mut g, ptr(t, a, 0)?); alg(t, g, true) },
    "get_X509_signature(J·OpenSSLX509Certificate;)[B" => |t, a| { let mut s = null(); b::X509_get0_signature(&mut s, null_mut(), ptr(t, a, 0)?); let v = string_bytes(s as *const _); blob(t, &v) },
    "get_X509_issuerUID(J·OpenSSLX509Certificate;)[Z" => |t, a| { let mut s = null(); b::X509_get0_uids(ptr(t, a, 0)?, &mut s, null_mut()); bits(t, s) },
    "get_X509_subjectUID(J·OpenSSLX509Certificate;)[Z" => |t, a| { let mut s = null(); b::X509_get0_uids(ptr(t, a, 0)?, null_mut(), &mut s); bits(t, s) },
    "get_X509_ex_flags(J·OpenSSLX509Certificate;)I" => |t, a| Ok(b::X509_get_extension_flags(ptr(t, a, 0)?) as u64),
    "get_X509_ex_pathlen(J·OpenSSLX509Certificate;)I" => |t, a| Ok(b::X509_get_pathlen(ptr(t, a, 0)?) as i32 as u32 as u64),
    "get_X509_ex_kusage(J·OpenSSLX509Certificate;)[Z" => |t, a| { let s = b::X509_get_ext_d2i(ptr::<b::X509>(t, a, 0)?, b::NID_key_usage as c_int, null_mut(), null_mut()) as *mut b::ASN1_BIT_STRING; let r = bits(t, s); b::ASN1_BIT_STRING_free(s); b::ERR_clear_error(); r },
    "get_X509_ex_xkusage(J·OpenSSLX509Certificate;)[Ljava/lang/String;" => |t, a| {
        let s = b::X509_get_ext_d2i(ptr::<b::X509>(t, a, 0)?, b::NID_ext_key_usage as c_int, null_mut(), null_mut()) as *mut b::EXTENDED_KEY_USAGE;
        b::ERR_clear_error();
        if s.is_null() { return Ok(0); }
        let v: Vec<String> = sk::<b::ASN1_OBJECT>(s as Sk).into_iter().map(|o| oid(o)).collect();
        b::EXTENDED_KEY_USAGE_free(s);
        Ok(t.string_array(&v)? as u64)
    },
    "get_X509_ext_oids(J·OpenSSLX509Certificate;I)[Ljava/lang/String;" => |t, a| { let x = b::X509_get0_extensions(ptr(t, a, 0)?); ext_oids(t, x, a.i(3)) },
    "X509_get_ext_oid(J·OpenSSLX509Certificate;Ljava/lang/String;)[B" => |t, a| { let x = b::X509_get0_extensions(ptr(t, a, 0)?); ext_value(t, x, a.r(3)) },
    "X509_delete_ext(J·OpenSSLX509Certificate;Ljava/lang/String;)V" => |t, a| { let x: *mut b::X509 = ptr(t, a, 0)?; let o = object(&text(a.r(3))); let i = b::X509_get_ext_by_OBJ(x, o, -1); b::ASN1_OBJECT_free(o); if i >= 0 { b::X509_EXTENSION_free(b::X509_delete_ext(x, i)); b::i2d_re_X509_tbs(x, null_mut()); } Ok(0) },
    "X509_supported_extension(J)I" => |t, a| Ok(b::X509_supported_extension(ptr(t, a, 0)?) as u64),
    "get_X509_GENERAL_NAME_stack(J·OpenSSLX509Certificate;I)[[Ljava/lang/Object;" => |t, a| { let x = ptr(t, a, 0)?; general_names(t, x, a.i(3)) },
    "X509_check_issued(J·OpenSSLX509Certificate;J·OpenSSLX509Certificate;)I" => |t, a| Ok(b::X509_check_issued(ptr(t, a, 0)?, ptr(t, a, 3)?) as u64),
    "X509_verify(J·OpenSSLX509Certificate;·NativeRef$EVP_PKEY;)V" => |t, a| { let (x, k) = (ptr(t, a, 0)?, at(t, a.r(3))?); let r = b::X509_verify(x, k); verify(t, r) },
    "X509_print_ex(JJ·OpenSSLX509Certificate;JJ)V" => |t, a| { b::X509_print_ex(ptr(t, a, 0)?, ptr(t, a, 2)?, a.j(5) as _, a.j(7) as _); b::ERR_clear_error(); if t.exception != 0 { Err(Exc) } else { Ok(0) } },

    // списки отзыва
    "d2i_X509_CRL_bio(J)J" => |t, a| { let x = b::d2i_X509_CRL_bio(ptr(t, a, 0)?, null_mut()); alive(t, x, "Error parsing CRL") },
    "X509_CRL_free(J·OpenSSLX509CRL;)V" => |t, a| { b::X509_CRL_free(ptr(t, a, 0)?); Ok(0) },
    "i2d_X509_CRL(J·OpenSSLX509CRL;)[B" => |t, a| { let x = ptr(t, a, 0)?; der_out(t, "i2d_X509_CRL", |p| b::i2d_X509_CRL(x, p)) },
    "get_X509_CRL_crl_enc(J·OpenSSLX509CRL;)[B" => |t, a| { let x: *mut b::X509_CRL = ptr(t, a, 0)?; der_out(t, "i2d_X509_CRL_tbs", |p| b::i2d_X509_CRL_tbs(x, p)) },
    "X509_CRL_get_version(J·OpenSSLX509CRL;)J" => |t, a| Ok(b::X509_CRL_get_version(ptr(t, a, 0)?) as i64 as u64),
    "X509_CRL_get_issuer_name(J·OpenSSLX509CRL;)[B" => |t, a| { let n = b::X509_CRL_get_issuer(ptr(t, a, 0)?); der_out(t, "i2d_X509_NAME", |p| b::i2d_X509_NAME(n, p)) },
    "X509_CRL_get_lastUpdate(J·OpenSSLX509CRL;)J" => |t, a| Ok(b::X509_CRL_get0_lastUpdate(ptr(t, a, 0)?) as u64),
    "X509_CRL_get_nextUpdate(J·OpenSSLX509CRL;)J" => |t, a| Ok(b::X509_CRL_get0_nextUpdate(ptr(t, a, 0)?) as u64),
    "X509_CRL_get0_by_serial(J·OpenSSLX509CRL;[B)J" => |t, a| { let n = bn(bytes(t, a.r(3))?); let s = b::BN_to_ASN1_INTEGER(n.0, null_mut()); let mut r = null_mut(); let ok = b::X509_CRL_get0_by_serial(ptr(t, a, 0)?, &mut r, s); b::ASN1_INTEGER_free(s); Ok(if ok == 1 { r as u64 } else { 0 }) },
    "X509_CRL_get0_by_cert(J·OpenSSLX509CRL;J·OpenSSLX509Certificate;)J" => |t, a| { let mut r = null_mut(); let ok = b::X509_CRL_get0_by_cert(ptr(t, a, 0)?, &mut r, ptr(t, a, 3)?); Ok(if ok == 1 { r as u64 } else { 0 }) },
    "X509_CRL_get_REVOKED(J·OpenSSLX509CRL;)[J" => |t, a| { let v: Vec<i64> = sk::<b::X509_REVOKED>(b::X509_CRL_get_REVOKED(ptr(t, a, 0)?) as Sk).into_iter().map(|r| b::X509_REVOKED_dup(r) as i64).collect(); long_array(t, &v) },
    "get_X509_CRL_ext_oids(J·OpenSSLX509CRL;I)[Ljava/lang/String;" => |t, a| { let x = b::X509_CRL_get0_extensions(ptr(t, a, 0)?); ext_oids(t, x, a.i(3)) },
    "X509_CRL_get_ext_oid(J·OpenSSLX509CRL;Ljava/lang/String;)[B" => |t, a| { let x = b::X509_CRL_get0_extensions(ptr(t, a, 0)?); ext_value(t, x, a.r(3)) },
    "X509_CRL_get_ext(J·OpenSSLX509CRL;Ljava/lang/String;)J" => |t, a| Ok(ext_find(b::X509_CRL_get0_extensions(ptr(t, a, 0)?), &text(a.r(3))) as u64),
    "get_X509_CRL_sig_alg_oid(J·OpenSSLX509CRL;)Ljava/lang/String;" => |t, a| { let mut g = null(); b::X509_CRL_get0_signature(ptr(t, a, 0)?, null_mut(), &mut g); alg(t, g, false) },
    "get_X509_CRL_sig_alg_parameter(J·OpenSSLX509CRL;)[B" => |t, a| { let mut g = null(); b::X509_CRL_get0_signature(ptr(t, a, 0)?, null_mut(), &mut g); alg(t, g, true) },
    "get_X509_CRL_signature(J·OpenSSLX509CRL;)[B" => |t, a| { let mut s = null(); b::X509_CRL_get0_signature(ptr(t, a, 0)?, &mut s, null_mut()); let v = string_bytes(s as *const _); blob(t, &v) },
    "X509_CRL_verify(J·OpenSSLX509CRL;·NativeRef$EVP_PKEY;)V" => |t, a| { let (x, k) = (ptr(t, a, 0)?, at(t, a.r(3))?); let r = b::X509_CRL_verify(x, k); verify(t, r) },
    "X509_CRL_print(JJ·OpenSSLX509CRL;)V" => |t, a| { b::X509_CRL_print(ptr(t, a, 0)?, ptr(t, a, 2)?); b::ERR_clear_error(); if t.exception != 0 { Err(Exc) } else { Ok(0) } },
    "X509_REVOKED_dup(J)J" => |t, a| Ok(b::X509_REVOKED_dup(ptr(t, a, 0)?) as u64),
    "X509_REVOKED_get_ext(JLjava/lang/String;)J" => |t, a| Ok(ext_find(b::X509_REVOKED_get0_extensions(ptr(t, a, 0)?), &text(a.r(2))) as u64),
    "X509_REVOKED_get_ext_oid(JLjava/lang/String;)[B" => |t, a| { let x = b::X509_REVOKED_get0_extensions(ptr(t, a, 0)?); ext_value(t, x, a.r(2)) },
    "X509_REVOKED_get_serialNumber(J)[B" => |t, a| { let n = Bn(b::ASN1_INTEGER_to_BN(b::X509_REVOKED_get0_serialNumber(ptr(t, a, 0)?), null_mut())); Ok(bn_out(t, n.0)? as u64) },
    "X509_REVOKED_print(JJ)V" => |_t, _a| Ok(0),
    "get_X509_REVOKED_ext_oids(JI)[Ljava/lang/String;" => |t, a| { let x = b::X509_REVOKED_get0_extensions(ptr(t, a, 0)?); ext_oids(t, x, a.i(2)) },
    "get_X509_REVOKED_revocationDate(J)J" => |t, a| Ok(b::X509_REVOKED_get0_revocationDate(ptr(t, a, 0)?) as u64),
    "i2d_X509_REVOKED(J)[B" => |t, a| { let x = ptr(t, a, 0)?; der_out(t, "i2d_X509_REVOKED", |p| b::i2d_X509_REVOKED(x, p)) },
    "get_ocsp_single_extension([BLjava/lang/String;J·OpenSSLX509Certificate;J·OpenSSLX509Certificate;)[B" => |_t, _a| Ok(0),
};
static CBS_DATA: std::sync::Mutex<std::collections::BTreeMap<usize, usize>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
