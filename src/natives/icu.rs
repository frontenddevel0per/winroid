//! ICU: свойства символов, регистр, кодировки. Языки и форматы — в Java (support/).
use super::*;
use crate::{regex::ignorable, ucd::{self, *}};
use lang::nop;
use std::sync::Mutex;

fn u() -> &'static Ucd { ucd::get() }
pub fn java_whitespace(c: u32) -> bool { if c < 128 { matches!(c, 9..=13 | 28..=32) } else { matches!(u().category(c), ZS | ZL | ZP) && !matches!(c, 0xa0 | 0x2007 | 0x202f) } }
fn java_type(c: u32) -> u64 { let g = u().category(c); g as u64 }
fn letter(c: u32) -> bool { (1..=5).contains(&u().category(c)) }
fn numeric(c: u32) -> i64 {
    // латинские буквы — цифры систем счисления больше десятичной
    match c { 65..=90 => return c as i64 - 55, 97..=122 => return c as i64 - 87, 0xff21..=0xff3a => return c as i64 - 0xff21 + 10, 0xff41..=0xff5a => return c as i64 - 0xff41 + 10, _ => {} }
    u().numeric(c).unwrap_or(-1) as i64
}
fn digit(c: u32, radix: i32) -> i64 {
    let d = u().digit(c);
    let v = if d >= 0 { d as i64 } else { match c { 65..=90 | 97..=122 | 0xff21..=0xff3a | 0xff41..=0xff5a => numeric(c), _ => -1 } };
    if v < radix as i64 && (2..=36).contains(&radix) { v } else { -1 }
}
/// Направление письма в нумерации ICU: в константы Java переводит сам java.lang.Character.
fn direction(c: u32) -> i64 { u().bidi_class(c) as i64 }

fn case_map(s: &[u16], loc: &str, up: bool) -> Vec<u16> {
    let l = loc.split(['_', '-']).next().unwrap_or("");
    let turkic = l == "tr" || l == "az";
    let mut o = String::new();
    let mut out = vec![];
    let mut flush = |o: &mut String, out: &mut Vec<u16>| {
        let r = if up {
            let mut x = o.clone();
            if turkic { x = x.replace('i', "İ"); }
            if l == "el" { x = x.chars().map(|c| match c { 'ά' | 'Ά' => 'Α', 'έ' | 'Έ' => 'Ε', 'ή' | 'Ή' => 'Η', 'ί' | 'Ί' => 'Ι', 'ό' | 'Ό' => 'Ο', 'ύ' | 'Ύ' => 'Υ', 'ώ' | 'Ώ' => 'Ω', 'ΐ' => 'Ϊ', 'ΰ' => 'Ϋ', c => c }).collect(); }
            x.to_uppercase()
        } else { let x = if turkic { o.replace("I\u{307}", "i").replace('I', "ı").replace('İ', "i") } else { o.clone() }; x.to_lowercase() };
        out.extend(r.encode_utf16());
        o.clear();
    };
    for c in char::decode_utf16(s.iter().copied()) { match c { Ok(c) => o.push(c), Err(e) => { flush(&mut o, &mut out); out.push(e.unpaired_surrogate()); } } }
    flush(&mut o, &mut out);
    out
}
fn case(t: &mut Thread, a: A, up: bool) -> R<u64> {
    if a.r(0) == 0 { return Err(t.npe("string == null")); }
    let s = chars(a.r(0));
    let r = case_map(&s, &text(a.r(1)), up);
    if r == s { Ok(a.r(0) as u64) } else { Ok(t.string16(&r)? as u64) }
}

// ---- кодировки ----

const OVERFLOW: u64 = 15;
const INVALID: u64 = 10;
const TRUNCATED: u64 = 11;
const ILLEGAL: u64 = 12;

