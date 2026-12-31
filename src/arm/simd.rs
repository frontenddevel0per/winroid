//! Плавающая точка и NEON.
use super::cpu::{Cpu, Ev, Ev::*};

#[inline(always)] fn b(i: u32, hi: u32, lo: u32) -> u32 { (i >> lo) & ((1u32 << (hi - lo + 1)) - 1) }
#[inline(always)] fn bit(i: u32, n: u32) -> bool { i >> n & 1 != 0 }
#[inline(always)] fn ones(n: u32) -> u64 { if n >= 64 { !0 } else { (1u64 << n) - 1 } }
#[inline(always)] fn sx(x: u64, n: u32) -> i64 { ((x << (64 - n)) as i64) >> (64 - n) }
/// Элемент i размера 8<<z
#[inline(always)] fn el(v: u128, z: u32, i: u32) -> u64 { (v >> (i * (8 << z))) as u64 & ones(8 << z) }
#[inline(always)] fn put(z: u32, i: u32, x: u64) -> u128 { ((x & ones(8 << z)) as u128) << (i * (8 << z)) }
#[inline(always)] fn cnt(q: bool, z: u32) -> u32 { (if q { 16 } else { 8 }) >> z }
#[inline(always)] fn map(n: u32, z: u32, mut f: impl FnMut(u32) -> u64) -> u128 { let mut r = 0; for i in 0..n { r |= put(z, i, f(i)); } r }
fn t(c: bool) -> u64 { if c { !0 } else { 0 } }

impl Cpu {
    fn qc(&mut self) { self.fpsr |= 1 << 27; }
    /// Насыщение: x — точное значение, s — знаковый ли результат.
    fn sat(&mut self, x: i128, n: u32, s: bool) -> u64 {
        let (lo, hi) = if s { (-(1i128 << (n - 1)), (1i128 << (n - 1)) - 1) } else { (0, (1i128 << n) - 1) };
        if x < lo { self.qc(); lo as u64 } else if x > hi { self.qc(); hi as u64 } else { x as u64 }
    }
}
fn wide(x: u64, n: u32, uns: bool) -> i128 { if uns { (x & ones(n)) as i128 } else { sx(x, n) as i128 } }

// ---- числа ----
trait Fl: Copy + PartialOrd {
    const Z: u32;
    fn of(b: u64) -> Self; fn bits(self) -> u64; fn d(self) -> f64;
    fn add(self, o: Self) -> Self; fn sub(self, o: Self) -> Self; fn mul(self, o: Self) -> Self; fn div(self, o: Self) -> Self;
    fn fma(self, m: Self, a: Self) -> Self; fn sqrt(self) -> Self; fn rnd(self, m: u32) -> Self; fn nan(self) -> bool;
    fn i(x: i128) -> Self;
}
macro_rules! fl { ($t:ident, $b:ident, $z:expr) => { impl Fl for $t {
    const Z: u32 = $z;
    fn of(b: u64) -> $t { $t::from_bits(b as $b) } fn bits(self) -> u64 { self.to_bits() as u64 } fn d(self) -> f64 { self as f64 }
    fn add(self, o: $t) -> $t { nan2(self, o, self + o) } fn sub(self, o: $t) -> $t { nan2(self, o, self - o) }
    fn mul(self, o: $t) -> $t { nan2(self, o, self * o) } fn div(self, o: $t) -> $t { nan2(self, o, self / o) }
    fn fma(self, m: $t, a: $t) -> $t { let r = self.mul_add(m, a); if r.is_nan() { for x in [a, self, m] { if snan(x) { return quiet(x) } } if a.is_nan() && !((self == 0.0 && m.is_infinite()) || (self.is_infinite() && m == 0.0)) { return a } if a.is_nan() { return default_nan() } for x in [self, m] { if x.is_nan() { return x } } default_nan() } else { r } }
    fn sqrt(self) -> $t { nan2(self, self, $t::sqrt(self)) }
    fn rnd(self, m: u32) -> $t { if self.is_nan() { return quiet(self) } match m { 0 => self.round_ties_even(), 1 => self.ceil(), 2 => self.floor(), 3 => self.trunc(), _ => self.round() } }
    fn nan(self) -> bool { self.is_nan() }
    fn i(x: i128) -> $t { x as $t }
} } }
fl!(f32, u32, 2); fl!(f64, u64, 3);
fn default_nan<T: Fl>() -> T { T::of(if T::Z == 2 { 0x7fc00000 } else { 0x7ff8000000000000 }) }
fn qbit<T: Fl>() -> u64 { if T::Z == 2 { 1 << 22 } else { 1 << 51 } }
fn snan<T: Fl>(x: T) -> bool { x.nan() && x.bits() & qbit::<T>() == 0 }
fn quiet<T: Fl>(x: T) -> T { T::of(x.bits() | qbit::<T>()) }
/// NaN в ответе — как у ARM: сначала сигнальный операнд, потом тихий, иначе стандартный.
#[inline(always)] fn nan2<T: Fl>(a: T, b: T, r: T) -> T { if r.nan() { pick(a, b) } else { r } }
#[cold] fn pick<T: Fl>(a: T, b: T) -> T { if snan(a) { quiet(a) } else if snan(b) { quiet(b) } else if a.nan() { a } else if b.nan() { b } else { default_nan() } }
fn neg<T: Fl>(x: T) -> T { T::of(x.bits() ^ 1 << ((8 << T::Z) - 1)) }
fn abs<T: Fl>(x: T) -> T { T::of(x.bits() & !(1 << ((8 << T::Z) - 1))) }
fn max<T: Fl>(a: T, b: T) -> T { if a.nan() || b.nan() { pick(a, b) } else if a > b { a } else if b > a { b } else { T::of(a.bits() & b.bits()) } }
fn min<T: Fl>(a: T, b: T) -> T { if a.nan() || b.nan() { pick(a, b) } else if a < b { a } else if b < a { b } else { T::of(a.bits() | b.bits()) } }
fn nm<T: Fl>(a: T, b: T, f: fn(T, T) -> T) -> T { if a.nan() && !snan(a) && !b.nan() { b } else if b.nan() && !snan(b) && !a.nan() { a } else { f(a, b) } }
fn mulx<T: Fl>(a: T, b: T) -> T { if (a.d() == 0.0 && b.d().is_infinite()) || (b.d() == 0.0 && a.d().is_infinite()) { let s = (a.bits() ^ b.bits()) >> ((8 << T::Z) - 1) << ((8 << T::Z) - 1); T::of(T::i(2).bits() | s) } else { a.mul(b) } }
/// 2 − a·b и (3 − a·b)/2 одним округлением
fn recps<T: Fl>(a: T, b: T) -> T { if (a.d() == 0.0 && b.d().is_infinite()) || (b.d() == 0.0 && a.d().is_infinite()) { return T::i(2) } nan_pair(neg(a), b, neg(a).fma(b, T::i(2))) }
fn nan_pair<T: Fl>(a: T, b: T, r: T) -> T { if a.nan() || b.nan() { pick(a, b) } else { r } }
fn rsqrts<T: Fl>(a: T, b: T) -> T {
    if a.nan() || b.nan() { return pick(neg(a), b) }
    let half = T::i(1).div(T::i(2));
    if (a.d() == 0.0 && b.d().is_infinite()) || (b.d() == 0.0 && a.d().is_infinite()) { return T::i(3).mul(half) }
    if T::Z == 2 { return T::of(((3.0f64 - a.d() * b.d()) / 2.0).to_f32_bits()) }
    // точное a·b/2: делим меньший по модулю показатель нельзя потерять — берём больший
    let (x, y) = if abs(a).d() >= abs(b).d() { (a, b) } else { (b, a) };
    neg(x.mul(half)).fma(y, T::i(3).mul(half))
}
trait To32 { fn to_f32_bits(self) -> u64; }
impl To32 for f64 { fn to_f32_bits(self) -> u64 { (self as f32).to_bits() as u64 } }

