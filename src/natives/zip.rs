//! java.util.zip: сжатие, контрольные суммы, архивы.
use super::*;
use crate::{heap, joff, posix, zip::Zip};
use miniz_oxide::{deflate::{core::{create_comp_flags_from_zip_params, CompressorOxide}, stream::deflate}, inflate::stream::{inflate, InflateState}, DataFormat, MZError, MZFlush, MZStatus};
use std::{collections::HashMap, sync::Mutex};

pub fn adler32(a: u32, b: &[u8]) -> u32 {
    let (mut x, mut y) = (a & 0xffff, a >> 16);
    for c in b.chunks(5552) { for &v in c { x += v as u32; y += x; } x %= 65521; y %= 65521; }
    y << 16 | x
}
pub fn crc32(c: u32, b: &[u8]) -> u32 {
    static T: OnceLock<[[u32; 256]; 8]> = OnceLock::new();
    let t = T.get_or_init(|| {
        let mut t = [[0u32; 256]; 8];
        for i in 0..256 { let mut c = i as u32; for _ in 0..8 { c = if c & 1 != 0 { 0xedb8_8320 ^ c >> 1 } else { c >> 1 }; } t[0][i] = c; }
        for k in 1..8 { for i in 0..256 { t[k][i] = t[k - 1][i] >> 8 ^ t[0][(t[k - 1][i] & 255) as usize]; } }
        t
    });
    let mut c = !c;
    let mut it = b.chunks_exact(8);
    for x in &mut it {
        let v = u64::from_le_bytes(x.try_into().unwrap()) ^ c as u64;
        c = (0..8).fold(0, |a, k| a ^ t[7 - k][(v >> (8 * k) & 255) as usize]);
    }
    for &x in it.remainder() { c = t[0][((c ^ x as u32) & 255) as usize] ^ c >> 8; }
    !c
}

struct Inf { s: Box<InflateState>, raw: bool, adler: u32 }
struct Def { s: Box<CompressorOxide>, flags: u32, adler: u32 }
fn fmt(raw: bool) -> DataFormat { if raw { DataFormat::Raw } else { DataFormat::Zlib } }

fn bytes(o: Ref, at: usize, n: usize) -> &'static mut [u8] { unsafe { std::slice::from_raw_parts_mut(heap::at(o, ARRAY_DATA + at), n) } }
fn raw(p: i64, at: i32, n: i32) -> &'static [u8] { unsafe { std::slice::from_raw_parts((p + at as i64) as *const u8, n as usize) } }

macro_rules! fld { ($t:expr, $c:literal, $n:literal, $d:literal) => { joff!($t, concat!("Ljava/util/zip/", $c, ";"), $n, $d) }; }

static ZIPS: Mutex<Option<HashMap<(String, i64, (i64, i64)), &'static Zip>>> = Mutex::new(None);
/// Архив из кэша: одни и те же jar открываются многократно.
pub fn open_zip(p: &str) -> Result<&'static Zip, String> {
    let s = posix::stat(p, true).map_err(|e| posix::error_name(e).to_string())?;
    let k = (posix::normal(p), s.size, s.mtime);
    if let Some(z) = ZIPS.lock().unwrap().get_or_insert_with(HashMap::new).get(&k) { return Ok(z); }
    let z: &'static Zip = Box::leak(Box::new(Zip::open(&posix::host(p).to_string_lossy())?));
    ZIPS.lock().unwrap().as_mut().unwrap().insert(k, z);
    Ok(z)
}
fn z(p: i64) -> &'static Zip { unsafe { &*(p as *const Zip) } }
/// Запись архива — её адрес в списке.
fn e(p: i64) -> &'static (&'static [u8], crate::zip::Entry) { unsafe { &*(p as *const _) } }