#[derive(Clone, Copy, PartialEq)]
enum Kind { Ascii, Latin1, Utf8, Utf16(Option<bool>, bool), Utf32(Option<bool>), Table(usize), Multi(usize) }
/// Имя Java, другие имена, как разбирать.
struct Enc { name: &'static str, alias: &'static [&'static str], kind: fn() -> Kind }
macro_rules! enc { ($($n:literal $a:expr, $k:expr);* $(;)?) => { &[$(Enc { name: $n, alias: &$a, kind: || $k }),*] }; }
static ENCS: &[Enc] = enc! {
    "UTF-8" ["UTF8", "ibm-1208", "cp1208", "unicode-1-1-utf-8", "windows-65001", "x-UTF_8J", "ibm-1209", "ibm-5304", "ibm-5305", "ibm-13496", "ibm-13497", "ibm-17592", "ibm-17593"], Kind::Utf8;
    "US-ASCII" ["ASCII", "ANSI_X3.4-1968", "ANSI_X3.4-1986", "ISO_646.irv:1991", "iso_646.irv:1983", "ISO646-US", "us", "csASCII", "iso-ir-6", "cp367", "ascii7", "646", "windows-20127", "ibm-367", "IBM367"], Kind::Ascii;
    "ISO-8859-1" ["ISO_8859-1", "ISO8859_1", "ISO8859-1", "8859_1", "latin1", "l1", "csISOLatin1", "iso-ir-100", "ISO_8859-1:1987", "IBM819", "cp819", "ibm-819", "819"], Kind::Latin1;
    "UTF-16" ["ISO-10646-UCS-2", "ibm-1204", "ibm-1205", "unicode", "csUnicode", "ucs-2", "UTF_16"], Kind::Utf16(None, true);
    "UTF-16BE" ["x-utf-16be", "UnicodeBigUnmarked", "ibm-1200", "ibm-1201", "ibm-13488", "UTF_16BE", "ISO-10646-UCS-2BE"], Kind::Utf16(Some(false), false);
    "UTF-16LE" ["x-utf-16le", "UnicodeLittleUnmarked", "ibm-1202", "ibm-1203", "UTF_16LE", "windows-1200"], Kind::Utf16(Some(true), false);
    "UTF-32" ["ISO-10646-UCS-4", "ibm-1236", "csUCS4", "ucs-4", "UTF_32"], Kind::Utf32(None);
    "UTF-32BE" ["UTF32_BigEndian", "ibm-1232", "UTF_32BE"], Kind::Utf32(Some(false));
    "UTF-32LE" ["UTF32_LittleEndian", "ibm-1234", "UTF_32LE"], Kind::Utf32(Some(true));
    "windows-1250" ["cp1250"], Kind::Table(0); "windows-1251" ["cp1251", "ANSI1251", "ibm-5347"], Kind::Table(1); "windows-1252" ["cp1252"], Kind::Table(2); "windows-1253" ["cp1253"], Kind::Table(3);
    "windows-1254" ["cp1254"], Kind::Table(4); "windows-1255" ["cp1255"], Kind::Table(5); "windows-1256" ["cp1256"], Kind::Table(6); "windows-1257" ["cp1257"], Kind::Table(7); "windows-1258" ["cp1258"], Kind::Table(8);
    "KOI8-R" ["koi8", "koi", "cp878", "csKOI8R", "windows-20866", "koi8_r"], Kind::Table(9); "KOI8-U" ["windows-21866", "cp1168"], Kind::Table(10); "IBM866" ["cp866", "866", "csIBM866", "ibm-866"], Kind::Table(11);
    "ISO-8859-2" ["ISO8859_2", "8859_2", "latin2", "l2"], Kind::Table(12); "ISO-8859-3" ["ISO8859_3", "8859_3", "latin3"], Kind::Table(13); "ISO-8859-4" ["ISO8859_4", "8859_4", "latin4"], Kind::Table(14); "ISO-8859-5" ["ISO8859_5", "8859_5", "cyrillic"], Kind::Table(15);
    "ISO-8859-6" ["ISO8859_6", "8859_6", "arabic"], Kind::Table(16); "ISO-8859-7" ["ISO8859_7", "8859_7", "greek"], Kind::Table(17); "ISO-8859-8" ["ISO8859_8", "8859_8", "hebrew"], Kind::Table(18); "ISO-8859-10" ["latin6"], Kind::Table(19);
    "ISO-8859-13" ["ISO8859_13"], Kind::Table(20); "ISO-8859-15" ["ISO8859_15", "latin9", "8859_15"], Kind::Table(21); "x-MacCyrillic" ["x-mac-cyrillic", "maccy"], Kind::Table(22);
    "GBK" ["CP936", "MS936", "windows-936"], Kind::Multi(0); "GB18030" ["ibm-1392", "gb18030-2000"], Kind::Multi(1); "Big5" ["csBig5", "windows-950", "x-big5"], Kind::Multi(2); "Shift_JIS" ["MS_Kanji", "csShiftJIS", "windows-31j", "sjis", "x-sjis", "cp943c"], Kind::Multi(3); "EUC-JP" ["eucjis", "X-EUC-JP"], Kind::Multi(4); "EUC-KR" ["KS_C_5601-1987", "ks_c_5601", "csEUCKR"], Kind::Multi(5); "ISO-2022-JP" ["csISO2022JP"], Kind::Multi(6); "GB2312" ["gb2312-1980", "EUC-CN", "x-euc-cn"], Kind::Multi(0);
};
use encoding_rs as er;
static TABLES: [&er::Encoding; 23] = [er::WINDOWS_1250, er::WINDOWS_1251, er::WINDOWS_1252, er::WINDOWS_1253, er::WINDOWS_1254, er::WINDOWS_1255, er::WINDOWS_1256, er::WINDOWS_1257, er::WINDOWS_1258, er::KOI8_R, er::KOI8_U, er::IBM866, er::ISO_8859_2, er::ISO_8859_3, er::ISO_8859_4, er::ISO_8859_5, er::ISO_8859_6, er::ISO_8859_7, er::ISO_8859_8, er::ISO_8859_10, er::ISO_8859_13, er::ISO_8859_15, er::X_MAC_CYRILLIC];
static MULTI: [&er::Encoding; 7] = [er::GBK, er::GB18030, er::BIG5, er::SHIFT_JIS, er::EUC_JP, er::EUC_KR, er::ISO_2022_JP];
/// Имена кодировок ICU сравнивает по буквам и цифрам: `ISO_8859_1`, `iso8859-01` и `ISO-8859-1` — одно и то же.
fn plain(n: &str) -> Vec<u8> {
    let b = n.as_bytes(); let mut o: Vec<u8> = vec![]; let mut digit = false;
    for (i, &c) in b.iter().enumerate() {
        if !c.is_ascii_alphanumeric() { digit = false; continue }
        if c == b'0' && !digit && b.get(i + 1).is_some_and(u8::is_ascii_digit) { continue }
        digit = c.is_ascii_digit(); o.push(c.to_ascii_lowercase());
    }
    o
}
fn encoding(n: &str) -> Option<&'static Enc> {
    static ALL: OnceLock<std::collections::HashMap<Vec<u8>, usize>> = OnceLock::new();
    let m = ALL.get_or_init(|| { let mut m = std::collections::HashMap::new(); for (i, e) in ENCS.iter().enumerate() { for a in std::iter::once(&e.name).chain(e.alias) { m.entry(plain(a)).or_insert(i); } } m });
    m.get(&plain(n)).map(|&i| &ENCS[i])
}
#[test]
fn charset_names() { for (n, w) in [("ISO_8859_1", "ISO-8859-1"), ("iso8859-01", "ISO-8859-1"), ("utf_8", "UTF-8"), ("UTF8", "UTF-8"), ("Windows1251", "windows-1251"), ("koi8 r", "KOI8-R"), ("us_ascii", "US-ASCII"), ("utf16le", "UTF-16LE")] { assert_eq!(encoding(n).map(|e| e.name), Some(w), "{n}"); } assert!(encoding("utf-80").is_none() && encoding("нет").is_none() && encoding("").is_none()); }
fn byte_table(i: usize) -> &'static [u16; 256] {
    static T: OnceLock<Vec<[u16; 256]>> = OnceLock::new();
    &T.get_or_init(|| TABLES.iter().map(|e| { let mut o = [0xfffd; 256]; for (b, o) in o.iter_mut().enumerate() { let one = [b as u8]; let (s, bad) = e.decode_without_bom_handling(&one); if !bad { *o = s.encode_utf16().next().unwrap_or(0xfffd); } } if e.name() == "IBM866" { (o[0x1a], o[0x1c], o[0x7f]) = (0x1c, 0x7f, 0x1a); } /* так в таблице IBM */ o }).collect())[i]
}

