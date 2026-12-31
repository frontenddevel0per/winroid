//! Системные библиотеки для нативного кода, собранные на лету: каждая функция — переход к нам (`svc #номер`).
//! Плюс маленькая программа, с которой `linker64` начинает работу.
use std::collections::HashMap;

#[derive(Default)]
pub struct Lib<'a> { pub name: &'a str, pub needed: &'a [&'a str], pub funcs: Vec<(&'a str, u32)>, pub data: Vec<&'a str>, pub imports: &'a [&'a str] }
/// Смещения внутри программы запуска.
pub struct Exe { pub bytes: Vec<u8>, pub park: u64, pub ret: u64, pub got: u64, pub phdr: u64, pub phnum: u64, pub entry: u64 }

fn hash(s: &str) -> u32 { s.bytes().fold(0u32, |h, c| { let h = (h << 4).wrapping_add(c as u32); let g = h & 0xf0000000; (h ^ g >> 24) & !g }) }
fn w16(b: &mut Vec<u8>, v: u16) { b.extend(v.to_le_bytes()) }
fn w32(b: &mut Vec<u8>, v: u32) { b.extend(v.to_le_bytes()) }
fn w64(b: &mut Vec<u8>, v: u64) { b.extend(v.to_le_bytes()) }
fn pad(b: &mut Vec<u8>, a: usize) { while b.len() % a != 0 { b.push(0) } }

pub fn library(l: &Lib) -> Vec<u8> { build(l, false).bytes }
pub fn program(needed: &[&str], imports: &[&str]) -> Exe { build(&Lib { name: "", needed, imports, ..Default::default() }, true) }

fn build(l: &Lib, exe: bool) -> Exe {
    let mut str_ = vec![0u8]; let mut at = HashMap::new();
    let mut intern = |s: &str| -> u32 { *at.entry(s.to_string()).or_insert_with(|| { let o = str_.len() as u32; str_.extend(s.bytes()); str_.push(0); o }) };
    let interp = "/system/bin/linker64\0";
    let needed: Vec<u32> = l.needed.iter().map(|n| intern(n)).collect(); let soname = intern(l.name);
    let n = 1 + l.imports.len() + l.funcs.len() + l.data.len(); let names: Vec<u32> = l.imports.iter().chain(l.funcs.iter().map(|f| &f.0)).chain(&l.data).map(|s| intern(s)).collect();
    let phnum = 3 + exe as u64 * 2;
    let phdr = 64u64; let interp_at = phdr + phnum * 56; let dynsym = (interp_at + interp.len() as u64).next_multiple_of(8); let hash_at = dynsym + n as u64 * 24; let buckets = (n / 2).max(1);
    let str_at = hash_at + (2 + buckets + n) as u64 * 4; let rela = (str_at + str_.len() as u64).next_multiple_of(8); let code = rela + l.imports.len() as u64 * 24;
    let code_len = if exe { 64 } else { l.funcs.len() as u64 * 8 }; let text_end = code + code_len;
    let data = text_end.next_multiple_of(4096); let got = data; let vars = got + l.imports.len() as u64 * 8 + 32; let dynamic = vars + l.data.len() as u64 * 8; let dyn_len = (needed.len() as u64 + 11) * 16; let end = dynamic + dyn_len;
    let shdr = end; let mut b = vec![];
    b.extend([0x7f, b'E', b'L', b'F', 2, 1, 1, 0]); w64(&mut b, 0); w16(&mut b, 3); w16(&mut b, 183); w32(&mut b, 1); w64(&mut b, if exe { code } else { 0 }); w64(&mut b, phdr); w64(&mut b, shdr); w32(&mut b, 0);
    for v in [64, 56, phnum as u16, 64, 3, 2] { w16(&mut b, v) }
    let mut ph = |ty: u32, fl: u32, a: u64, len: u64, al: u64| { w32(&mut b, ty); w32(&mut b, fl); for v in [a, a, a, len, len, al] { w64(&mut b, v) } };
    if exe { ph(6, 4, phdr, phnum * 56, 8); ph(3, 4, interp_at, interp.len() as u64, 1); }
    ph(1, 5, 0, text_end, 4096); ph(1, 6, data, end - data, 4096); ph(2, 6, dynamic, dyn_len, 8);
    b.extend(interp.bytes()); pad(&mut b, 8); assert_eq!(b.len() as u64, dynsym);
    b.extend([0; 24]);
    for (k, nm) in names.iter().enumerate() {
        let (ni, nf) = (l.imports.len(), l.funcs.len());
        let (info, sh, v, sz) = if k < ni { (0x12u8, 0u16, 0, 0) } else if k < ni + nf { (0x12, 1, code + (k - ni) as u64 * 8, 8) } else { (0x11, 1, vars + (k - ni - nf) as u64 * 8, 8) };
        w32(&mut b, *nm); b.push(info); b.push(0); w16(&mut b, sh); w64(&mut b, v); w64(&mut b, sz);
    }
    let all: Vec<&str> = l.imports.iter().copied().chain(l.funcs.iter().map(|f| f.0)).chain(l.data.iter().copied()).collect();
    let (mut bk, mut ch) = (vec![0u32; buckets], vec![0u32; n]);
    for (k, s) in all.iter().enumerate() { let h = hash(s) as usize % buckets; ch[k + 1] = bk[h]; bk[h] = k as u32 + 1; }
    w32(&mut b, buckets as u32); w32(&mut b, n as u32); for v in bk.iter().chain(&ch) { w32(&mut b, *v) }
    b.extend(&str_); pad(&mut b, 8); assert_eq!(b.len() as u64, rela);
    for k in 0..l.imports.len() as u64 { w64(&mut b, got + k * 8); w64(&mut b, (k + 1) << 32 | 1025); w64(&mut b, 0); }
    if exe {
        let adr = |rd: u32, from: u64, to: u64| { let o = (to as i64 - from as i64) as u32; (o & 3) << 29 | 0x10 << 24 | (o >> 2 & 0x7ffff) << 5 | rd };
        // _start: __libc_init(sp, 0, main, структуры); main и park — остановиться и ждать, когда позовём; ret — конец вызова
        for v in [0x910003e0, 0xd2800001, adr(2, code + 8, code + 32), adr(3, code + 12, got + l.imports.len() as u64 * 8), adr(16, code + 16, got), 0xf9400210, 0xd61f0200, 0xd503201f, 0xd4000021, 0xd65f03c0, 0xd4000021, 0xd65f03c0, 0xd4000041] { w32(&mut b, v) }
    } else { for f in &l.funcs { w32(&mut b, 0xd4000001 | f.1 << 5); w32(&mut b, 0xd65f03c0); } }
    b.resize(dynamic as usize, 0);
    let mut tag = |t: u64, v: u64| { w64(&mut b, t); w64(&mut b, v) };
    for x in needed { tag(1, x as u64) } if !exe { tag(14, soname as u64) }
    tag(4, hash_at); tag(5, str_at); tag(6, dynsym); tag(10, str_.len() as u64); tag(11, 24);
    if !l.imports.is_empty() { tag(7, rela); tag(8, l.imports.len() as u64 * 24); tag(9, 24); }
    b.resize(end as usize, 0);
    b.extend([0; 64]);
    for (ty, a, len, link, ent) in [(6u32, dynamic, dyn_len, 2u32, 16u64), (3, str_at, str_.len() as u64, 0, 0)] { w32(&mut b, 0); w32(&mut b, ty); w64(&mut b, 2); w64(&mut b, a); w64(&mut b, a); w64(&mut b, len); w32(&mut b, link); w32(&mut b, 0); w64(&mut b, 8); w64(&mut b, ent); }
    Exe { bytes: b, park: code + 40, ret: code + 48, got, phdr, phnum, entry: code }
}