/// Число → целое с насыщением; r — режим округления.
fn to_int<T: Fl>(x: T, r: u32, n: u32, uns: bool, frac: u32) -> u64 {
    if x.nan() { return 0 }
    let mut d = x.d();
    if frac > 0 { d *= (frac as f64).exp2(); }
    let d = d.rnd(r);
    if uns { if n == 64 { d as u64 } else { (d as u64).min(ones(n)) } }
    else if n == 64 { d as i64 as u64 } else { let m = 1i64 << (n - 1); (d as i64).clamp(-m, m - 1) as u64 & ones(n) }
}
fn from_int<T: Fl>(x: u64, n: u32, uns: bool, frac: u32) -> T {
    let v = T::i(wide(x, n, uns));
    if frac == 0 { v } else { T::of(if T::Z == 2 { ((v.d() * (-(frac as f64)).exp2()) as f32).to_bits() as u64 } else { (v.d() * (-(frac as f64)).exp2()).to_bits() }) }
}
fn half_to(h: u64) -> f64 {
    let (s, e, m) = (h >> 15 & 1, h >> 10 & 31, h & 0x3ff);
    if e == 31 { return f64::from_bits(s << 63 | 0x7ff << 52 | m << 42 | if m != 0 { 1 << 51 } else { 0 }) }
    let v = if e == 0 { m as f64 * (-24f64).exp2() } else { (m + 1024) as f64 * (e as f64 - 25.0).exp2() };
    if s != 0 { -v } else { v }
}
fn to_half(d: f64) -> u64 {
    let s = d.to_bits() >> 63 << 15; let a = d.abs();
    if d.is_nan() { return s | 0x7e00 | d.to_bits() >> 42 & 0x1ff }
    if a >= 65520.0 { return s | 0x7c00 }
    let e = ((a.to_bits() >> 52) as i64 - 1023).max(-14);
    let m = (a * (10.0 - e as f64).exp2()).round_ties_even() as u64;
    s | if m >= 1024 { ((e + 15) as u64) << 10 } else { 0 } + (m & !1024).min(1024) + if m == 2048 { 0 } else { 0 }
}
fn narrow(b: u64) -> u64 { let d = f64::from_bits(b); if d.is_nan() { (b >> 63) << 31 | 0x7fc00000 | (b >> 29) & 0x3fffff } else { (d as f32).to_bits() as u64 } }
fn widen(b: u64) -> u64 { let f = f32::from_bits(b as u32); if f.is_nan() { (b >> 31) << 63 | 0x7ff8000000000000 | (b & 0x3fffff) << 29 } else { (f as f64).to_bits() } }
fn round_odd(b: u64) -> u64 { let d = f64::from_bits(b); if d.is_nan() { return narrow(b) } let f = d as f32; let mut r = f.to_bits(); if f as f64 != d { if (f as f64).abs() > d.abs() { r -= 1; } r |= 1; } r as u64 }

fn recip(a: u32) -> u32 { let a = a * 2 + 1; let b = (1 << 19) / a; (b + 1) / 2 }
fn rsqrt(a: u32) -> u32 { let a = if a < 256 { a * 2 + 1 } else { (a >> 1 << 1) + 1 << 1 }; let mut b = 512; while a as u64 * (b as u64 + 1) * (b as u64 + 1) < 1 << 28 { b += 1; } (b + 1) / 2 }
fn frecpe<T: Fl>(x: T) -> T {
    let (mb, bias) = if T::Z == 2 { (23, 127i64) } else { (52, 1023) }; let top = 8 << T::Z; let v = x.bits(); let s = v >> (top - 1) << (top - 1);
    if x.nan() { return quiet(x) }
    let inf = (ones(top - 1 - mb)) << mb;
    if x.d().is_infinite() { return T::of(s) } if x.d() == 0.0 { return T::of(s | inf) }
    let mut e = (v >> mb & ones(top - 1 - mb)) as i64; let mut m = v & ones(mb);
    if e == 0 { if m >> (mb - 2) == 0 { return T::of(s | inf) } if m >> (mb - 1) == 0 { e = -1; m = m << 2 & ones(mb) } else { m = m << 1 & ones(mb) } }
    let r = recip(256 + (m >> (mb - 8)) as u32) as u64; let re = 2 * bias - 1 - e;
    let f = (r & 255) << (mb - 8);
    T::of(s | if re == 0 { 1 << (mb - 1) | f >> 1 } else if re == -1 { 1 << (mb - 2) | f >> 2 } else { (re as u64) << mb | f })
}
fn frsqrte<T: Fl>(x: T) -> T {
    let (mb, bias) = if T::Z == 2 { (23, 127i64) } else { (52, 1023) }; let top = 8 << T::Z; let v = x.bits();
    if x.nan() { return quiet(x) }
    if x.d() == 0.0 { return T::of(v | ones(top - 1 - mb) << mb) } if x.d() < 0.0 { return default_nan() } if x.d().is_infinite() { return T::of(0) }
    let mut e = (v >> mb & ones(top - 1 - mb)) as i64; let mut m = v & ones(mb);
    if e == 0 { while m >> (mb - 1) == 0 { m <<= 1; e -= 1; } m = m << 1 & ones(mb); }
    let a = if e & 1 == 0 { 256 + (m >> (mb - 8)) as u32 } else { 128 + (m >> (mb - 7)) as u32 };
    let r = rsqrt(a) as u64; let re = (3 * bias - 1 - e) >> 1;
    T::of((re as u64) << mb | (r & 255) << (mb - 8))
}
fn frecpx<T: Fl>(x: T) -> T { let (mb, top) = (if T::Z == 2 { 23 } else { 52 }, 8 << T::Z); if x.nan() { return quiet(x) } let v = x.bits(); let em = ones(top - 1 - mb); let e = v >> mb & em; T::of(v >> (top - 1) << (top - 1) | (if e == 0 { em - 1 } else { !e & em }) << mb) }
fn imm8(i: u32, z: u32) -> u64 { let i = i as u64; let (s, b6, r) = (i >> 7, i >> 6 & 1, i & 63); if z == 2 { s << 31 | (if b6 != 0 { 0x1f } else { 0x20 }) << 25 | r << 19 } else { s << 63 | (if b6 != 0 { 0xff } else { 0x100 }) << 54 | r << 48 } }

macro_rules! fp { ($z:expr, $f:ident ( $($a:expr),* )) => { if $z == 3 { $f::<f64>($($a),*) } else { $f::<f32>($($a),*) } } }