struct Conv { kind: Kind, dec: Option<er::Decoder>, pend: Vec<u8>, high: u16, order: Option<bool>, bom_done: bool, on_bad: (i32, i32), sub: Vec<u16>, sub_bytes: Vec<u8>, over: u16 }
fn conv(p: i64) -> &'static mut Conv { unsafe { &mut *(p as *mut Conv) } }
extern "C" fn free_conv(p: usize) { unsafe { drop(Box::from_raw(p as *mut Conv)) } }
impl Conv {
    fn new(kind: Kind) -> Conv { Conv { over: 0, kind, dec: None, pend: vec![], high: 0, order: None, bom_done: false, on_bad: (0, 0), sub: vec![0xfffd], sub_bytes: match kind {
        Kind::Utf8 => vec![0xef, 0xbf, 0xbd], Kind::Utf16(Some(true), _) => vec![0xfd, 0xff], Kind::Utf16(..) => vec![0xff, 0xfd], Kind::Utf32(Some(false)) => vec![0, 0, 0xff, 0xfd], Kind::Utf32(_) => vec![0xfd, 0xff, 0, 0],
        Kind::Table(11) => vec![0x7f], Kind::Table(_) => vec![0x1a],
        Kind::Multi(1) => vec![0x84, 0x31, 0xa4, 0x37], Kind::Multi(2) => vec![0xfc, 0xfe], Kind::Multi(3) => vec![0xfc, 0xfc], Kind::Multi(4) => vec![0xf4, 0xfe], Kind::Multi(5) => vec![0xaf, 0xfe],
        _ => vec![b'?'],
    } } }
    fn reset_dec(&mut self) { self.dec = None; self.pend.clear(); self.order = None; self.over = 0; }
    fn reset_enc(&mut self) { self.high = 0; self.bom_done = false; }