pub static TABLE: &[(&str, Native)] = &[
    ("Ljava/util/zip/CRC32;->update(II)I", |_, a| Ok(crc32(a.r(0), &[a.r(1) as u8]) as u64)),
    ("Ljava/util/zip/CRC32;->updateBytes(I[BII)I", |_, a| Ok(crc32(a.r(0), bytes(a.r(1), a.u(2), a.u(3))) as u64)),
    ("Ljava/util/zip/CRC32;->updateByteBuffer(IJII)I", |_, a| Ok(crc32(a.r(0), raw(a.j(1), a.i(3), a.i(4))) as u64)),
    ("Ljava/util/zip/Adler32;->update(II)I", |_, a| Ok(adler32(a.r(0), &[a.r(1) as u8]) as u64)),
    ("Ljava/util/zip/Adler32;->updateBytes(I[BII)I", |_, a| Ok(adler32(a.r(0), bytes(a.r(1), a.u(2), a.u(3))) as u64)),
    ("Ljava/util/zip/Adler32;->updateByteBuffer(IJII)I", |_, a| Ok(adler32(a.r(0), raw(a.j(1), a.i(3), a.i(4))) as u64)),

    ("Ljava/util/zip/Inflater;->init(Z)J", |_, a| Ok(Box::into_raw(Box::new(Inf { s: InflateState::new_boxed(fmt(a.b(0))), raw: a.b(0), adler: 1 })) as u64)),
    ("Ljava/util/zip/Inflater;->end(J)V", |_, a| { drop(unsafe { Box::from_raw(a.j(0) as *mut Inf) }); Ok(0) }),
    ("Ljava/util/zip/Inflater;->reset(J)V", |_, a| { let s = unsafe { &mut *(a.j(0) as *mut Inf) }; s.s = InflateState::new_boxed(fmt(s.raw)); s.adler = 1; Ok(0) }),
    ("Ljava/util/zip/Inflater;->getAdler(J)I", |_, a| Ok(unsafe { &*(a.j(0) as *const Inf) }.adler as u64)),
    ("Ljava/util/zip/Inflater;->setDictionary(J[BII)V", |t, _| Err(t.throw("Ljava/lang/IllegalArgumentException;", "dictionary"))),
    ("Ljava/util/zip/Inflater;->inflateBytes(J[BII)I", |t, a| {
        let (this, s) = (a.r(0), unsafe { &mut *(a.j(1) as *mut Inf) });
        let (bo, oo, lo) = (fld!(t, "Inflater", "buf", "[B"), fld!(t, "Inflater", "off", "I"), fld!(t, "Inflater", "len", "I"));
        let (buf, off, len): (Ref, u32, u32) = (heap::get(this, bo), heap::get(this, oo), heap::get(this, lo));
        let out = bytes(a.r(3), a.u(4), a.u(5));
        let r = inflate(&mut s.s, bytes(buf, off as usize, len as usize), out, MZFlush::None);
        match r.status {
            Ok(st) => {
                if st == MZStatus::StreamEnd { heap::put(this, fld!(t, "Inflater", "finished", "Z"), 1u8); }
                if st == MZStatus::NeedDict { heap::put(this, fld!(t, "Inflater", "needDict", "Z"), 1u8); }
                heap::put(this, oo, off + r.bytes_consumed as u32);
                heap::put(this, lo, len - r.bytes_consumed as u32);
                s.adler = adler32(s.adler, &out[..r.bytes_written]);
                Ok(r.bytes_written as u64)
            }
            Err(MZError::Buf) => { heap::put(this, oo, off + r.bytes_consumed as u32); heap::put(this, lo, len - r.bytes_consumed as u32); Ok(r.bytes_written as u64) }
            Err(_) => Err(t.throw("Ljava/util/zip/DataFormatException;", if s.raw { "invalid stored block lengths" } else { "incorrect header check" })),
        }
    }),

    ("Ljava/util/zip/Deflater;->init(IIZ)J", |_, a| { let f = create_comp_flags_from_zip_params(if a.i(0) < 0 { 6 } else { a.i(0) }, if a.b(2) { -15 } else { 15 }, a.i(1)); Ok(Box::into_raw(Box::new(Def { s: Box::new(CompressorOxide::new(f)), flags: f, adler: 1 })) as u64) }),
    ("Ljava/util/zip/Deflater;->end(J)V", |_, a| { drop(unsafe { Box::from_raw(a.j(0) as *mut Def) }); Ok(0) }),
    ("Ljava/util/zip/Deflater;->reset(J)V", |_, a| { let s = unsafe { &mut *(a.j(0) as *mut Def) }; s.s = Box::new(CompressorOxide::new(s.flags)); s.adler = 1; Ok(0) }),
    ("Ljava/util/zip/Deflater;->getAdler(J)I", |_, a| Ok(unsafe { &*(a.j(0) as *const Def) }.adler as u64)),
    // словарь только улучшает сжатие, но без него распаковщик, ждущий словарь, не справится
    ("Ljava/util/zip/Deflater;->setDictionary(J[BII)V", |t, _| Err(t.throw("Ljava/lang/IllegalArgumentException;", "dictionary"))),
    ("Ljava/util/zip/Deflater;->deflateBytes(J[BIII)I", |t, a| {
        let (this, s) = (a.r(0), unsafe { &mut *(a.j(1) as *mut Def) });
        let (bo, oo, lo) = (fld!(t, "Deflater", "buf", "[B"), fld!(t, "Deflater", "off", "I"), fld!(t, "Deflater", "len", "I"));
        let (buf, off, len): (Ref, u32, u32) = (heap::get(this, bo), heap::get(this, oo), heap::get(this, lo));
        let finish = heap::get::<u8>(this, fld!(t, "Deflater", "finish", "Z")) != 0;
        let fl = if finish { MZFlush::Finish } else { match a.i(6) { 2 => MZFlush::Sync, 3 => MZFlush::Full, _ => MZFlush::None } };
        let inp = bytes(buf, off as usize, len as usize);
        let r = deflate(&mut s.s, inp, bytes(a.r(3), a.u(4), a.u(5)), fl);
        s.adler = adler32(s.adler, &inp[..r.bytes_consumed]);
        heap::put(this, oo, off + r.bytes_consumed as u32);
        heap::put(this, lo, len - r.bytes_consumed as u32);
        if r.status == Ok(MZStatus::StreamEnd) { heap::put(this, fld!(t, "Deflater", "finished", "Z"), 1u8); }
        Ok(r.bytes_written as u64)
    }),

    ("Ljava/util/zip/ZipFile;->open(Ljava/lang/String;IJZ)J", |t, a| match open_zip(&text(a.r(0))) { Ok(z) => Ok(z as *const Zip as u64), Err(_) => Err(t.throw("Ljava/util/zip/ZipException;", "error in opening zip file")) }),
    ("Ljava/util/zip/ZipFile;->close(J)V", super::lang::nop), ("Ljava/util/zip/ZipFile;->freeEntry(JJ)V", super::lang::nop),
    ("Ljava/util/zip/ZipFile;->getTotal(J)I", |_, a| Ok(z(a.j(0)).entries.len() as u64)),
    ("Ljava/util/zip/ZipFile;->startsWithLOC(J)Z", |_, a| Ok(z(a.j(0)).b.starts_with(b"PK\x03\x04") as u64)),
    ("Ljava/util/zip/ZipFile;->getEntry(J[BZ)J", |_, a| {
        let (z, n) = (z(a.j(0)), array::<u8>(a.r(2)));
        let i = z.find_index(n).or_else(|| if a.b(3) && n.last() != Some(&b'/') { let mut v = n.to_vec(); v.push(b'/'); z.find_index(&v) } else { None });
        Ok(i.map_or(0, |i| &z.entries[i] as *const _ as u64))
    }),
    ("Ljava/util/zip/ZipFile;->getNextEntry(JI)J", |_, a| Ok(z(a.j(0)).entries.get(a.u(2)).map_or(0, |e| e as *const _ as u64))),
    ("Ljava/util/zip/ZipFile;->getEntryTime(J)J", |_, a| Ok(e(a.j(0)).1.time as u64)),
    ("Ljava/util/zip/ZipFile;->getEntryCrc(J)J", |_, a| Ok(e(a.j(0)).1.crc as u64)),
    ("Ljava/util/zip/ZipFile;->getEntryCSize(J)J", |_, a| { let e = &e(a.j(0)).1; Ok(e.packed as u64) }),
    ("Ljava/util/zip/ZipFile;->getEntrySize(J)J", |_, a| Ok(e(a.j(0)).1.size as u64)),
    ("Ljava/util/zip/ZipFile;->getEntryMethod(J)I", |_, a| Ok(e(a.j(0)).1.method as u64)),
    ("Ljava/util/zip/ZipFile;->getEntryFlag(J)I", |_, _| Ok(0)),
    ("Ljava/util/zip/ZipFile;->getCommentBytes(J)[B", super::lang::nop),
    ("Ljava/util/zip/ZipFile;->getEntryBytes(JI)[B", |t, a| {
        let x = e(a.j(0));
        if a.i(2) == 0 { return Ok(t.new_bytes(x.0)? as u64); }
        // имя записи указывает внутрь архива: рядом с ним доп. поля и комментарий
        let p = unsafe { x.0.as_ptr().sub(46) };
        let g = |o: usize| unsafe { u16::from_le_bytes([*p.add(o), *p.add(o + 1)]) } as usize;
        let (xl, cl) = (g(30), g(32));
        let (at, n) = if a.i(2) == 1 { (0, xl) } else { (xl, cl) };
        if n == 0 { return Ok(0); }
        Ok(t.new_bytes(unsafe { std::slice::from_raw_parts(x.0.as_ptr().add(x.0.len() + at), n) })? as u64)
    }),
    ("Ljava/util/zip/ZipFile;->read(JJJ[BII)I", |t, a| {
        let Some(r) = z(a.j(0)).raw(&e(a.j(2)).1) else { return Err(t.throw("Ljava/util/zip/ZipException;", "ZipFile invalid LOC header (bad signature)")) };
        let (pos, n) = (a.j(4) as usize, a.u(8));
        if pos >= r.len() { return Ok(-1i64 as u64); }
        let n = n.min(r.len() - pos);
        bytes(a.r(6), a.u(7), n).copy_from_slice(&r[pos..pos + n]);
        Ok(n as u64)
    }),
    ("Ljava/util/zip/ZipFile;->getZipMessage(J)Ljava/lang/String;", super::lang::nop),
    ("Ljava/util/zip/ZipFile;->getFileDescriptor(J)I", |_, _| Ok(-1i64 as u64)),
    ("Ljava/util/jar/JarFile;->getMetaInfEntryNames()[Ljava/lang/String;", |t, a| {
        let p: i64 = heap::get(a.r(0), joff!(t, "Ljava/util/zip/ZipFile;", "jzfile", "J"));
        let v: Vec<String> = z(p).entries.iter().filter(|e| e.0.len() > 9 && e.0[..9].eq_ignore_ascii_case(b"META-INF/")).map(|e| String::from_utf8_lossy(e.0).into_owned()).collect();
        if v.is_empty() { return Ok(0); }
        Ok(t.string_array(&v)? as u64)
    }),
];
