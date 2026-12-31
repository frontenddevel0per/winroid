//! Транслятор против интерпретатора: случайные участки кода, итог (регистры, флаги, память) обязан совпасть.
//! Сам интерпретатор сверен с железом (`verify.rs`).
use super::{cpu::{flags, Cpu, Ev}, jit};
use std::collections::BTreeMap;

struct Rng(u64);
impl Rng { fn n(&mut self) -> u64 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; self.0.wrapping_mul(0x9e3779b97f4a7c15) } fn k(&mut self, n: u64) -> u32 { ((self.n() >> 32) % n) as u32 } }
fn value(r: &mut Rng) -> u64 {
    let x = r.n();
    match x % 12 { 0 => 0, 1 => !0, 2 => 1 << 63, 3 => i64::MAX as u64, 4 => (x >> 32) & 0xff, 5 => (((x >> 32) as i32 as f32) / 7.0).to_bits() as u64 * 0x1_0000_0001, 6 => ((x as i32 as f64) / 77.0).to_bits(), 7 => 0x7ff8000000000000 | x >> 60,
        8 => [0x7f800000u64, 0xffc00001, 0x7f800001, 0x3f800000, 0x80000000, 0x4f000000][(x >> 40) as usize % 6], 9 => 0x8000_8000_8000_8000, 10 => (x >> 58) * 0x0101010101010101, _ => r.n() }
}
/// Инструкция без переходов; x20 — адрес буфера, x21 — небольшой номер.
fn pick(r: &mut Rng) -> u32 {
    let x = r.n(); let mut i = x as u32; let reg = |r: &mut Rng| if r.k(9) == 0 { 31 } else { r.k(16) };
    loop {
        i = i.rotate_left(7) ^ r.n() as u32;
        let set = |i: u32, at: u32, v: u32| i & !(31 << at) | v << at;
        match r.k(8) {
            0 | 1 => { i = i & !(0xf << 25) | (8 | r.k(2)) << 25; if i >> 24 & 31 == 16 { continue } i = set(set(i, 0, reg(r)), 5, reg(r)); if i >> 23 & 7 == 7 { i = set(i, 16, reg(r)) } }
            2 | 3 => { i = i & !(0xf << 25) | [5, 13][r.k(2) as usize] << 25; if r.k(3) == 0 { i = i & !(0x1f << 24) | 0x1a << 24; if r.k(2) == 0 { i = i & !(0xf80000) | 0xc0 << 16 & 0xff0000; if i >> 30 & 1 == 1 { i = set(i, 16, 0) } } } i = set(set(set(i, 0, reg(r)), 5, reg(r)), 16, if i >> 21 & 7 == 6 && i >> 30 & 1 == 1 && i >> 28 & 1 == 1 { 0 } else { reg(r) }); if i >> 24 & 31 == 0x1b { i = set(i, 10, reg(r)) } }
            4 | 5 => { i = i & !(0xf << 25) | [7, 15][r.k(2) as usize] << 25; match r.k(6) { 0 => i = i & !(0xdf << 24) | 0x1e << 24 | 1 << 21, 1 => i = i & 0x7fffffff | 1 << 10, 2 => { i = i & 0x7fffffff; i = i & !(0x1f << 17) | 0x10 << 17; i = i & !(3 << 10) | 2 << 10 } _ => i &= 0x7fffffff } if i >> 24 & 0x5f == 0x1e && i >> 10 & 63 == 0 { i = set(set(i, 0, reg(r)), 5, reg(r)); if r.k(2) == 0 { i = i & !(0x18ffff & 0x180000) | [0, 3][r.k(2) as usize] << 19 } } if i >> 24 & 0x1f == 0xe && i >> 21 & 7 == 0 { i = set(set(i, 0, reg(r)), 5, reg(r)) } }
            _ => {
                // память
                i = match r.k(7) {
                    6 => match r.k(5) { 0 => 0x885ffc00 | i & 0x40000000, 1 => 0x8800fc00 | i & 0x40000000 | r.k(16) << 16, 2 => 0x88a0fc00 | i & 0x40000000 | reg(r) << 16, 3 => 0xb8200000 | i & 0x40c08000 | reg(r) << 16, _ => { return if r.k(2) == 0 { 0xd50b7434 } else { 0xd53b00e0 | r.k(16) } } },
                    0 => 0x28000000 | i & 0xc5c00000 | r.k(128) << 15 | reg(r) << 10, // пары
                    1 => 0x39000000 | i & 0xc4c00000 | r.k(40) << 10,
                    2 => 0x38000000 | i & 0xc4dffc00,
                    3 => 0x38200800 | i & 0xc4c0f000 | [21u32, 31][r.k(2) as usize] << 16,
                    4 => 0x0c000000 | i & 0x40dfec00 | [31u32, 0][r.k(2) as usize] << 16 & 0x1f0000,
                    _ => if r.k(2) == 0 { 0x0d000000 | i & 0x40dffc00 | 31 << 16 } else { 0x089ffc00 | i & 0xc0400000 },
                }; i = set(set(i, 5, 20), 0, reg(r)); if i >> 24 & 0xbf == 0x0c && i >> 23 & 1 == 1 { i = set(i, 16, 31) }
                if i >> 27 & 7 == 5 && i >> 10 & 31 == i & 31 { continue }
            }
        }
        return i
    }
}