    /// Один символ из байтов. Ok(Some(символ, длина)), Ok(None) — байтов не хватает, Err(длина ошибки, код).
    fn next(&mut self, b: &[u8]) -> Result<Option<(u32, usize)>, (usize, u64)> {
        let c = b[0] as u32;
        match self.kind {
            Kind::Ascii => if c < 128 { Ok(Some((c, 1))) } else { Err((1, ILLEGAL)) },
            Kind::Latin1 => Ok(Some((c, 1))),
            Kind::Table(i) => match byte_table(i)[c as usize] { 0xfffd => Err((1, INVALID)), x => Ok(Some((x as u32, 1))) },
            Kind::Utf8 => {
                if c < 128 { return Ok(Some((c, 1))); }
                let (n, lo, hi) = match c { 0xc2..=0xdf => (2, 0x80, 0xbf), 0xe0 => (3, 0xa0, 0xbf), 0xed => (3, 0x80, 0x9f), 0xe1..=0xef => (3, 0x80, 0xbf), 0xf0 => (4, 0x90, 0xbf), 0xf1..=0xf3 => (4, 0x80, 0xbf), 0xf4 => (4, 0x80, 0x8f), _ => return Err((1, ILLEGAL)) };
                let mut v = c & (0x7f >> n);
                for i in 1..n {
                    let Some(&x) = b.get(i) else { return Ok(None) };
                    if if i == 1 { x < lo || x > hi } else { x & 0xc0 != 0x80 } { return Err((i, ILLEGAL)); }
                    v = v << 6 | x as u32 & 63;
                }
                Ok(Some((v, n)))
            }
            Kind::Utf16(o, _) => {
                let Some(&d) = b.get(1) else { return Ok(None) };
                let mut skip = 0;
                let le = match o.or(self.order) { Some(x) => x, None => { let le = (b[0], d) == (0xff, 0xfe); self.order = Some(le); if le || (b[0], d) == (0xfe, 0xff) { skip = 2; } le } };
                if skip == 2 { return Ok(Some((u32::MAX, 2))); }
                let g = |x: &[u8]| if le { u16::from_le_bytes([x[0], x[1]]) } else { u16::from_be_bytes([x[0], x[1]]) } as u32;
                let v = g(b);
                match v { 0xd800..=0xdbff => { if b.len() < 4 { return Ok(None); } let w = g(&b[2..]); if (0xdc00..0xe000).contains(&w) { Ok(Some((0x10000 + ((v - 0xd800) << 10) + w - 0xdc00, 4))) } else { Err((2, ILLEGAL)) } } 0xdc00..=0xdfff => Err((2, ILLEGAL)), _ => Ok(Some((v, 2))) }
            }
            Kind::Utf32(o) => {
                if b.len() < 4 { return Ok(None); }
                let q: [u8; 4] = b[..4].try_into().unwrap();
                let le = match o.or(self.order) { Some(x) => x, None => { let le = q == [0xff, 0xfe, 0, 0]; self.order = Some(le); if le || q == [0, 0, 0xfe, 0xff] { return Ok(Some((u32::MAX, 4))); } le } };
                let v = if le { u32::from_le_bytes(q) } else { u32::from_be_bytes(q) };
                if v > 0x10ffff || (0xd800..0xe000).contains(&v) { Err((4, ILLEGAL)) } else { Ok(Some((v, 4))) }
            }
            Kind::Multi(_) => unreachable!(),
        }
    }
    /// (код, прочитано, записано, длина ошибки)
    fn decode(&mut self, src: &[u8], out: &mut [u16], flush: bool) -> (u64, usize, usize, usize) {
        if let Kind::Multi(i) = self.kind { return self.decode_multi(i, src, out, flush); }
        let (mut i, mut o) = (0, 0);
        if self.over != 0 { if out.is_empty() { return (OVERFLOW, 0, 0, 0); } out[0] = std::mem::take(&mut self.over); o = 1; }
        loop {
            if self.pend.is_empty() && matches!(self.kind, Kind::Utf8 | Kind::Ascii) { while i < src.len() && o < out.len() && src[i] < 128 { out[o] = src[i] as u16; i += 1; o += 1; } }
            let held = self.pend.len();
            if i >= src.len() && (held == 0 || !flush) { if flush { self.order = None; } return (0, i, o, 0); }
            let joined: Vec<u8>;
            let view: &[u8] = if held > 0 { joined = self.pend.iter().chain(&src[i..(i + 4).min(src.len())]).copied().collect(); &joined } else { &src[i..] };
            let r = self.next(view);
            match r {
                Ok(Some((c, n))) => {
                    let need = if c == u32::MAX { 0 } else if c > 0xffff { 2 } else { 1 };
                    if need == 2 && o + 1 == out.len() { out[o] = (0xd7c0 + (c >> 10)) as u16; self.over = 0xdc00 | (c & 0x3ff) as u16; self.pend.clear(); return (OVERFLOW, i + n - held, o + 1, 0); }
                    if o + need > out.len() { return (OVERFLOW, i, o, 0); }
                    if need == 1 { out[o] = c as u16; } else if need == 2 { out[o] = (0xd7c0 + (c >> 10)) as u16; out[o + 1] = 0xdc00 | (c & 0x3ff) as u16; }
                    o += need; i += n - held; self.pend.clear();
                }
                Ok(None) if !flush => { self.pend.extend_from_slice(&src[i..]); return (0, src.len(), o, 0); }
                e => {
                    let (n, code) = match e { Err(x) => x, _ => (view.len(), TRUNCATED) };
                    let act = if code == INVALID { self.on_bad.1 } else { self.on_bad.0 };
                    if act == 2 { if o + self.sub.len() > out.len() { return (OVERFLOW, i, o, 0); } out[o..o + self.sub.len()].copy_from_slice(&self.sub); o += self.sub.len(); }
                    i = (i + n).saturating_sub(held).max(i);
                    self.pend.clear();
                    if act == 0 { return (code, i, o, n); }
                }
            }
        }
    }
    fn decode_multi(&mut self, k: usize, src: &[u8], out: &mut [u16], flush: bool) -> (u64, usize, usize, usize) {
        let d = self.dec.get_or_insert_with(|| MULTI[k].new_decoder_without_bom_handling());
        let (mut i, mut o) = (0, 0);
        loop {
            let (r, n, w) = d.decode_to_utf16_without_replacement(&src[i..], &mut out[o..], flush);
            i += n; o += w;
            match r {
                er::DecoderResult::InputEmpty => { if flush { self.dec = None; } return (0, i, o, 0); }
                er::DecoderResult::OutputFull => return (OVERFLOW, i, o, 0),
                er::DecoderResult::Malformed(n, after) => {
                    if self.on_bad.0 == 2 { if o < out.len() { out[o] = self.sub[0]; o += 1; } continue; }
                    if self.on_bad.0 == 1 { continue; }
                    return (ILLEGAL, i.saturating_sub(after as usize), o, n as usize);
                }
            }
        }
    }
    fn put(&mut self, c: u32, b: &mut Vec<u8>) -> bool {
        b.clear();
        match self.kind {
            Kind::Ascii => { if c > 127 { return false; } b.push(c as u8); }
            Kind::Latin1 => { if c > 255 { return false; } b.push(c as u8); }
            Kind::Utf8 => { let mut x = [0; 4]; b.extend_from_slice(char::from_u32(c).unwrap().encode_utf8(&mut x).as_bytes()); }
            Kind::Utf16(o, bom) => {
                if bom && !self.bom_done { b.extend([0xfe, 0xff]); }
                let mut x = [0; 2];
                for w in char::from_u32(c).unwrap().encode_utf16(&mut x) { b.extend(if o == Some(true) { w.to_le_bytes() } else { w.to_be_bytes() }); }
            }
            Kind::Utf32(o) => { if o.is_none() && !self.bom_done { b.extend([0xff, 0xfe, 0, 0]); } b.extend(if o == Some(false) { c.to_be_bytes() } else { c.to_le_bytes() }); }
            Kind::Table(i) => { if c < 128 { b.push(c as u8); return true; } if c > 0xffff { return false; } match byte_table(i)[128..].iter().position(|&x| x as u32 == c && c != 0xfffd) { Some(p) => b.push(p as u8 + 128), None => return false } }
            Kind::Multi(i) => { let mut x = [0; 4]; let (r, _, bad) = MULTI[i].encode(char::from_u32(c).unwrap().encode_utf8(&mut x)); if bad { return false; } b.extend_from_slice(&r); }
        }
        true
    }
    fn encode(&mut self, src: &[u16], out: &mut [u8], flush: bool) -> (u64, usize, usize, usize) {
        let (mut i, mut o) = (0, 0);
        let mut b = Vec::with_capacity(8);
        loop {
            if self.high == 0 && matches!(self.kind, Kind::Utf8 | Kind::Ascii | Kind::Latin1 | Kind::Table(_)) { while i < src.len() && o < out.len() && src[i] < 128 { out[o] = src[i] as u8; i += 1; o += 1; } }
            if i >= src.len() && (self.high == 0 || !flush) { return (0, i, o, 0); }
            let held = (self.high != 0) as usize;
            let c = if held == 1 { self.high } else { src[i] } as u32;
            let low = if held == 1 { src.get(i) } else { src.get(i + 1) };
            let (r, n, code): (Option<u32>, usize, u64) = match c {
                0xd800..=0xdbff => match low { Some(&l) if (0xdc00..0xe000).contains(&l) => (Some(0x10000 + ((c - 0xd800) << 10) + l as u32 - 0xdc00), 2, 0), Some(_) => (None, 1, ILLEGAL), None if flush => (None, 1, TRUNCATED), None => { self.high = c as u16; return (0, src.len(), o, 0); } },
                0xdc00..=0xdfff => (None, 1, ILLEGAL),
                _ => (Some(c), 1, 0),
            };
            let good = r.is_some_and(|c| self.put(c, &mut b));
            let code = if good { 0 } else if code == 0 { INVALID } else { code };
            let act = if code == INVALID { self.on_bad.1 } else { self.on_bad.0 };
            if !good { b.clear(); if act == 2 { b.extend_from_slice(&self.sub_bytes); } }
            if o + b.len() > out.len() { return (OVERFLOW, i, o, 0); }
            out[o..o + b.len()].copy_from_slice(&b);
            o += b.len();
            if good { self.bom_done = true; }
            i += n - held;
            self.high = 0;
            if !good && act == 0 { return (code, i, o, n); }
        }
    }
}
fn charset(t: &mut Thread, e: &Enc) -> R<Ref> {
    let n = t.string(e.name)?;
    let al = t.string_array(&e.alias.iter().map(|s| s.to_string()).collect::<Vec<_>>())?;
    new_with(t, "Lcom/android/icu/charset/CharsetICU;", "(Ljava/lang/String;Ljava/lang/String;[Ljava/lang/String;)V", &[n, n, al])
}

