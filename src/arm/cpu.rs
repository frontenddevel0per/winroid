//! Процессор ARM64: состояние и исполнение одной инструкции. ARMv8.0 (целые, FP, NEON) + CRC32 + атомики LSE.
//! Память приложения лежит в нашей памяти по тем же адресам, поэтому чтение и запись — обычные обращения.
use std::sync::atomic::{fence, AtomicU16, AtomicU32, AtomicU64, AtomicU8, Ordering::*};

#[repr(C, align(16))]
#[derive(Clone)]
pub struct Cpu {
    /// x0…x30, [31] — sp
    pub x: [u64; 32],
    pub v: [u128; 32],
    pub pc: u64,
    /// Флаги так, как их отдаёт x86 (`lahf; seto al`): N — бит 15, Z — 14, C — 8, V — 0; остальные биты — мусор
    pub nzcv: u32,
    pub fpcr: u32,
    pub fpsr: u32,
    pub tpidr: u64,
    pub(super) excl: u64,
    pub(super) excl_val: u128,
    /// Таблица косвенных переходов (`jit.rs`)
    pub(super) table: u64,
}
impl Default for Cpu {
    fn default() -> Cpu { Cpu { x: [0; 32], v: [0; 32], pc: 0, nzcv: 0, fpcr: 0, fpsr: 0, tpidr: 0, excl: 0, excl_val: 0, table: 0 } }
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Ev { Next, Jump, Svc(u32), Brk(u32), Undef }
use Ev::*;

#[inline(always)] fn b(i: u32, hi: u32, lo: u32) -> u32 { (i >> lo) & ((1u32 << (hi - lo + 1)) - 1) }
#[inline(always)] fn bit(i: u32, n: u32) -> bool { i >> n & 1 != 0 }
#[inline(always)] fn sx(x: u64, bits: u32) -> i64 { ((x << (64 - bits)) as i64) >> (64 - bits) }
#[inline(always)] fn ones(bits: u32) -> u64 { if bits >= 64 { !0 } else { (1u64 << bits) - 1 } }

/// Битовая маска логических инструкций (DecodeBitMasks).
pub fn bitmask(n: u32, imms: u32, immr: u32, sf: bool) -> Option<(u64, u64)> {
    let len = 31 - ((n << 6) | (!imms & 0x3f)).leading_zeros() as i32;
    if (n << 6) | (!imms & 0x3f) == 0 || len < 1 || (!sf && n == 1) { return None; }
    let e = 1u32 << len; let lv = e - 1;
    let (s, r) = (imms & lv, immr & lv);
    let d = s.wrapping_sub(r) & lv;
    let rep = |mut x: u64| { let mut k = e; while k < 64 { x |= x << k; k *= 2; } x };
    let w = ones(s + 1); let w = if r == 0 { w } else { (w >> r | w << (e - r)) & ones(e) };
    Some((rep(w), rep(ones(d + 1))))
}

/// NZCV четырьмя битами → наш вид.
pub fn flags(f: u32) -> u32 { (f >> 3 & 1) << 15 | (f >> 2 & 1) << 14 | (f >> 1 & 1) << 8 | f & 1 }
impl Cpu {
    /// Флаги на своих местах: биты 31…28.
    pub fn arm_flags(&self) -> u32 { let f = self.nzcv; (f >> 15 & 1) << 31 | (f >> 14 & 1) << 30 | (f >> 8 & 1) << 29 | (f & 1) << 28 }
    #[inline(always)] fn r(&self, n: u32) -> u64 { if n == 31 { 0 } else { self.x[n as usize] } }
    #[inline(always)] fn rs(&self, n: u32) -> u64 { self.x[n as usize] }
    #[inline(always)] fn set(&mut self, n: u32, v: u64) { if n != 31 { self.x[n as usize] = v } }
    #[inline(always)] fn setw(&mut self, n: u32, v: u64, sf: bool) { self.set(n, if sf { v } else { v as u32 as u64 }) }
    pub fn cond(&self, c: u32) -> bool {
        let f = self.nzcv; let (n, z, ca, v) = (bit(f, 15), bit(f, 14), bit(f, 8), bit(f, 0));
        let r = match c >> 1 { 0 => z, 1 => ca, 2 => n, 3 => v, 4 => ca && !z, 5 => n == v, 6 => n == v && !z, _ => true };
        r ^ (c & 1 == 1 && c != 15)
    }
    #[inline(always)] fn addc(&mut self, a: u64, b: u64, c: bool, sf: bool, flags: bool) -> u64 {
        if sf {
            let (r, o1) = a.overflowing_add(b); let (r, o2) = r.overflowing_add(c as u64);
            if flags { self.nz(r, true); if o1 | o2 { self.nzcv |= 1 << 8; } if ((a ^ r) & (b ^ r)) >> 63 != 0 { self.nzcv |= 1; } }
            r
        } else {
            let (a, b) = (a as u32, b as u32);
            let s = a as u64 + b as u64 + c as u64; let r = s as u32;
            if flags { self.nz(r as u64, false); if s >> 32 != 0 { self.nzcv |= 1 << 8; } if ((a ^ r) & (b ^ r)) >> 31 != 0 { self.nzcv |= 1; } }
            r as u64
        }
    }
    #[inline(always)] fn nz(&mut self, r: u64, sf: bool) {
        let n = if sf { r >> 63 != 0 } else { r >> 31 & 1 != 0 }; let z = if sf { r == 0 } else { r as u32 == 0 };
        self.nzcv = (n as u32) << 15 | (z as u32) << 14;
    }

    /// Выполнить инструкцию `i`. `Next` — перейти к следующей, `Jump` — `pc` уже поставлен.
    #[inline(always)]
    pub fn exec(&mut self, i: u32) -> Ev {
        match b(i, 28, 25) {
            8 | 9 => self.dp_imm(i),
            10 | 11 => self.branch(i),
            4 | 6 | 12 | 14 => self.ldst(i),
            5 | 13 => self.dp_reg(i),
            7 | 15 => super::simd::exec(self, i),
            _ => Undef,
        }
    }

    fn dp_imm(&mut self, i: u32) -> Ev {
        let (rd, rn, sf) = (b(i, 4, 0), b(i, 9, 5), bit(i, 31));
        match b(i, 25, 23) {
            0 | 1 => {
                let imm = sx(((b(i, 23, 5) << 2) | b(i, 30, 29)) as u64, 21);
                let v = if sf { (self.pc & !0xfff).wrapping_add((imm << 12) as u64) } else { self.pc.wrapping_add(imm as u64) };
                self.set(rd, v);
            }
            2 => {
                let imm = (b(i, 21, 10) as u64) << if bit(i, 22) { 12 } else { 0 };
                let (sub, s) = (bit(i, 30), bit(i, 29));
                let a = self.rs(rn);
                let r = if sub { self.addc(a, !imm, true, sf, s) } else { self.addc(a, imm, false, sf, s) };
                if s { self.set(rd, r) } else { self.x[rd as usize] = r }
            }
            4 => {
                let Some((m, _)) = bitmask(b(i, 22, 22), b(i, 15, 10), b(i, 21, 16), sf) else { return Undef };
                if m == !0 { return Undef; }
                let a = self.r(rn);
                let r = match b(i, 30, 29) { 0 | 3 => a & m, 1 => a | m, _ => a ^ m };
                let r = if sf { r } else { r as u32 as u64 };
                if b(i, 30, 29) == 3 { self.nz(r, sf); self.set(rd, r) } else { self.x[rd as usize] = r }
            }
            5 => {
                let (hw, imm) = (b(i, 22, 21) * 16, b(i, 20, 5) as u64);
                if !sf && hw > 16 { return Undef; }
                let r = match b(i, 30, 29) { 0 => !(imm << hw), 2 => imm << hw, 3 => self.r(rd) & !(0xffff << hw) | imm << hw, _ => return Undef };
                self.setw(rd, r, sf);
            }
            6 => {
                let (r, s, n) = (b(i, 21, 16), b(i, 15, 10), b(i, 22, 22));
                if n != sf as u32 || (!sf && (r > 31 || s > 31)) { return Undef; }
                let Some((wm, tm)) = bitmask(n, s, r, sf) else { return Undef };
                let sz = if sf { 64 } else { 32 };
                let src = self.r(rn); let src = if sf { src } else { src as u32 as u64 };
                let ror = if r == 0 { src } else { src >> r | src << (sz - r) };
                let res = match b(i, 30, 29) {
                    0 => { let top = if src >> s & 1 != 0 { !0 } else { 0 }; top & !tm | ror & wm & tm }
                    1 => { let d = self.r(rd); let bot = d & !wm | ror & wm; d & !tm | bot & tm }
                    2 => ror & wm & tm,
                    _ => return Undef,
                };
                self.setw(rd, res, sf);
            }
            7 => {
                let (l, sz) = (b(i, 15, 10), if sf { 64 } else { 32 });
                if b(i, 30, 29) != 0 || bit(i, 21) || bit(i, 22) != sf || l >= sz { return Undef; }
                let (h, lo) = (self.r(rn), self.r(b(i, 20, 16)));
                let r = if sf { if l == 0 { lo } else { lo >> l | h << (64 - l) } } else { ((h as u32 as u64) << 32 | lo as u32 as u64) >> l };
                self.setw(rd, r, sf);
            }
            _ => return Undef,
        }
        Next
    }

    fn shift(v: u64, ty: u32, n: u32, sf: bool) -> u64 {
        if sf { match ty { 0 => v << n, 1 => v >> n, 2 => ((v as i64) >> n) as u64, _ => v.rotate_right(n) } }
        else { let v = v as u32; (match ty { 0 => v << n, 1 => v >> n, 2 => ((v as i32) >> n) as u32, _ => v.rotate_right(n) }) as u64 }
    }
    pub(super) fn extend(v: u64, ty: u32, sh: u32) -> u64 {
        (match ty { 0 => v as u8 as u64, 1 => v as u16 as u64, 2 => v as u32 as u64, 3 | 7 => v, 4 => v as i8 as u64, 5 => v as i16 as u64, _ => v as i32 as u64 }) << sh
    }

    fn dp_reg(&mut self, i: u32) -> Ev {
        let (rd, rn, rm, sf) = (b(i, 4, 0), b(i, 9, 5), b(i, 20, 16), bit(i, 31));
        let op = b(i, 30, 29);
        match b(i, 28, 24) {
            0b01010 | 0b01011 if b(i, 24, 24) == 0 || !bit(i, 21) => {
                let (ty, n) = (b(i, 23, 22), b(i, 15, 10));
                if !sf && n > 31 { return Undef; }
                let m = Self::shift(self.r(rm), ty, n, sf); let a = self.r(rn);
                if bit(i, 24) {
                    if ty == 3 { return Undef; }
                    let r = if op & 2 != 0 { self.addc(a, !m, true, sf, op & 1 != 0) } else { self.addc(a, m, false, sf, op & 1 != 0) };
                    self.set(rd, r);
                } else {
                    let m = if bit(i, 21) { !m } else { m };
                    let r = match op { 0 | 3 => a & m, 1 => a | m, _ => a ^ m };
                    let r = if sf { r } else { r as u32 as u64 };
                    if op == 3 { self.nz(r, sf); }
                    self.set(rd, r);
                }
            }
            0b01011 => {
                let (ty, sh) = (b(i, 15, 13), b(i, 12, 10));
                if sh > 4 || b(i, 23, 22) != 0 { return Undef; }
                let m = Self::extend(self.r(rm), ty, sh); let a = self.rs(rn); let s = op & 1 != 0;
                let r = if op & 2 != 0 { self.addc(a, !m, true, sf, s) } else { self.addc(a, m, false, sf, s) };
                if s { self.set(rd, r) } else { self.x[rd as usize] = r }
            }
            0b11010 => match b(i, 23, 21) {
                0 if b(i, 15, 10) == 0 => {
                    let c = bit(self.nzcv, 8); let (a, m) = (self.r(rn), self.r(rm));
                    let r = self.addc(a, if op & 2 != 0 { !m } else { m }, c, sf, op & 1 != 0);
                    self.set(rd, r);
                }
                2 if op & 1 != 0 && !bit(i, 10) && !bit(i, 4) => {
                    if self.cond(b(i, 15, 12)) {
                        let m = if bit(i, 11) { rm as u64 } else { self.r(rm) }; let a = self.r(rn);
                        if op & 2 != 0 { self.addc(a, !m, true, sf, true); } else { self.addc(a, m, false, sf, true); }
                    } else { self.nzcv = flags(b(i, 3, 0)); }
                }
                4 if op & 1 == 0 && !bit(i, 11) => {
                    let r = if self.cond(b(i, 15, 12)) { self.r(rn) } else {
                        let m = self.r(rm); let m = if op & 2 != 0 { !m } else { m };
                        if bit(i, 10) { m.wrapping_add(1) } else { m }
                    };
                    self.setw(rd, r, sf);
                }
                6 if op == 0 => {
                    let (a, m) = (self.r(rn), self.r(rm));
                    let (aw, mw) = (a as u32, m as u32);
                    let r = match b(i, 15, 10) {
                        2 => if sf { a.checked_div(m).unwrap_or(0) } else { aw.checked_div(mw).unwrap_or(0) as u64 },
                        3 => if sf { if m == 0 { 0 } else { (a as i64).wrapping_div(m as i64) as u64 } } else if mw == 0 { 0 } else { (aw as i32).wrapping_div(mw as i32) as u32 as u64 },
                        k @ 8..=11 => Self::shift(a, k - 8, (m & if sf { 63 } else { 31 }) as u32, sf),
                        k @ 16..=23 => {
                            let sz = k & 3; if (sz == 3) != sf { return Undef; }
                            crc(aw, m, 1 << sz, k & 4 != 0) as u64
                        }
                        _ => return Undef,
                    };
                    self.set(rd, r);
                }
                6 if op == 2 && rm == 0 => {
                    let a = self.r(rn); let aw = a as u32;
                    let r = match (b(i, 15, 10), sf) {
                        (0, true) => a.reverse_bits(), (0, false) => aw.reverse_bits() as u64,
                        (1, _) => { let x = (a & 0x00ff00ff00ff00ff) << 8 | (a >> 8) & 0x00ff00ff00ff00ff; if sf { x } else { x as u32 as u64 } }
                        (2, true) => (aw.swap_bytes() as u64) | ((a >> 32) as u32).swap_bytes() as u64 * (1 << 32), (2, false) => aw.swap_bytes() as u64,
                        (3, true) => a.swap_bytes(),
                        (4, true) => a.leading_zeros() as u64, (4, false) => aw.leading_zeros() as u64,
                        (5, true) => (((a as i64) ^ ((a as i64) >> 63)) as u64).leading_zeros() as u64 - 1,
                        (5, false) => (((aw as i32) ^ ((aw as i32) >> 31)) as u32).leading_zeros() as u64 - 1,
                        _ => return Undef,
                    };
                    self.set(rd, r);
                }
                _ => return Undef,
            },
            0b11011 if op == 0 => {
                let (a, m, ra) = (self.r(rn), self.r(rm), self.r(b(i, 14, 10))); let sub = bit(i, 15);
                let p = match (b(i, 23, 21), sf) {
                    (0, _) => a.wrapping_mul(m),
                    (1, true) => (a as i32 as i64).wrapping_mul(m as i32 as i64) as u64,
                    (5, true) => (a as u32 as u64).wrapping_mul(m as u32 as u64),
                    (2, true) if !sub => { self.set(rd, ((a as i64 as i128 * m as i64 as i128) >> 64) as u64); return Next }
                    (6, true) if !sub => { self.set(rd, ((a as u128 * m as u128) >> 64) as u64); return Next }
                    _ => return Undef,
                };
                self.setw(rd, if sub { ra.wrapping_sub(p) } else { ra.wrapping_add(p) }, sf);
            }
            _ => return Undef,
        }
        Next
    }

    fn branch(&mut self, i: u32) -> Ev {
        let go = |c: &mut Cpu, off: i64| { c.pc = c.pc.wrapping_add(off as u64); Jump };
        match b(i, 31, 29) {
            0 | 4 => { if i >> 31 != 0 { self.x[30] = self.pc + 4; } go(self, sx(b(i, 25, 0) as u64, 26) * 4) }
            1 | 5 => {
                let (sf, r) = (bit(i, 31), self.r(b(i, 4, 0)));
                if !bit(i, 25) {
                    let z = if sf { r == 0 } else { r as u32 == 0 };
                    if z != bit(i, 24) { go(self, sx(b(i, 23, 5) as u64, 19) * 4) } else { Next }
                } else {
                    let n = (sf as u32) << 5 | b(i, 23, 19);
                    if (r >> n & 1 != 0) == bit(i, 24) { go(self, sx(b(i, 18, 5) as u64, 14) * 4) } else { Next }
                }
            }
            2 if b(i, 25, 24) == 0 && !bit(i, 4) => if self.cond(b(i, 3, 0)) { go(self, sx(b(i, 23, 5) as u64, 19) * 4) } else { Next },
            6 => match b(i, 25, 24) {
                0 => match (b(i, 23, 21), b(i, 4, 0)) { (0, 1) => Svc(b(i, 20, 5)), (1, 0) => Brk(b(i, 20, 5)), _ => Undef },
                1 => self.system(i),
                _ => {
                    if b(i, 20, 16) != 31 || b(i, 15, 10) != 0 || b(i, 4, 0) != 0 { return Undef; }
                    let t = self.r(b(i, 9, 5));
                    match b(i, 24, 21) { 0 | 2 => {} 1 => self.x[30] = self.pc + 4, _ => return Undef }
                    self.pc = t; Jump
                }
            },
            _ => Undef,
        }
    }
    fn system(&mut self, i: u32) -> Ev {
        let rt = b(i, 4, 0);
        match b(i, 21, 19) {
            0 if b(i, 15, 12) == 2 => {} // NOP, YIELD, PACIASP и прочие подсказки
            0 if b(i, 15, 12) == 3 => match b(i, 7, 5) { 2 => self.excl = 0, _ => fence(SeqCst) },
            1 => match b(i, 18, 5) {
                0b011_0111_0100_001 => { let p = self.r(rt) & !63; unsafe { std::ptr::write_bytes(p as *mut u8, 0, 64) } } // DC ZVA
                #[cfg(target_arch = "x86_64")]
                0b011_0111_0101_001 => super::jit::changed(self.r(rt) & !63, 64), // IC IVAU
                _ => {} // сброс кэшей данных: память у нас одна
            },
            2 | 3 => { let v = self.r(rt); match b(i, 20, 5) {
                0xde82 => self.tpidr = v, 0xda10 => self.nzcv = flags(v as u32 >> 28), 0xda20 => self.fpcr = v as u32, 0xda21 => self.fpsr = v as u32,
                _ => return Undef,
            } }
            6 | 7 => { let v = match b(i, 20, 5) {
                0xde82 => self.tpidr, 0xda10 => self.arm_flags() as u64, 0xda20 => self.fpcr as u64, 0xda21 => self.fpsr as u64,
                0xd801 => 0x8444c004, // CTR_EL0: строки кэша 64 байта
                0xd807 => 4,          // DCZID_EL0: DC ZVA пишет 64 байта
                0xdf00 => 1_000_000_000, 0xdf02 | 0xdf01 => now(),
                0xc000 => 0x410f_d0b0, 0xc005 => 0x8000_0000, // MIDR, MPIDR
                k if (0xc000..0xc040).contains(&k) => match k { 0xc020 => 0x11, 0xc030 => 0x10000, _ => 0 }, // ID_AA64*
                _ => return Undef,
            }; self.set(rt, v) }
            _ => return Undef,
        }
        Next
    }

    // ---- память ----
    fn ldst(&mut self, i: u32) -> Ev {
        let (rt, rn) = (b(i, 4, 0), b(i, 9, 5)); let v = bit(i, 26);
        match (b(i, 29, 28), bit(i, 24)) {
            (0, false) if !v => self.exclusive(i),
            (0, _) if v && !bit(i, 31) => self.structs(i),
            (1, false) => { // литерал
                let a = self.pc.wrapping_add((sx(b(i, 23, 5) as u64, 19) * 4) as u64);
                let o = b(i, 31, 30);
                if v { if o == 3 { return Undef; } self.v[rt as usize] = unsafe { rdv(a, o + 2) } }
                else { match o { 0 => self.set(rt, unsafe { rd(a, 2) }), 1 => self.set(rt, unsafe { rd(a, 3) }), 2 => self.set(rt, unsafe { rd(a, 2) as i32 as u64 }), _ => {} } }
                Next
            }
            (2, _) => { // пара
                let (opc, mode, load, rt2) = (b(i, 31, 30), b(i, 24, 23), bit(i, 22), b(i, 14, 10));
                let sz = if v { opc + 2 } else if opc == 0 || opc == 1 { 2 } else { 3 };
                if opc == 3 || (!v && opc == 1 && (!load || mode == 0)) { return Undef; }
                let off = (sx(b(i, 21, 15) as u64, 7) << sz) as u64;
                let base = self.rs(rn); let a = if mode == 1 { base } else { base.wrapping_add(off) }; let n = 1u64 << sz;
                unsafe {
                    if v {
                        if load { let (p, q) = (rdv(a, sz), rdv(a.wrapping_add(n), sz)); self.v[rt as usize] = p; self.v[rt2 as usize] = q; }
                        else { wrv(a, sz, self.v[rt as usize]); wrv(a.wrapping_add(n), sz, self.v[rt2 as usize]); }
                    } else if load {
                        let (mut p, mut q) = (rd(a, sz), rd(a.wrapping_add(n), sz));
                        if opc == 1 { p = p as i32 as u64; q = q as i32 as u64; }
                        self.set(rt, p); self.set(rt2, q);
                    } else { wr(a, sz, self.r(rt)); wr(a.wrapping_add(n), sz, self.r(rt2)); }
                }
                if mode & 1 != 0 { self.x[rn as usize] = base.wrapping_add(off); }
                Next
            }
            (3, up) => {
                let (size, opc) = (b(i, 31, 30), b(i, 23, 22));
                let sz = if v { size | (opc & 2) << 1 } else { size };
                if sz > 4 { return Undef; }
                let base = self.rs(rn); let mut wb = None;
                let a = if up { base.wrapping_add((b(i, 21, 10) as u64) << sz) }
                else if bit(i, 21) {
                    match b(i, 11, 10) {
                        2 => { if !bit(i, 14) { return Undef; } base.wrapping_add(Self::extend(self.r(b(i, 20, 16)), b(i, 15, 13), if bit(i, 12) { sz } else { 0 })) }
                        0 if !v => return self.lse(i),
                        _ => return Undef,
                    }
                } else {
                    let o = base.wrapping_add(sx(b(i, 20, 12) as u64, 9) as u64);
                    match b(i, 11, 10) { 2 if v => return Undef, 1 => { wb = Some(o); base } 3 => { wb = Some(o); o } _ => o }
                };
                if !v && size == 3 && opc == 2 && !up && !bit(i, 21) && b(i, 11, 10) != 0 { return Undef; }
                unsafe {
                    if v { if opc & 1 != 0 { self.v[rt as usize] = rdv(a, sz) } else { wrv(a, sz, self.v[rt as usize]) } }
                    else { match opc {
                        0 => wr(a, sz, self.r(rt)),
                        1 => { let x = rd(a, sz); self.set(rt, x) }
                        2 if sz == 3 => {} // PRFM
                        2 => { let x = sx(rd(a, sz), 8 << sz) as u64; self.set(rt, x) }
                        _ => { if sz > 1 { return Undef; } let x = sx(rd(a, sz), 8 << sz) as u32 as u64; self.set(rt, x) }
                    } }
                }
                if let Some(o) = wb { self.x[rn as usize] = o; }
                Next
            }
            _ => Undef,
        }
    }
    fn exclusive(&mut self, i: u32) -> Ev {
        let (sz, o2, l, o1, rs, o0, rt2, rn, rt) = (b(i, 31, 30), bit(i, 23), bit(i, 22), bit(i, 21), b(i, 20, 16), bit(i, 15), b(i, 14, 10), b(i, 9, 5), b(i, 4, 0));
        let a = self.rs(rn);
        unsafe {
            if o2 && !o1 { // LDAR, STLR
                if l { let x = load(a, sz); self.set(rt, x) } else { store(a, sz, self.r(rt)) }
            } else if o2 { // CAS
                let x = cas(a, sz, self.r(rs), self.r(rt)); self.set(rs, x);
            } else if o1 && sz < 2 { // CASP
                if rs & 1 != 0 || rt & 1 != 0 { return Undef; }
                let (e, n) = ((self.r(rs), self.r(rs + 1)), (self.r(rt), self.r(rt + 1)));
                if sz == 0 { let x = cas(a, 3, e.0 as u32 as u64 | e.1 << 32, n.0 as u32 as u64 | n.1 << 32); self.set(rs, x as u32 as u64); self.set(rs + 1, x >> 32); }
                else { let x = cas16(a, e.0 as u128 | (e.1 as u128) << 64, n.0 as u128 | (n.1 as u128) << 64); self.set(rs, x as u64); self.set(rs + 1, (x >> 64) as u64); }
            } else if o1 { // пара
                if l {
                    if sz == 2 { let x = load(a, 3); self.excl_val = x as u128; self.set(rt, x as u32 as u64); self.set(rt2, x >> 32); }
                    else { let x = cas16(a, 0, 0); self.excl_val = x; self.set(rt, x as u64); self.set(rt2, (x >> 64) as u64); }
                    self.excl = a;
                } else {
                    let ok = self.excl == a && if sz == 2 { let e = self.excl_val as u64; cas(a, 3, e, self.r(rt) as u32 as u64 | self.r(rt2) << 32) == e }
                        else { cas16(a, self.excl_val, self.r(rt) as u128 | (self.r(rt2) as u128) << 64) == self.excl_val };
                    self.excl = 0; self.set(rs, !ok as u64);
                }
            } else if l { let x = load(a, sz); self.excl = a; self.excl_val = x as u128; self.set(rt, x); }
            else {
                let ok = self.excl == a && a != 0 && { let e = self.excl_val as u64 & ones(8 << sz); cas(a, sz, e, self.r(rt)) == e };
                self.excl = 0; self.set(rs, !ok as u64);
            }
        }
        let _ = o0; Next
    }
    fn lse(&mut self, i: u32) -> Ev {
        let (sz, rs, rn, rt) = (b(i, 31, 30), b(i, 20, 16), b(i, 9, 5), b(i, 4, 0));
        let a = self.rs(rn); let s = self.r(rs); let bits = 8 << sz;
        let f: fn(u64, u64, u32) -> u64 = match (bit(i, 15), b(i, 14, 12)) {
            (true, 0) => |_, s, _| s,
            (true, 4) if rs == 31 && b(i, 23, 22) == 2 => { let x = unsafe { load(a, sz) }; self.set(rt, x); return Next } // LDAPR
            (false, 0) => |o, s, _| o.wrapping_add(s), (false, 1) => |o, s, _| o & !s, (false, 2) => |o, s, _| o ^ s, (false, 3) => |o, s, _| o | s,
            (false, 4) => |o, s, n| if sx(o, n) > sx(s, n) { o } else { s }, (false, 5) => |o, s, n| if sx(o, n) < sx(s, n) { o } else { s },
            (false, 6) => |o, s, n| if o & ones(n) > s & ones(n) { o } else { s }, (false, 7) => |o, s, n| if o & ones(n) < s & ones(n) { o } else { s },
            _ => return Undef,
        };
        unsafe { let mut o = load(a, sz); loop { let x = cas(a, sz, o, f(o, s, bits)); if x == o { break } o = x; } self.set(rt, o); }
        Next
    }
    /// LD1…LD4, ST1…ST4, LD1R…
    fn structs(&mut self, i: u32) -> Ev {
        let (q, post, load, rm, op, size, rn, rt) = (bit(i, 30), bit(i, 23), bit(i, 22), b(i, 20, 16), b(i, 15, 12), b(i, 11, 10), b(i, 9, 5), b(i, 4, 0));
        let base = self.rs(rn); let mut a = base; let r = |k: u32| ((rt + k) & 31) as usize;
        unsafe {
            if !bit(i, 24) {
                if !post && rm != 0 || bit(i, 21) { return Undef; }
                let (regs, sel) = match op { 0 => (1, 4), 2 => (4, 1), 4 => (1, 3), 6 => (3, 1), 7 => (1, 1), 8 => (1, 2), 10 => (2, 1), _ => return Undef };
                if sel > 1 && size == 3 && !q { return Undef; }
                let n = (if q { 16 } else { 8u32 }) >> size;
                if sel == 1 {
                    let sz = if q { 4 } else { 3 };
                    for k in 0..regs { if load { self.v[r(k)] = rdv(a, sz) } else { wrv(a, sz, self.v[r(k)]) } a = a.wrapping_add(1 << sz); }
                } else {
                    let mut o = [0u128; 4];
                    for e in 0..n { for k in 0..sel {
                        let sh = e * (8 << size);
                        if load { o[k as usize] |= (rd(a, size) as u128) << sh } else { wr(a, size, (self.v[r(k)] >> sh) as u64) }
                        a = a.wrapping_add(1 << size);
                    } }
                    if load { for k in 0..sel { self.v[r(k)] = o[k as usize] } }
                }
            } else {
                let s = bit(i, 12); let sel = (b(i, 13, 13) << 1 | b(i, 21, 21)) + 1; let mut sc = b(i, 15, 14);
                if !post && rm != 0 { return Undef; }
                if sc == 3 {
                    if !load || s { return Undef; }
                    let n = (if q { 16 } else { 8u32 }) >> size;
                    for k in 0..sel { let x = rd(a, size) as u128; a = a.wrapping_add(1 << size); let mut o = 0; for e in 0..n { o |= x << (e * (8 << size)); } self.v[r(k)] = o; }
                } else {
                    let ix = match sc {
                        0 => (q as u32) << 3 | (s as u32) << 2 | size,
                        1 => { if size & 1 != 0 { return Undef; } (q as u32) << 2 | (s as u32) << 1 | size >> 1 }
                        _ => if size == 0 { (q as u32) << 1 | s as u32 } else if size == 1 && !s { sc = 3; q as u32 } else { return Undef },
                    };
                    let sh = ix * (8 << sc);
                    for k in 0..sel {
                        if load { let x = rd(a, sc) as u128; let m = (ones(8 << sc) as u128) << sh; self.v[r(k)] = self.v[r(k)] & !m | x << sh; } else { wr(a, sc, (self.v[r(k)] >> sh) as u64) }
                        a = a.wrapping_add(1 << sc);
                    }
                }
            }
        }
        if post { let n = if rm == 31 { a } else { base.wrapping_add(self.r(rm)) }; self.x[rn as usize] = n; }
        Next
    }
}