#[test]
fn against_interpreter() {
    let mut r = Rng(std::env::var("ARM_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(0x7654321)); let n: u64 = std::env::var("ARM_N").ok().and_then(|s| s.parse().ok()).unwrap_or(300_000);
    let code = crate::os::reserve(1 << 20); crate::os::commit(code, 1 << 20); let page = code as *mut u32; let table = jit::Table::new();
    let mut mem = vec![0u128; 1024]; let mid = mem.as_mut_ptr() as u64 + 8192; let (mut bad, mut count): (BTreeMap<u32, (u32, String)>, u64) = (BTreeMap::new(), 0); let mut at = 0usize;
    for _ in 0..n {
        let len = 1 + r.k(6) as usize; if at + 40 > 1 << 18 { jit::changed(code as u64, 1 << 20); at = 0; } let start = unsafe { page.add(at) }; at += len + 4;
        let mut a = Cpu::default(); for k in 0..32 { a.x[k] = value(&mut r); a.v[k] = value(&mut r) as u128 | (value(&mut r) as u128) << 64; } a.nzcv = flags(r.k(16)); a.x[31] &= !15; a.x[21] = r.k(24) as u64; a.tpidr = r.n();
        let fill: Vec<u64> = (0..64).map(|_| value(&mut r)).collect(); let set = |m: &mut Vec<u128>| for (k, x) in m.iter_mut().enumerate() { *x = fill[k % 64] as u128 | (fill[(k * 7 + 1) % 64] as u128) << 64; };
        set(&mut mem); a.x[20] = mid; let zero = a.clone(); let mut list = vec![];
        // подобрать инструкции, которые понимает интерпретатор, и сразу их выполнить
        while list.len() < len {
            let i = pick(&mut r); let k = list.len(); a.pc = unsafe { start.add(k) } as u64; let keep = a.clone(); let e = a.exec(i);
            if e == Ev::Undef { a = keep; continue } if e != Ev::Next { a = keep; continue }
            // адрес буфера и номер портить нельзя
            if a.x[21] != zero.x[21] || a.x[20].wrapping_sub(mid - 2048) > 4096 { a = keep; continue }
            list.push(i); if list.len() < len && r.k(5) == 0 { let c = r.k(16); let j = 0x54000040 | c; let ok = a.cond(c); list.push(j); if list.len() < len { let i = pick(&mut r); let mut t = a.clone(); t.pc = unsafe { start.add(list.len()) } as u64;
                if t.exec(i) != Ev::Next || t.x[21] != zero.x[21] || t.x[20].wrapping_sub(mid - 2048) > 4096 || i >> 27 & 1 == 1 && i >> 25 & 1 == 0 { list.pop(); continue } list.push(i); if !ok { a = t } } else { list.pop(); } }
        }
        let want: Vec<u128> = mem.clone(); // повторить с тем же началом
        for (k, i) in list.iter().chain(&[0xd4000001u32, 0xd4000001, 0xd4000001]).enumerate() { unsafe { *start.add(k) = *i } }
        // уже после выбора: чистый прогон интерпретатором (пробы выше могли писать в память)
        let run = |c: &mut Cpu| loop { let i = unsafe { *(c.pc as *const u32) }; match c.exec(i) { Ev::Next => c.pc += 4, Ev::Jump => {} _ => break } };
        let _ = want; set(&mut mem); let mut c = zero.clone(); c.pc = start as u64; run(&mut c); let want = mem.clone();
        set(&mut mem); let mut h = zero.clone(); h.pc = start as u64; assert!(jit::run(&mut h, &table)); count += 1;
        let mut d = String::new(); if h.pc != c.pc { d += &format!(" pc {:x} надо {:x}", h.pc, c.pc); }
        for k in 0..32 { if h.x[k] != c.x[k] { d += &format!(" x{k}: {:x} надо {:x}", h.x[k], c.x[k]); } } for k in 0..32 { if h.v[k] != c.v[k] { d += &format!(" v{k}: {:032x} надо {:032x}", h.v[k], c.v[k]); } }
        if list.iter().any(|_| true) && h.arm_flags() != c.arm_flags() { d += &format!(" nzcv {:x} надо {:x}", h.arm_flags() >> 28, c.arm_flags() >> 28); } if h.fpsr != c.fpsr { d += " fpsr"; }
        if let Some(k) = (0..mem.len()).find(|k| mem[*k] != want[*k]) { d += &format!(" память {:+}: {:032x} надо {:032x}", k as i64 * 16 - 8192, mem[k], want[k]); }
        if !d.is_empty() { let key = if len == 1 { list[0] & 0x3fe0fc00 } else { 0xffffffff }; bad.entry(key).or_insert((0, format!("{:08x?}{d}", list))).0 += 1; }
    }
    println!("проверено {count}, неверных видов {}", bad.len()); for (k, (n, s)) in bad.iter().take(60) { println!("  {k:08x} ×{n} {s}"); }
    assert!(bad.is_empty());
}