pub fn exec(c: &mut Cpu, i: u32) -> Ev {
    if bit(i, 28) && !bit(i, 30) { return if bit(i, 29) { Undef } else { scalar(c, i) } }
    if i >> 31 != 0 { return Undef }
    let (sc, q, u) = (bit(i, 28), bit(i, 30), bit(i, 29)); let _ = q;
    if !bit(i, 24) {
        if bit(i, 21) {
            if bit(i, 10) { return same(c, i, sc, u) }
            if !bit(i, 11) { return if sc && !matches!(b(i, 15, 12), 9 | 11 | 13) { Undef } else { diff(c, i, sc, u) } }
            return match b(i, 20, 17) { 0 => misc(c, i, sc, u), 4 if sc && !u && b(i, 23, 22) == 0 => sha2reg(c, i), 8 if sc => pairwise(c, i, u), 8 => across(c, i, u), 4 if !sc && b(i, 23, 22) == 0 => aes(c, i, u), _ => Undef };
        }
        if bit(i, 15) { return Undef }
        return if bit(i, 10) { if b(i, 23, 22) == 0 { copy(c, i, sc, u) } else { Undef } } else { permute(c, i, sc, u) };
    }
    if !bit(i, 10) { return elem(c, i, sc, u) }
    if bit(i, 23) { return Undef }
    if b(i, 22, 19) != 0 { shift(c, i, sc, u) } else if sc { Undef } else { modimm(c, i, u) }
}

fn copy(c: &mut Cpu, i: u32, sc: bool, u: bool) -> Ev {
    let (q, i5, i4, rn, rd) = (bit(i, 30), b(i, 20, 16), b(i, 14, 11), b(i, 9, 5), b(i, 4, 0) as usize);
    let z = i5.trailing_zeros(); if z > 3 { return Undef }
    let ix = i5 >> (z + 1); let v = c.v[rn as usize]; let g = if rn == 31 { 0 } else { c.x[rn as usize] };
    if sc { if u || i4 != 0 { return Undef } c.v[rd] = el(v, z, ix) as u128; return Next }
    if u { if !q { return Undef } let m = put(z, ix, !0); c.v[rd] = c.v[rd] & !m | put(z, ix, el(v, z, i4 >> z)); return Next }
    let n = cnt(q, z);
    match i4 {
        0 | 1 => { if z == 3 && !q { return Undef } let x = if i4 == 0 { el(v, z, ix) } else { g }; c.v[rd] = map(n, z, |_| x) }
        3 => { if !q { return Undef } let m = put(z, ix, !0); c.v[rd] = c.v[rd] & !m | put(z, ix, g) }
        5 => { if z == 3 || (z == 2 && !q) { return Undef } let x = sx(el(v, z, ix), 8 << z) as u64; if rd != 31 { c.x[rd] = if q { x } else { x as u32 as u64 } } }
        7 => { if (z == 3) != q { return Undef } if rd != 31 { c.x[rd] = el(v, z, ix) } }
        _ => return Undef,
    }
    Next
}
fn permute(c: &mut Cpu, i: u32, sc: bool, u: bool) -> Ev {
    let (q, z, rm, rd) = (bit(i, 30), b(i, 23, 22), b(i, 20, 16) as usize, b(i, 4, 0) as usize); let (a, m) = (c.v[b(i, 9, 5) as usize], c.v[rm]);
    if sc { return if z == 0 && !u { sha3reg(c, i) } else { Undef } }
    if u { // EXT
        let k = b(i, 14, 11); if z != 0 || bit(i, 11) && false || bit(i, 10) || (!q && k > 7) || i >> 15 & 1 != 0 { return Undef }
        c.v[rd] = if q { if k == 0 { a } else { a >> (k * 8) | m << (128 - k * 8) } } else { ((a as u64 as u128 | (m as u64 as u128) << 64) >> (k * 8)) as u64 as u128 };
        return Next;
    }
    if !bit(i, 11) { // TBL, TBX
        if z != 0 { return Undef }
        let (len, rn) = (b(i, 14, 13) + 1, b(i, 9, 5)); let d = c.v[rd]; let x = bit(i, 12);
        let tb: [u128; 4] = std::array::from_fn(|k| c.v[(rn as usize + k) & 31]);
        c.v[rd] = map(cnt(q, 0), 0, |e| { let k = el(m, 0, e) as u32; if k < len * 16 { el(tb[k as usize / 16], 0, k & 15) } else if x { el(d, 0, e) } else { 0 } });
        return Next;
    }
    if z == 3 && !q { return Undef }
    let n = cnt(q, z); let two = bit(i, 14) as u32;
    c.v[rd] = match b(i, 13, 12) {
        1 => map(n, z, |e| { let k = e * 2 + two; if k < n { el(a, z, k) } else { el(m, z, k - n) } }),
        2 => map(n, z, |e| el(if e & 1 == 0 { a } else { m }, z, (e & !1) + two)),
        3 => map(n, z, |e| el(if e & 1 == 0 { a } else { m }, z, e / 2 + two * n / 2)),
        _ => return Undef,
    };
    Next
}