pub fn now() -> u64 { static T: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new(); T.get_or_init(std::time::Instant::now).elapsed().as_nanos() as u64 + 1_000_000_000 }

const fn crc_table(poly: u32) -> [u32; 256] { let mut t = [0; 256]; let mut i = 0; while i < 256 { let mut c = i as u32; let mut k = 0; while k < 8 { c = c >> 1 ^ if c & 1 != 0 { poly } else { 0 }; k += 1; } t[i] = c; i += 1; } t }
static CRC: [[u32; 256]; 2] = [crc_table(0xedb88320), crc_table(0x82f63b78)];
fn crc(mut c: u32, v: u64, n: u32, castagnoli: bool) -> u32 { let t = &CRC[castagnoli as usize]; for k in 0..n { c = c >> 8 ^ t[(c as u8 ^ (v >> (k * 8)) as u8) as usize]; } c }

#[inline(always)] pub(super) unsafe fn rd(a: u64, sz: u32) -> u64 { unsafe { match sz { 0 => *(a as *const u8) as u64, 1 => (a as *const u16).read_unaligned() as u64, 2 => (a as *const u32).read_unaligned() as u64, _ => (a as *const u64).read_unaligned() } } }
#[inline(always)] pub(super) unsafe fn wr(a: u64, sz: u32, v: u64) { unsafe { match sz { 0 => *(a as *mut u8) = v as u8, 1 => (a as *mut u16).write_unaligned(v as u16), 2 => (a as *mut u32).write_unaligned(v as u32), _ => (a as *mut u64).write_unaligned(v) } } }
#[inline(always)] pub(super) unsafe fn rdv(a: u64, sz: u32) -> u128 { unsafe { if sz == 4 { (a as *const u128).read_unaligned() } else { rd(a, sz) as u128 } } }
#[inline(always)] pub(super) unsafe fn wrv(a: u64, sz: u32, v: u128) { unsafe { if sz == 4 { (a as *mut u128).write_unaligned(v) } else { wr(a, sz, v as u64) } } }