/// /dev/__properties__ — одна область со всеми свойствами (так bionic читает «старый» формат).
pub fn properties(v: &[(String, String)]) -> Vec<u8> {
    // узел: namelen, prop, left, right, children, имя; дерево по частям имени, внутри части — двоичное (короче — левее)
    let mut d: Vec<u8> = vec![0; 20];
    d.extend([0; 4]);
    let put = |d: &mut Vec<u8>, at: usize, v: u32| d[at..at + 4].copy_from_slice(&v.to_le_bytes()); let get = |d: &Vec<u8>, at: usize| u32::from_le_bytes(d[at..at + 4].try_into().unwrap());
    for (k, val) in v {
        if k.is_empty() { continue }
        let mut node = 0usize;
        for part in k.split('.') {
            let mut slot = node + 16; // children
            loop {
                let next = get(&d, slot) as usize;
                if next == 0 {
                    let at = d.len(); w32(&mut d, part.len() as u32); for _ in 0..4 { w32(&mut d, 0) } d.extend(part.bytes()); d.push(0); pad(&mut d, 4);
                    put(&mut d, slot, at as u32); node = at; break;
                }
                let len = get(&d, next) as usize; let name = &d[next + 20..next + 20 + len];
                match part.len().cmp(&len).then_with(|| part.as_bytes().cmp(name)) { std::cmp::Ordering::Equal => { node = next; break } std::cmp::Ordering::Less => slot = next + 8, _ => slot = next + 12 }
            }
        }
        if get(&d, node + 4) != 0 { continue }
        // длинное значение (больше 91 байта) — отдельно, в самом свойстве — смещение до него
        let at = d.len(); let long = val.len() > 91; w32(&mut d, if long { 1 << 16 } else { (val.len() as u32) << 24 });
        let mut body = [0u8; 92]; if !long { body[..val.len()].copy_from_slice(val.as_bytes()); } else { let m = b"Must use __system_property_read_callback() to read"; body[..m.len()].copy_from_slice(m); }
        d.extend(body); d.extend(k.bytes()); d.push(0); pad(&mut d, 4);
        if long { let o = (d.len() - at) as u32; put(&mut d, at + 4 + 56, o); d.extend(val.bytes()); d.push(0); pad(&mut d, 4); }
        put(&mut d, node + 4, at as u32);
    }
    let mut b = vec![]; w32(&mut b, d.len() as u32); w32(&mut b, 0); w32(&mut b, 0x504f5250); w32(&mut b, 0xfc6ed0ab); b.extend([0; 112]); b.extend(d); let n = b.len().next_multiple_of(4096).max(128 << 10); b.resize(n, 0); b
}