fn shl(c: &mut Cpu, a: u64, s: i64, n: u32, uns: bool, round: bool, sat: bool) -> u64 {
    let x = wide(a, n, uns);
    if s >= 0 {
        if x == 0 { return 0 }
        if sat { if s >= n as i64 { c.qc(); return if uns { ones(n) } else if x < 0 { 1 << (n - 1) } else { ones(n - 1) } } return c.sat(x << s, n, !uns) }
        if s >= n as i64 { 0 } else { (x << s) as u64 }
    } else {
        let s = -s; if s > n as i64 + 1 { return if x < 0 && !round { !0 } else { 0 } }
        ((x + if round { 1i128 << (s - 1) } else { 0 }) >> s) as u64
    }
}
/// Целые операции «три одинаковых»; None — нет такой.
fn int3(c: &mut Cpu, op: u32, u: bool, z: u32, a: u64, m: u64, d: u64) -> Option<u64> {
    let n = 8 << z; let (x, y) = (wide(a, n, u), wide(m, n, u));
    Some(match op {
        0 => ((x + y) >> 1) as u64, 1 => c.sat(x + y, n, !u), 2 => ((x + y + 1) >> 1) as u64, 4 => ((x - y) >> 1) as u64, 5 => c.sat(x - y, n, !u),
        6 => t(x > y), 7 => t(x >= y), 8..=11 => shl(c, a, m as i8 as i64, n, u, op & 2 != 0, op & 1 != 0),
        12 => x.max(y) as u64, 13 => x.min(y) as u64, 14 => (x - y).unsigned_abs() as u64, 15 => d.wrapping_add((x - y).unsigned_abs() as u64),
        16 => if u { a.wrapping_sub(m) } else { a.wrapping_add(m) }, 17 => if u { t(a == m) } else { t(a & m != 0) },
        18 => if u { d.wrapping_sub(a.wrapping_mul(m)) } else { d.wrapping_add(a.wrapping_mul(m)) },
        19 => if u { (0..8).fold(0, |r, k| if m >> k & 1 != 0 { r ^ a << k } else { r }) } else { a.wrapping_mul(m) },
        22 => { let (x, y) = (wide(a, n, false), wide(m, n, false)); c.sat((2 * x * y + if u { 1 << (n - 1) } else { 0 }) >> n, n, true) }
        _ => return None,
    })
}
/// Операции над числами «три одинаковых»: код = opcode | a << 5 | u << 6.
fn fp3<T: Fl>(k: u32, a: u64, m: u64, d: u64) -> Option<u64> {
    let (x, y, z) = (T::of(a), T::of(m), T::of(d));
    Some(match k {
        0x18 | 0x58 => nm(x, y, max), 0x38 | 0x78 => nm(x, y, min), 0x19 => x.fma(y, z), 0x39 => neg(x).fma(y, z),
        0x1a | 0x5a => x.add(y), 0x3a => x.sub(y), 0x1b => mulx(x, y), 0x5b => x.mul(y), 0x5f => x.div(y), 0x7a => abs(x.sub(y)),
        0x1e | 0x5e => max(x, y), 0x3e | 0x7e => min(x, y), 0x1f => recps(x, y), 0x3f => rsqrts(x, y),
        0x1c => return Some(t(x == y)), 0x5c => return Some(t(x >= y)), 0x7c => return Some(t(x > y)), 0x5d => return Some(t(abs(x) >= abs(y))), 0x7d => return Some(t(abs(x) > abs(y))),
        _ => return None,
    }.bits())
}
fn same(c: &mut Cpu, i: u32, sc: bool, u: bool) -> Ev {
    let (q, z, rd, op) = (bit(i, 30), b(i, 23, 22), b(i, 4, 0) as usize, b(i, 15, 11));
    let (a, m, d) = (c.v[b(i, 9, 5) as usize], c.v[b(i, 20, 16) as usize], c.v[rd]);
    let lim = |x: u128| if q { x } else { x as u64 as u128 };
    if op >= 24 {
        let z = 2 + (z & 1); let k = op | (b(i, 23, 23) << 5) | (u as u32) << 6;
        if sc { if !matches!(k, 0x1b | 0x1c | 0x1f | 0x3f | 0x5c | 0x5d | 0x7a | 0x7c | 0x7d) { return Undef } let Some(r) = fp!(z, fp3(k, a as u64 & ones(8 << z), m as u64 & ones(8 << z), 0)) else { return Undef }; c.v[rd] = put(z, 0, r); return Next }
        if z == 3 && !q { return Undef }
        let n = cnt(q, z); let pair = matches!(k, 0x58 | 0x78 | 0x5a | 0x5e | 0x7e); let mut r = 0;
        for e in 0..n {
            let (x, y) = if pair { let s = if e * 2 < n { a } else { m }; let k = e * 2 % n; (el(s, z, k), el(s, z, k + 1)) } else { (el(a, z, e), el(m, z, e)) };
            let Some(v) = fp!(z, fp3(k, x, y, el(d, z, e))) else { return Undef };
            r |= put(z, e, v);
        }
        c.v[rd] = r; return Next;
    }
    if op == 3 {
        if sc { return Undef }
        c.v[rd] = lim(match (u, z) { (false, 0) => a & m, (false, 1) => a & !m, (false, 2) => a | m, (false, _) => a | !m, (true, 0) => a ^ m, (true, 1) => m ^ (m ^ a) & d, (true, 2) => d ^ (d ^ a) & m, _ => d ^ (d ^ a) & !m });
        return Next;
    }
    if sc {
        let ok = match op { 1 | 5 | 9 | 11 => true, 6 | 7 | 8 | 10 | 16 | 17 => z == 3, 22 => z == 1 || z == 2, _ => false };
        if !ok { return Undef }
        let Some(r) = int3(c, op, u, z, el(a, z, 0), el(m, z, 0), 0) else { return Undef };
        c.v[rd] = put(z, 0, r); return Next;
    }
    if z == 3 && (!q || matches!(op, 0 | 2 | 4 | 12..=15 | 18..=22)) || op == 19 && u && z != 0 || op == 22 && z == 0 || op == 23 && u { return Undef }
    let n = cnt(q, z); let mut r = 0;
    for e in 0..n {
        let v = if matches!(op, 20 | 21 | 23) {
            let s = if e * 2 < n { a } else { m }; let k = e * 2 % n; let (x, y) = (el(s, z, k), el(s, z, k + 1));
            int3(c, match op { 20 => 12, 21 => 13, _ => 16 }, u, z, x, y, 0)
        } else { int3(c, op, u, z, el(a, z, e), el(m, z, e), el(d, z, e)) };
        let Some(v) = v else { return Undef }; r |= put(z, e, v);
    }
    c.v[rd] = r; Next
}
fn clmul(a: u64, m: u64) -> u128 { let mut r = 0; for k in 0..64 { if m >> k & 1 != 0 { r ^= (a as u128) << k; } } r }
fn diff(c: &mut Cpu, i: u32, sc: bool, u: bool) -> Ev {
    let (q, z, rd, op) = (bit(i, 30), b(i, 23, 22), b(i, 4, 0) as usize, b(i, 15, 12));
    let (a, m, d) = (c.v[b(i, 9, 5) as usize], c.v[b(i, 20, 16) as usize], c.v[rd]);
    if op == 14 {
        if u { return Undef } let h = if q { 64 } else { 0 };
        if z == 0 { c.v[rd] = map(8, 1, |e| clmul(el(a >> h, 0, e), el(m >> h, 0, e)) as u64) } else if z == 3 { c.v[rd] = clmul((a >> h) as u64, (m >> h) as u64) } else { return Undef }
        return Next;
    }
    if z == 3 || matches!(op, 9 | 11 | 13) && (u || z == 0) || op == 15 { return Undef }
    let n = if sc { 1 } else { 8 >> z }; let hi = if q && !sc { n } else { 0 }; let (w, bits) = (z + 1, 8 << z); let mut r = 0;
    for e in 0..n {
        if op == 4 || op == 6 {
            let (x, y) = (el(a, w, e), el(m, w, e)); let mut v = if op == 4 { x.wrapping_add(y) } else { x.wrapping_sub(y) };
            if u { v = v.wrapping_add(1 << (bits - 1)); }
            r |= put(z, e, (v & ones(2 * bits)) >> bits); continue;
        }
        let y = wide(el(m, z, e + hi), bits, u); let x = if op == 1 || op == 3 { wide(el(a, w, e), 2 * bits, u) } else { wide(el(a, z, e + hi), bits, u) };
        r |= put(w, e, long(c, op, x, y, el(d, w, e), 2 * bits));
    }
    c.v[rd] = if op == 4 || op == 6 { if q { d as u64 as u128 | r << 64 } else { r } } else { r };
    Next
}
fn long(c: &mut Cpu, op: u32, x: i128, y: i128, d: u64, n: u32) -> u64 {
    match op {
        0 | 1 => (x + y) as u64, 2 | 3 => (x - y) as u64, 5 => d.wrapping_add((x - y).unsigned_abs() as u64), 7 => (x - y).unsigned_abs() as u64,
        8 => d.wrapping_add((x * y) as u64), 10 => d.wrapping_sub((x * y) as u64), 12 => (x * y) as u64,
        9 | 11 => { let p = sx(c.sat(2 * x * y, n, true), n) as i128; let d = sx(d, n) as i128; c.sat(if op == 9 { d + p } else { d - p }, n, true) }
        _ => c.sat(2 * x * y, n, true),
    }
}
fn elem(c: &mut Cpu, i: u32, sc: bool, u: bool) -> Ev {
    let (q, z, rd, op) = (bit(i, 30), b(i, 23, 22), b(i, 4, 0) as usize, b(i, 15, 12)); let (h, l, mb) = (b(i, 11, 11), b(i, 21, 21), b(i, 20, 20));
    let (a, d) = (c.v[b(i, 9, 5) as usize], c.v[rd]);
    if matches!(op, 1 | 5 | 9) {
        if z < 2 || u && op != 9 { return Undef }
        let ix = if z == 2 { h << 1 | l } else { if l != 0 { return Undef } h }; if z == 3 && !q && !sc { return Undef }
        let m = el(c.v[b(i, 20, 16) as usize], z, ix); let k = match op { 1 => 0x19, 5 => 0x39, _ => if u { 0x1b } else { 0x5b } };
        let mut r = 0; for e in 0..if sc { 1 } else { cnt(q, z) } { r |= put(z, e, fp!(z, fp3(k, el(a, z, e), m, el(d, z, e))).unwrap()); }
        c.v[rd] = r; return Next;
    }
    let (rm, ix) = match z { 1 => (b(i, 19, 16), h << 2 | l << 1 | mb), 2 => (b(i, 20, 16), h << 1 | l), _ => return Undef };
    let m = el(c.v[rm as usize], z, ix); let bits = 8 << z;
    let same = match (op, u) { (0, true) => 18, (4, true) => 118, (8, false) => 19, (12, false) => 22, (13, false) => 122, _ => 0 };
    if same != 0 {
        if sc && !matches!(op, 12 | 13) { return Undef }
        let mut r = 0; for e in 0..if sc { 1 } else { cnt(q, z) } { r |= put(z, e, int3(c, same % 100, same > 100, z, el(a, z, e), m, el(d, z, e)).unwrap()); }
        c.v[rd] = r; return Next;
    }
    let lop = match op { 2 => 8, 6 => 10, 10 => 12, 3 if !u => 9, 7 if !u => 11, 11 if !u => 13, _ => return Undef };
    if sc && !matches!(op, 3 | 7 | 11) { return Undef }
    let n = if sc { 1 } else { 8 >> z }; let hi = if q && !sc { n } else { 0 }; let y = wide(m, bits, u); let mut r = 0;
    for e in 0..n { r |= put(z + 1, e, long(c, lop, wide(el(a, z, e + hi), bits, u), y, el(d, z + 1, e), 2 * bits)); }
    c.v[rd] = r; Next
}
fn shift(c: &mut Cpu, i: u32, sc: bool, u: bool) -> Ev {
    let (q, imm, op, rd) = (bit(i, 30), b(i, 22, 16), b(i, 15, 11), b(i, 4, 0) as usize); let (a, d) = (c.v[b(i, 9, 5) as usize], c.v[rd]);
    let z = 31 - (imm >> 3).leading_zeros(); let n = 8 << z; let (r, l) = (2 * n - imm, imm - n);
    let nar = matches!(op, 16..=20);
    if nar {
        if z == 3 || (sc && !(u || op >= 18)) || op == 20 { if op != 20 || sc || z == 3 { return Undef } }
        if op == 20 { let h = if q { 64 } else { 0 }; c.v[rd] = map(8 >> z, z + 1, |e| (wide(el(a >> h, z, e), n, u) << l) as u64); return Next }
        let mut o = 0;
        for e in 0..if sc { 1 } else { 8 >> z } {
            let sgn = if op < 18 { u } else { !u }; let x = wide(el(a, z + 1, e), 2 * n, !sgn);
            let x = (x + if op & 1 != 0 { 1i128 << (r - 1) } else { 0 }) >> r;
            o |= put(z, e, if op < 18 && !u { x as u64 } else { c.sat(x, n, op >= 18 && !u) });
        }
        c.v[rd] = if q && !sc { d as u64 as u128 | o << 64 } else { o }; return Next;
    }
    if z == 3 && !q && !sc { return Undef }
    let k = if sc { 1 } else { cnt(q, z) };
    if op == 28 || op == 31 {
        if z < 2 { return Undef }
        c.v[rd] = map(k, z, |e| { let x = el(a, z, e); if op == 28 { if z == 3 { from_int::<f64>(x, 64, u, r).bits() } else { from_int::<f32>(x, 32, u, r).bits() } } else if z == 3 { to_int(f64::of(x), 3, 64, u, r) } else { to_int(f32::of(x), 3, 32, u, r) } });
        return Next;
    }
    if sc && z != 3 && !matches!(op, 12 | 14) { return Undef }
    if matches!(op, 8 | 12) && !u { return Undef }
    let mut o = 0;
    for e in 0..k {
        let (x, y) = (el(a, z, e), el(d, z, e)); let w = wide(x, n, u);
        o |= put(z, e, match op {
            0 => (w >> r) as u64, 2 => y.wrapping_add((w >> r) as u64), 4 => ((w + (1i128 << (r - 1))) >> r) as u64, 6 => y.wrapping_add(((w + (1i128 << (r - 1))) >> r) as u64),
            8 => if r == n { y } else { let m = ones(n) >> r; y & !m | x >> r }, 10 => if u { y & ones(l) | x << l } else { x << l },
            12 => c.sat(wide(x, n, false) << l, n, false), 14 => c.sat(w << l, n, !u), _ => return Undef,
        });
    }
    c.v[rd] = o; Next
}
fn modimm(c: &mut Cpu, i: u32, u: bool) -> Ev {
    let (q, cm, rd) = (bit(i, 30), b(i, 15, 12), b(i, 4, 0) as usize); let k = b(i, 18, 16) << 5 | b(i, 9, 5); let x = k as u64;
    if bit(i, 11) { return Undef }
    let v = match cm {
        0..=7 => (x << (cm / 2 * 8)) * 0x1_0000_0001, 8..=11 => (x << (cm / 2 % 2 * 8)) * 0x0001_0001_0001_0001,
        12 => (x << 8 | 0xff) * 0x1_0000_0001, 13 => (x << 16 | 0xffff) * 0x1_0000_0001,
        14 => if u { (0..8).fold(0, |r, e| r | if k >> e & 1 != 0 { 0xff << (e * 8) } else { 0 }) } else { x * 0x0101010101010101 },
        _ => if u { if !q { return Undef } imm8(k, 3) } else { imm8(k, 2) * 0x1_0000_0001 },
    };
    if cm == 14 && u && !q { c.v[rd] = v as u128; return Next }
    let w = v as u128 | (v as u128) << 64; let d = c.v[rd];
    let r = if cm < 12 && cm & 1 != 0 { if u { d & !w } else { d | w } } else if u && cm < 14 { !w } else { w };
    c.v[rd] = if q { r } else { r as u64 as u128 }; Next
}
fn fp1<T: Fl>(k: u32, a: u64) -> Option<u64> {
    let x = T::of(a); let z = T::i(0); let n = 8 << T::Z;
    Some(match k {
        0x2c => return Some(t(x > z)), 0x2d => return Some(t(x == z)), 0x2e => return Some(t(x < z)), 0x6c => return Some(t(x >= z)), 0x6d => return Some(t(x <= z)),
        0x2f => abs(x), 0x6f => neg(x), 0x7f => x.sqrt(), 0x3d => frecpe(x), 0x7d => frsqrte(x), 0x3f => frecpx(x),
        0x18 => x.rnd(0), 0x19 => x.rnd(2), 0x38 => x.rnd(1), 0x39 => x.rnd(3), 0x58 => x.rnd(4), 0x59 | 0x79 => x.rnd(0),
        0x1a | 0x5a => return Some(to_int(x, 0, n, k & 64 != 0, 0)), 0x1b | 0x5b => return Some(to_int(x, 2, n, k & 64 != 0, 0)), 0x1c | 0x5c => return Some(to_int(x, 4, n, k & 64 != 0, 0)),
        0x3a | 0x7a => return Some(to_int(x, 1, n, k & 64 != 0, 0)), 0x3b | 0x7b => return Some(to_int(x, 3, n, k & 64 != 0, 0)),
        0x1d | 0x5d => from_int::<T>(a, n, k & 64 != 0, 0), _ => return None,
    }.bits())
}
fn misc(c: &mut Cpu, i: u32, sc: bool, u: bool) -> Ev {
    let (q, z, rd, op) = (bit(i, 30), b(i, 23, 22), b(i, 4, 0) as usize, b(i, 16, 12)); let (a, d) = (c.v[b(i, 9, 5) as usize], c.v[rd]); let n = 8 << z;
    let k = if sc { 1 } else { cnt(q, z) }; let h = if q { 64 } else { 0 };
    let hi = |d: u128, o: u128| if q && !sc { d as u64 as u128 | o << 64 } else { o };
    if op >= 12 && !matches!(op, 18..=20) || op == 28 {
        let f = op | b(i, 23, 23) << 5 | (u as u32) << 6; let fz = 2 + (z & 1);
        match f {
            0x16 if !sc => { c.v[rd] = hi(d, if fz == 3 { map(2, 2, |e| narrow(el(a, 3, e))) } else { map(4, 1, |e| to_half(f32::of(el(a, 2, e)).d())) }); return Next }
            0x17 if !sc => { let a = a >> h; c.v[rd] = if fz == 3 { map(2, 3, |e| widen(el(a, 2, e))) } else { map(4, 2, |e| narrow(half_to(el(a, 1, e)).to_bits())) }; return Next }
            0x56 if fz == 3 => { c.v[rd] = if sc { put(2, 0, round_odd(a as u64)) } else { hi(d, map(2, 2, |e| round_odd(el(a, 3, e)))) }; return Next }
            0x3c | 0x7c if fz == 2 && !sc => {
                c.v[rd] = map(cnt(q, 2), 2, |e| { let x = el(a, 2, e) as u32; (if u { if x >> 30 == 0 { !0 } else { let y = x >> 23; rsqrt(y) << 23 } } else if x >> 31 == 0 { !0 } else { recip(x >> 23) << 23 }) as u64 });
                return Next;
            }
            _ => {}
        }
        if sc && matches!(f, 0x18 | 0x19 | 0x38 | 0x39 | 0x58 | 0x59 | 0x79 | 0x2f | 0x6f | 0x7f) || !sc && (f == 0x3f || fz == 3 && !q) { return Undef }
        let mut r = 0; for e in 0..if sc { 1 } else { cnt(q, fz) } { let Some(v) = fp!(fz, fp1(f, el(a, fz, e))) else { return Undef }; r |= put(fz, e, v); }
        c.v[rd] = r; return Next;
    }
    if sc && match op { 3 | 7 => false, 8..=11 => z != 3, 18 => !u || z == 3, 20 => z == 3, _ => true } { return Undef }
    if !sc && z == 3 && !(matches!(op, 3 | 7..=11) && q) { return Undef }
    let mut r = 0;
    match (op, u) {
        (0, false) | (0, true) | (1, false) => { let g = match (op, u) { (0, false) => 3, (0, true) => 2, _ => 1 }; if z >= g { return Undef } let m = (1 << (g - z)) - 1; r = map(k, z, |e| el(a, z, e ^ m)) }
        (2 | 6, _) => for e in 0..k / 2 { let v = (wide(el(a, z, e * 2), n, u) + wide(el(a, z, e * 2 + 1), n, u)) as u64; r |= put(z + 1, e, if op == 6 { v.wrapping_add(el(d, z + 1, e)) } else { v }) },
        (3, _) => for e in 0..k { let v = c.sat(wide(el(a, z, e), n, !u) + wide(el(d, z, e), n, u), n, !u); r |= put(z, e, v) },
        (4, _) => { r = map(k, z, |e| { let x = el(a, z, e); if u { x.leading_zeros() as u64 + n as u64 - 64 } else { let s = sx(x, n); ((s ^ s >> 63) as u64).leading_zeros() as u64 + n as u64 - 65 } }) }
        (5, false) => { if z != 0 { return Undef } r = map(k, 0, |e| el(a, 0, e).count_ones() as u64) }
        (5, true) => { if z > 1 { return Undef } r = map(cnt(q, 0), 0, |e| if z == 0 { !el(a, 0, e) } else { (el(a, 0, e) as u8).reverse_bits() as u64 }) }
        (7, _) => for e in 0..k { let x = sx(el(a, z, e), n) as i128; let v = c.sat(if u { -x } else { x.abs() }, n, true); r |= put(z, e, v) },
        (8..=10, _) => { if op == 10 && u { return Undef } r = map(k, z, |e| { let x = sx(el(a, z, e), n); t(match (op, u) { (8, false) => x > 0, (8, true) => x >= 0, (9, false) => x == 0, (9, true) => x <= 0, _ => x < 0 }) }) }
        (11, _) => r = map(k, z, |e| { let x = sx(el(a, z, e), n); (if u { x.wrapping_neg() } else { x.wrapping_abs() }) as u64 }),
        (18, false) => r = hi(d, map(8 >> z, z, |e| el(a, z + 1, e))),
        (18 | 20, _) => { for e in 0..if sc { 1 } else { 8 >> z } { let v = c.sat(wide(el(a, z + 1, e), 2 * n, op == 20 && u), n, op == 20 && !u); r |= put(z, e, v) } r = hi(d, r) }
        (19, true) => { let a = a >> h; r = map(8 >> z, z + 1, |e| el(a, z, e) << n) }
        _ => return Undef,
    }
    c.v[rd] = r; Next
}
fn pairwise(c: &mut Cpu, i: u32, u: bool) -> Ev {
    let (z, op, rd) = (b(i, 23, 22), b(i, 16, 12), b(i, 4, 0) as usize); let a = c.v[b(i, 9, 5) as usize];
    if !u { if op != 27 || z != 3 { return Undef } c.v[rd] = el(a, 3, 0).wrapping_add(el(a, 3, 1)) as u128; return Next }
    let fz = 2 + (z & 1); let k = match (op, z >> 1) { (12, 0) => 0x18, (12, _) => 0x38, (13, 0) => 0x1a, (15, 0) => 0x1e, (15, _) => 0x3e, _ => return Undef };
    c.v[rd] = put(fz, 0, fp!(fz, fp3(k, el(a, fz, 0), el(a, fz, 1), 0)).unwrap()); Next
}
fn across(c: &mut Cpu, i: u32, u: bool) -> Ev {
    let (q, z, op, rd) = (bit(i, 30), b(i, 23, 22), b(i, 16, 12), b(i, 4, 0) as usize); let a = c.v[b(i, 9, 5) as usize];
    if op == 12 || op == 15 {
        if !u || !q || z & 1 != 0 { return Undef } let k = if op == 12 { 0x18 } else { 0x1e } | (z >> 1) << 5; let f = |x, y| fp3::<f32>(k, x, y, 0).unwrap();
        c.v[rd] = f(f(el(a, 2, 0), el(a, 2, 1)), f(el(a, 2, 2), el(a, 2, 3))) as u128; return Next;
    }
    if z == 3 || z == 2 && !q { return Undef }
    let n = 8 << z; let it = (0..cnt(q, z)).map(|e| wide(el(a, z, e), n, u));
    c.v[rd] = match op { 3 => put(z + 1, 0, it.sum::<i128>() as u64), 10 => put(z, 0, it.max().unwrap() as u64), 26 => put(z, 0, it.min().unwrap() as u64), 27 if !u => put(z, 0, it.sum::<i128>() as u64), _ => return Undef };
    Next
}