pub unsafe fn load(a: u64, sz: u32) -> u64 { unsafe { match sz { 0 => (*(a as *const AtomicU8)).load(SeqCst) as u64, 1 => (*(a as *const AtomicU16)).load(SeqCst) as u64, 2 => (*(a as *const AtomicU32)).load(SeqCst) as u64, _ => (*(a as *const AtomicU64)).load(SeqCst) } } }
pub unsafe fn store(a: u64, sz: u32, v: u64) { unsafe { match sz { 0 => (*(a as *const AtomicU8)).store(v as u8, SeqCst), 1 => (*(a as *const AtomicU16)).store(v as u16, SeqCst), 2 => (*(a as *const AtomicU32)).store(v as u32, SeqCst), _ => (*(a as *const AtomicU64)).store(v, SeqCst) } } }
/// Сравнить и заменить; возвращает то, что лежало.
pub unsafe fn cas(a: u64, sz: u32, e: u64, n: u64) -> u64 {
    macro_rules! c { ($t:ty, $i:ty) => { match (*(a as *const $t)).compare_exchange(e as $i, n as $i, SeqCst, SeqCst) { Ok(x) | Err(x) => x as u64 } } }
    unsafe { match sz { 0 => c!(AtomicU8, u8), 1 => c!(AtomicU16, u16), 2 => c!(AtomicU32, u32), _ => c!(AtomicU64, u64) } }
}
#[cfg(target_arch = "aarch64")]
pub unsafe fn cas16(a: u64, e: u128, n: u128) -> u128 {
    let (mut l, mut h) = (e as u64, (e >> 64) as u64);
    unsafe { std::arch::asm!("caspal x4, x5, x6, x7, [{a}]", a = in(reg) a, inout("x4") l, inout("x5") h, in("x6") n as u64, in("x7") (n >> 64) as u64) };
    l as u128 | (h as u128) << 64
}
#[cfg(target_arch = "x86_64")]
pub unsafe fn cas16(a: u64, e: u128, n: u128) -> u128 {
    #[target_feature(enable = "cmpxchg16b")]
    unsafe fn f(a: u64, e: u128, n: u128) -> u128 { unsafe { std::arch::x86_64::cmpxchg16b(a as *mut u128, e, n, SeqCst, SeqCst) } }
    unsafe { f(a, e, n) }
}