static DEFAULT: Mutex<String> = Mutex::new(String::new());

const MAIN: Table = &[
    ("Lcom/android/icu/util/Icu4cMetadata;->getIcuVersion()Ljava/lang/String;", |t, _| Ok(t.string("66.1")? as u64)),
    ("Lcom/android/icu/util/Icu4cMetadata;->getUnicodeVersion()Ljava/lang/String;", |t, _| Ok(t.string("13.0")? as u64)),
    ("Lcom/android/icu/util/Icu4cMetadata;->getCldrVersion()Ljava/lang/String;", |t, _| Ok(t.string("36.1")? as u64)),
    ("Lcom/android/icu/util/Icu4cMetadata;->getTzdbVersion()Ljava/lang/String;", |t, _| Ok(t.string("2021a")? as u64)),
    ("Lcom/android/icu/util/CaseMapperNative;->toLowerCase(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;", |t, a| case(t, a, false)),
    ("Lcom/android/icu/util/CaseMapperNative;->toUpperCase(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;", |t, a| case(t, a, true)),
    ("Llibcore/icu/ICU;->setDefaultLocale(Ljava/lang/String;)V", |_, a| { *DEFAULT.lock().unwrap() = text(a.r(0)); Ok(0) }),
    ("Llibcore/icu/ICU;->getDefaultLocale()Ljava/lang/String;", |t, _| { let s = DEFAULT.lock().unwrap().clone(); Ok(t.string(&s)? as u64) }),

    ("Ljava/lang/Character;->digitImpl(II)I", |_, a| Ok(digit(a.r(0), a.i(1)) as u64)),
    ("Ljava/lang/Character;->getDirectionalityImpl(I)B", |_, a| Ok(direction(a.r(0)) as u64)),
    ("Ljava/lang/Character;->getNumericValueImpl(I)I", |_, a| Ok(numeric(a.r(0)) as u64)),
    ("Ljava/lang/Character;->getTypeImpl(I)I", |_, a| Ok(java_type(a.r(0)))),
    ("Ljava/lang/Character;->isAlphabeticImpl(I)Z", |_, a| Ok(u().binary(a.r(0), ALPHA) as u64)),
    ("Ljava/lang/Character;->isDefinedImpl(I)Z", |_, a| Ok(u().defined(a.r(0)) as u64)),
    ("Ljava/lang/Character;->isDigitImpl(I)Z", |_, a| Ok((u().category(a.r(0)) == ND) as u64)),
    ("Ljava/lang/Character;->isIdentifierIgnorableImpl(I)Z", |_, a| Ok(ignorable(a.r(0)) as u64)),
    ("Ljava/lang/Character;->isIdeographicImpl(I)Z", |_, a| Ok(u().binary(a.r(0), IDEO) as u64)),
    ("Ljava/lang/Character;->isLetterImpl(I)Z", |_, a| Ok(letter(a.r(0)) as u64)),
    ("Ljava/lang/Character;->isLetterOrDigitImpl(I)Z", |_, a| Ok((letter(a.r(0)) || u().category(a.r(0)) == ND) as u64)),
    ("Ljava/lang/Character;->isLowerCaseImpl(I)Z", |_, a| Ok((u().category(a.r(0)) == LL) as u64)),
    ("Ljava/lang/Character;->isUpperCaseImpl(I)Z", |_, a| Ok((u().category(a.r(0)) == LU) as u64)),
    ("Ljava/lang/Character;->isTitleCaseImpl(I)Z", |_, a| Ok((u().category(a.r(0)) == LT) as u64)),
    ("Ljava/lang/Character;->isMirroredImpl(I)Z", |_, a| Ok(u().mirrored(a.r(0)) as u64)),
    ("Ljava/lang/Character;->isSpaceCharImpl(I)Z", |_, a| Ok(matches!(u().category(a.r(0)), ZS | ZL | ZP) as u64)),
    ("Ljava/lang/Character;->isWhitespaceImpl(I)Z", |_, a| Ok(java_whitespace(a.r(0)) as u64)),
    ("Ljava/lang/Character;->isUnicodeIdentifierStartImpl(I)Z", |_, a| Ok(id_start(a.r(0)) as u64)),
    ("Ljava/lang/Character;->isUnicodeIdentifierPartImpl(I)Z", |_, a| Ok((id_start(a.r(0)) || matches!(u().category(a.r(0)), ND | MN | MC | PC) || ignorable(a.r(0))) as u64)),
    ("Ljava/lang/Character;->toLowerCaseImpl(I)I", |_, a| Ok(u().lower(a.r(0)) as u64)),
    ("Ljava/lang/Character;->toUpperCaseImpl(I)I", |_, a| Ok(u().upper(a.r(0)) as u64)),
    ("Ljava/lang/Character;->toTitleCaseImpl(I)I", |_, a| Ok(u().title(a.r(0)) as u64)),

    ("Lcom/android/icu/charset/NativeConverter;->charsetForName(Ljava/lang/String;)Ljava/nio/charset/Charset;", |t, a| { if a.r(0) == 0 { return Ok(0); } match encoding(&text(a.r(0))) { Some(e) => Ok(charset(t, e)? as u64), None => Ok(0) } }),
    ("Lcom/android/icu/charset/NativeConverter;->getAvailableCharsetNames()[Ljava/lang/String;", |t, _| Ok(t.string_array(&ENCS.iter().map(|e| e.name.to_string()).collect::<Vec<_>>())? as u64)),
    ("Lcom/android/icu/charset/NativeConverter;->openConverter(Ljava/lang/String;)J", |t, a| match encoding(&text(a.r(0))) { Some(e) => Ok(Box::into_raw(Box::new(Conv::new((e.kind)()))) as u64), None => Err(t.throw("Ljava/nio/charset/UnsupportedCharsetException;", &text(a.r(0)))) }),
    ("Lcom/android/icu/charset/NativeConverter;->closeConverter(J)V", |_, a| { free_conv(a.j(0) as usize); Ok(0) }),
    ("Lcom/android/icu/charset/NativeConverter;->getNativeFinalizer()J", |_, _| Ok(free_conv as usize as u64)),
    ("Lcom/android/icu/charset/NativeConverter;->contains(Ljava/lang/String;Ljava/lang/String;)Z", |_, a| {
        let (Some(x), Some(y)) = (encoding(&text(a.r(0))), encoding(&text(a.r(1)))) else { return Ok(0) };
        Ok((matches!((x.kind)(), Kind::Utf8 | Kind::Utf16(..) | Kind::Utf32(_) | Kind::Multi(1)) || x.name == y.name || (y.kind)() == Kind::Ascii) as u64)
    }),
    ("Lcom/android/icu/charset/NativeConverter;->resetByteToChar(J)V", |_, a| { if a.j(0) != 0 { conv(a.j(0)).reset_dec(); } Ok(0) }),
    ("Lcom/android/icu/charset/NativeConverter;->resetCharToByte(J)V", |_, a| { if a.j(0) != 0 { conv(a.j(0)).reset_enc(); } Ok(0) }),
    ("Lcom/android/icu/charset/NativeConverter;->getMaxBytesPerChar(J)I", |_, a| Ok(match conv(a.j(0)).kind { Kind::Utf8 => 3, Kind::Utf16(None, _) => 2, Kind::Utf16(..) => 2, Kind::Utf32(_) => 4, Kind::Multi(1) => 4, Kind::Multi(4) => 3, Kind::Multi(6) => 6, Kind::Multi(_) => 2, _ => 1 })),
    ("Lcom/android/icu/charset/NativeConverter;->getAveBytesPerChar(J)F", |_, a| Ok(match conv(a.j(0)).kind { Kind::Utf8 => 2.0f32, Kind::Utf16(..) => 2.0, Kind::Utf32(_) => 4.0, Kind::Multi(_) => 1.5, _ => 1.0 }.to_bits() as u64)),
    ("Lcom/android/icu/charset/NativeConverter;->getAveCharsPerByte(J)F", |_, a| Ok(match conv(a.j(0)).kind { Kind::Utf8 => 1.0f32 / 3.0, Kind::Utf16(..) => 0.5, Kind::Utf32(_) => 0.25, Kind::Multi(_) => 0.5, _ => 1.0 }.to_bits() as u64)),
    ("Lcom/android/icu/charset/NativeConverter;->getSubstitutionBytes(J)[B", |t, a| Ok(t.new_bytes(&conv(a.j(0)).sub_bytes)? as u64)),
    ("Lcom/android/icu/charset/NativeConverter;->setCallbackDecode(JIILjava/lang/String;)V", |_, a| { let c = conv(a.j(0)); c.on_bad = (a.i(2), a.i(3)); if a.r(4) != 0 { c.sub = chars(a.r(4)); } Ok(0) }),
    ("Lcom/android/icu/charset/NativeConverter;->setCallbackEncode(JII[B)V", |_, a| { let c = conv(a.j(0)); c.on_bad = (a.i(2), a.i(3)); if a.r(4) != 0 { c.sub_bytes = array::<u8>(a.r(4)).to_vec(); } Ok(0) }),
    ("Lcom/android/icu/charset/NativeConverter;->decode(J[BI[CI[IZ)I", |_, a| {
        let d = array_mut::<i32>(a.r(6));
        let (r, i, o, bad) = conv(a.j(0)).decode(&array::<u8>(a.r(2))[d[0] as usize..a.u(3)], &mut array_mut::<u16>(a.r(4))[d[1] as usize..a.u(5)], a.b(7));
        d[0] = i as i32; d[1] = o as i32; d[2] = bad as i32;
        Ok(r)
    }),
    ("Lcom/android/icu/charset/NativeConverter;->encode(J[CI[BI[IZ)I", |_, a| {
        let d = array_mut::<i32>(a.r(6));
        let (r, i, o, bad) = conv(a.j(0)).encode(&array::<u16>(a.r(2))[d[0] as usize..a.u(3)], &mut array_mut::<u8>(a.r(4))[d[1] as usize..a.u(5)], a.b(7));
        d[0] = i as i32; d[1] += o as i32; // здесь, в отличие от разбора, ждут место от начала массива
        d[2] = bad as i32;
        Ok(r)
    }),
    ("Llibcore/icu/ICU;->initNative()V", nop),
];
fn id_start(c: u32) -> bool { letter(c) || u().category(c) == NL }
pub static TABLE: Table = MAIN;