fn scalar(c: &mut Cpu, i: u32) -> Ev {
    let (sf, ty, rn, rd, rm) = (bit(i, 31), b(i, 23, 22), b(i, 9, 5), b(i, 4, 0) as usize, b(i, 20, 16));
    if ty == 3 && !(b(i, 21, 21) == 1 && b(i, 15, 10) != 0) || ty == 2 && !(sf && bit(i, 21) && b(i, 15, 10) == 0) { return Undef }
    let z = if ty == 3 { 1 } else { 2 + ty }; let g = if rn == 31 { 0 } else { c.x[rn as usize] }; let a = c.v[rn as usize] as u64 & ones(8 << (z & 3).max(if ty == 2 { 3 } else { 0 }));
    let m = c.v[rm as usize] as u64 & ones(8 << (z & 3));
    if bit(i, 24) { // FMADD…
        if sf || ty > 1 { return Undef } let (n, o1) = (bit(i, 15), bit(i, 21)); let d = c.v[b(i, 14, 10) as usize] as u64;
        fn f<T: Fl>(a: u64, m: u64, d: u64, na: bool, nn: bool) -> u64 { let (x, d) = (T::of(a), T::of(d)); (if nn { neg(x) } else { x }).fma(T::of(m), if na { neg(d) } else { d }).bits() }
        // FMADD: n+d·m, FMSUB: d−n·m, FNMADD: −d−n·m, FNMSUB: −d+n·m
        let (nn, na) = (n != o1, o1); c.v[rd] = put(z, 0, fp!(z, f(a, m, d & ones(8 << z), na, nn)));
        return Next;
    }
    if !bit(i, 21) { // с фиксированной точкой
        let fr = 64 - b(i, 15, 10); if ty > 1 || (!sf && fr > 32) { return Undef } let n = if sf { 64 } else { 32 };
        match b(i, 20, 16) {
            k @ (2 | 3) => c.v[rd] = put(z, 0, if z == 3 { from_int::<f64>(g, n, k == 3, fr).bits() } else { from_int::<f32>(g, n, k == 3, fr).bits() }),
            k @ (24 | 25) => { let r = if z == 3 { to_int(f64::of(a), 3, n, k == 25, fr) } else { to_int(f32::of(a), 3, n, k == 25, fr) }; if rd != 31 { c.x[rd] = r } }
            _ => return Undef,
        }
        return Next;
    }
    if b(i, 15, 10) == 0 {
        let (rm, op) = (b(i, 20, 19), b(i, 18, 16)); let n = if sf { 64 } else { 32 };
        match op {
            6 | 7 => {
                if ty == 2 && rm == 1 && sf { if op == 6 { if rd != 31 { c.x[rd] = (c.v[rn as usize] >> 64) as u64 } } else { c.v[rd] = c.v[rd] as u64 as u128 | (g as u128) << 64 } return Next }
                if rm != 0 || sf != (ty == 1) || ty > 1 { return Undef }
                if op == 6 { if rd != 31 { c.x[rd] = a } } else { c.v[rd] = put(z, 0, g) }
            }
            _ if ty > 1 => return Undef,
            2 | 3 => { if rm != 0 { return Undef } c.v[rd] = put(z, 0, if z == 3 { from_int::<f64>(g, n, op == 3, 0).bits() } else { from_int::<f32>(g, n, op == 3, 0).bits() }) }
            _ => {
                let mode = if op >= 4 { if rm != 0 { return Undef } 4 } else { rm };
                let r = if z == 3 { to_int(f64::of(a), mode, n, op & 1 != 0, 0) } else { to_int(f32::of(a), mode, n, op & 1 != 0, 0) }; if rd != 31 { c.x[rd] = r }
            }
        }
        return Next;
    }
    if sf { return Undef }
    match b(i, 11, 10) {
        0 if b(i, 14, 10) == 16 => {
            let op = b(i, 20, 15);
            let r = match (op, ty) {
                (4, 1) => { c.v[rd] = narrow(a) as u128; return Next } (5, 0) => { c.v[rd] = widen(a) as u128; return Next }
                (7, 0) => { c.v[rd] = to_half(f32::of(a).d()) as u128; return Next } (7, 1) => { c.v[rd] = to_half(f64::of(a)) as u128; return Next }
                (4, 3) => { c.v[rd] = narrow(half_to(a).to_bits()) as u128; return Next } (5, 3) => { c.v[rd] = half_to(a).to_bits() as u128; return Next }
                (_, 3) => return Undef,
                (0, _) => Some(a), (1, _) => fp!(z, fp1(0x2f, a)), (2, _) => fp!(z, fp1(0x6f, a)), (3, _) => fp!(z, fp1(0x7f, a)),
                (8, _) => fp!(z, fp1(0x18, a)), (9, _) => fp!(z, fp1(0x38, a)), (10, _) => fp!(z, fp1(0x19, a)), (11, _) => fp!(z, fp1(0x39, a)), (12, _) => fp!(z, fp1(0x58, a)),
                (14 | 15, _) => { let m = c.fpcr >> 22 & 3; fp!(z, fp1([0x18, 0x38, 0x19, 0x39][m as usize], a)) }
                _ => None,
            };
            let Some(r) = r else { return Undef }; c.v[rd] = put(z, 0, r);
        }
        _ if ty > 1 => return Undef,
        0 if b(i, 13, 10) == 8 => {
            if b(i, 15, 14) != 0 || b(i, 2, 0) != 0 || bit(i, 3) && rm != 0 { return Undef }
            c.nzcv = super::cpu::flags(cmp(z, a, if bit(i, 3) { 0 } else { m }) >> 28);
        }
        0 if b(i, 12, 10) == 4 => { if b(i, 9, 5) != 0 { return Undef } c.v[rd] = imm8(b(i, 20, 13), z) as u128 }
        1 => c.nzcv = if c.cond(b(i, 15, 12)) { super::cpu::flags(cmp(z, a, m) >> 28) } else { super::cpu::flags(b(i, 3, 0)) },
        2 => {
            let k = match b(i, 15, 12) { 0 | 8 => 0x5b, 1 => 0x5f, 2 => 0x1a, 3 => 0x3a, 4 => 0x1e, 5 => 0x3e, 6 => 0x18, 7 => 0x38, _ => return Undef };
            let r = fp!(z, fp3(k, a, m, 0)).unwrap(); let r = if b(i, 15, 12) == 8 { r ^ 1 << ((8 << z) - 1) } else { r };
            c.v[rd] = put(z, 0, r);
        }
        3 => c.v[rd] = if c.cond(b(i, 15, 12)) { a } else { m } as u128,
        _ => return Undef,
    }
    Next
}
fn cmp(z: u32, a: u64, m: u64) -> u32 {
    fn f<T: Fl>(a: u64, m: u64) -> u32 { match T::of(a).partial_cmp(&T::of(m)) { None => 3, Some(std::cmp::Ordering::Less) => 8, Some(std::cmp::Ordering::Equal) => 6, _ => 2 } }
    fp!(z, f(a, m)) << 28
}

// ---- шифры: AES и SHA (на живых телефонах есть всегда) ----
const fn sbox() -> [u8; 256] {
    let mut s = [0u8; 256]; let (mut p, mut q) = (1u8, 1u8);
    loop {
        p = p ^ p << 1 ^ if p & 0x80 != 0 { 0x1b } else { 0 };
        q ^= q << 1; q ^= q << 2; q ^= q << 4; if q & 0x80 != 0 { q ^= 9; }
        s[p as usize] = q ^ q.rotate_left(1) ^ q.rotate_left(2) ^ q.rotate_left(3) ^ q.rotate_left(4) ^ 0x63;
        if p == 1 { break }
    }
    s[0] = 0x63; s
}
static S: [u8; 256] = sbox();
static IS: [u8; 256] = { let mut r = [0; 256]; let mut i = 0; while i < 256 { r[S[i] as usize] = i as u8; i += 1; } r };
fn x2(a: u8) -> u8 { a << 1 ^ if a & 0x80 != 0 { 0x1b } else { 0 } }
fn aes(c: &mut Cpu, i: u32, u: bool) -> Ev {
    if u || !bit(i, 30) { return Undef }
    let (rn, rd) = (b(i, 9, 5) as usize, b(i, 4, 0) as usize); let a = c.v[rn].to_le_bytes(); let d = c.v[rd].to_le_bytes();
    let mix = |inv: bool| { let mut r = [0u8; 16]; for k in 0..4 { let s = &a[k * 4..k * 4 + 4]; for j in 0..4 {
        let (p, q, w, e) = (s[j], s[(j + 1) & 3], s[(j + 2) & 3], s[(j + 3) & 3]);
        let base = x2(p) ^ x2(q) ^ q ^ w ^ e;
        r[k * 4 + j] = if inv { base ^ x2(x2(p ^ w)) ^ x2(x2(x2(p ^ q ^ w ^ e))) } else { base };
    } } r };
    let r = match b(i, 16, 12) {
        4 => std::array::from_fn(|k| { let s = (k + (k & 3) * 4) & 15; S[(a[s] ^ d[s]) as usize] }),
        5 => std::array::from_fn(|k| { let s = (k + 16 - (k & 3) * 4) & 15; IS[(a[s] ^ d[s]) as usize] }),
        6 => mix(false), 7 => mix(true), _ => return Undef,
    };
    c.v[rd] = u128::from_le_bytes(r); Next
}
fn w4(v: u128) -> [u32; 4] { std::array::from_fn(|k| (v >> (k * 32)) as u32) }
fn v4(w: [u32; 4]) -> u128 { (0..4).fold(0, |r, k| r | (w[k] as u128) << (k * 32)) }
/// SHA-1 и SHA-256, три регистра
fn sha3reg(c: &mut Cpu, i: u32) -> Ev {
    if bit(i, 11) || bit(i, 10) { return Undef }
    let (rd, rn, rm) = (b(i, 4, 0) as usize, b(i, 9, 5) as usize, b(i, 20, 16) as usize); let (d, n, m) = (w4(c.v[rd]), w4(c.v[rn]), w4(c.v[rm]));
    c.v[rd] = match b(i, 14, 12) {
        k @ 0..=2 => {
            let mut x = d; let mut y = n[0];
            for e in 0..4 {
                let f = match k { 0 => x[1] & x[2] | !x[1] & x[3], 1 => x[1] ^ x[2] ^ x[3], _ => x[1] & x[2] | x[1] & x[3] | x[2] & x[3] };
                y = y.wrapping_add(x[0].rotate_left(5)).wrapping_add(f).wrapping_add(m[e]); x[1] = x[1].rotate_left(30);
                let t = x[3]; x = [y, x[0], x[1], x[2]]; y = t;
            }
            v4(x)
        }
        3 => v4([d[0] ^ d[2] ^ m[0], d[1] ^ d[3] ^ m[1], d[2] ^ n[0] ^ m[2], d[3] ^ n[1] ^ m[3]]),
        k @ (4 | 5) => {
            let (mut x, mut y) = if k == 4 { (d, n) } else { (n, d) };
            for e in 0..4 {
                let ch = y[0] & y[1] ^ !y[0] & y[2]; let maj = x[0] & x[1] ^ x[0] & x[2] ^ x[1] & x[2];
                let t1 = y[3].wrapping_add(y[0].rotate_right(6) ^ y[0].rotate_right(11) ^ y[0].rotate_right(25)).wrapping_add(ch).wrapping_add(m[e]);
                let t2 = (x[0].rotate_right(2) ^ x[0].rotate_right(13) ^ x[0].rotate_right(22)).wrapping_add(maj);
                y = [x[3].wrapping_add(t1), y[0], y[1], y[2]]; x = [t1.wrapping_add(t2), x[0], x[1], x[2]];
            }
            v4(if k == 4 { x } else { y })
        }
        6 => {
            let s1 = |x: u32| x.rotate_right(17) ^ x.rotate_right(19) ^ x >> 10; let t = [n[1], n[2], n[3], m[0]]; let mut r = [0u32; 4];
            for e in 0..4 { let p = if e < 2 { m[e + 2] } else { r[e - 2] }; r[e] = s1(p).wrapping_add(d[e]).wrapping_add(t[e]); }
            v4(r)
        }
        _ => return Undef,
    };
    Next
}
/// SHA, два регистра (0101 1110 0010 1000)
pub(super) fn sha2reg(c: &mut Cpu, i: u32) -> Ev {
    let (rd, rn) = (b(i, 4, 0) as usize, b(i, 9, 5) as usize); let (d, n) = (w4(c.v[rd]), w4(c.v[rn]));
    c.v[rd] = match b(i, 16, 12) {
        0 => n[0].rotate_left(30) as u128,
        1 => { let t = [d[0] ^ n[1], d[1] ^ n[2], d[2] ^ n[3], d[3]]; let mut r = t.map(|x| x.rotate_left(1)); r[3] ^= t[0].rotate_left(2); v4(r) }
        2 => { let s0 = |x: u32| x.rotate_right(7) ^ x.rotate_right(18) ^ x >> 3; let t = [d[1], d[2], d[3], n[0]]; v4(std::array::from_fn(|e| d[e].wrapping_add(s0(t[e])))) }
        _ => return Undef,
    };
    Next
}
