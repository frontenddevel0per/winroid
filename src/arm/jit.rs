//! Транслятор ARM64 → x86-64. Единица — прямой участок кода до перехода; участки прыгают друг в друга сами.
//!
//! r15 — состояние процессора (`Cpu`), r14 — ячейки переходов между участками, rax/rcx/rdx — рабочие, остальные
//! десять держат регистры ARM внутри участка. Чего транслятор не умеет, то выполняет интерпретатор (`slow`), поэтому
//! ответ всегда один и тот же — это и проверяет тест.
use super::{asm::*, cpu::{bitmask, flags, Cpu, Ev}};
use std::{collections::{BTreeMap, HashMap}, mem::offset_of, sync::{atomic::{AtomicU64, Ordering::*}, Mutex, OnceLock}};
use Rm::{Abs, M, R, X};

const CPU: u8 = 15; const LINKS: u8 = 14;
const POOL: [u8; 10] = [RBX, RSI, RDI, 8, 9, 10, 11, 12, 13, RBP];
const PC: i32 = offset_of!(Cpu, pc) as i32; const NZCV: i32 = offset_of!(Cpu, nzcv) as i32; const TPIDR: i32 = offset_of!(Cpu, tpidr) as i32;
fn xr(g: u32) -> Rm { M(CPU, g as i32 * 8) }
fn vr(g: u32) -> Rm { M(CPU, offset_of!(Cpu, v) as i32 + g as i32 * 16) }
fn vh(g: u32) -> Rm { M(CPU, offset_of!(Cpu, v) as i32 + g as i32 * 16 + 8) }
fn ve(g: u32, z: u32, ix: u32) -> Rm { M(CPU, offset_of!(Cpu, v) as i32 + g as i32 * 16 + (ix << z) as i32) }
fn rep8(x: u8) -> u128 { u128::from_le_bytes([x; 16]) }
#[inline(always)] fn b(i: u32, hi: u32, lo: u32) -> u32 { (i >> lo) & ((1u32 << (hi - lo + 1)) - 1) }
#[inline(always)] fn bit(i: u32, n: u32) -> bool { i >> n & 1 != 0 }
#[inline(always)] fn sx(x: u64, bits: u32) -> i64 { ((x << (64 - bits)) as i64) >> (64 - bits) }

/// Чьи флаги сейчас в процессоре: ничьи, как у ARM, после вычитания (перенос наоборот).
#[derive(PartialEq, Clone, Copy)]
enum Hf { None, Arm, Sub }
struct Tr { a: Asm, pc: u64, map: [Option<u8>; 32], own: [Option<u32>; 16], dirty: [bool; 16], used: [u32; 16], pin: u16, tick: u32, hf: Hf, konst: [Option<u64>; 32], links: Vec<Link>, first: i32, out: u64, need: bool, cold: Vec<Cold> }
/// Редкий исход команды (NaN, переполнение): всю её повторяет интерпретатор.
struct Cold { from: usize, back: usize, i: u32, own: [Option<u32>; 16], dirty: [bool; 16] }
struct Link { off: i32, stub: u64, to: u64 }

/// Читает ли инструкция флаги и заменяет ли их целиком.
fn flag_use(i: u32) -> (bool, bool) {
    match b(i, 28, 25) {
        8 | 9 => (false, b(i, 25, 23) == 2 && bit(i, 29) || b(i, 25, 23) == 4 && b(i, 30, 29) == 3),
        10 | 11 => (b(i, 31, 29) == 2 || b(i, 31, 24) == 0xd5, false),
        4 | 6 | 12 | 14 => (false, false),
        5 | 13 => match b(i, 28, 24) { 0b01010 => (false, b(i, 30, 29) == 3), 0b01011 => (false, bit(i, 29)), 0b11010 => match b(i, 23, 21) { 6 => (false, false), 0 => (true, bit(i, 29)), _ => (true, false) }, _ => (false, false) },
        7 | 15 => (b(i, 28, 24) == 0b11110 && bit(i, 21), false), // fcsel, fccmp; fcmp флаги ставит, но это неважно
        _ => (true, false),
    }
}
/// Нужны ли флаги коду по адресу `pc`: смотрим несколько инструкций вперёд.
fn alive(mut pc: u64) -> bool { for _ in 0..10 { let i = unsafe { *(pc as *const u32) }; let (r, w) = flag_use(i); if r { return true } if w { return false } if matches!(b(i, 28, 25), 10 | 11) { return true } pc += 4; } true }

enum Go { Next, End, Slow }
impl Tr {
    // ---- регистры ----
    fn host(&mut self) -> u8 {
        let mut best = POOL[0]; let mut old = u32::MAX;
        for &h in &POOL { if self.pin >> h & 1 != 0 { continue } if self.own[h as usize].is_none() { best = h; break } if self.used[h as usize] < old { old = self.used[h as usize]; best = h; } }
        if let Some(g) = self.own[best as usize].take() { if self.dirty[best as usize] { self.a.store(true, xr(g), best); self.dirty[best as usize] = false; } self.map[g as usize] = None; }
        self.pin |= 1 << best; best
    }
    fn touch(&mut self, h: u8) -> u8 { self.tick += 1; self.used[h as usize] = self.tick; self.pin |= 1 << h; h }
    /// Регистр ARM (31 — sp) в регистре процессора.
    fn get(&mut self, g: u32) -> u8 {
        if let Some(h) = self.map[g as usize] { return self.touch(h) }
        let h = self.host(); if let Some(k) = self.konst[g as usize] { self.a.imm(h, k) } else { self.a.load(true, h, xr(g)); } self.map[g as usize] = Some(h); self.own[h as usize] = Some(g); self.touch(h)
    }
    /// Место под новое значение.
    fn def(&mut self, g: u32) -> u8 {
        self.konst[g as usize] = None;
        let h = match self.map[g as usize] { Some(h) => h, None => { let h = self.host(); self.map[g as usize] = Some(h); self.own[h as usize] = Some(g); h } };
        self.dirty[h as usize] = true; self.touch(h)
    }
    /// Записать готовый результат из rax/rcx/rdx; 31 — в никуда.
    fn put(&mut self, g: u32, from: u8, w: bool) { if g != 31 { let h = self.def(g); self.a.mov(w, h, from); } }
    fn put_sp(&mut self, g: u32, from: u8, w: bool) { let h = self.def(g); self.a.mov(w, h, from); }
    /// Значение (31 — ноль) в рабочий регистр. Флаги не трогает.
    fn to(&mut self, d: u8, g: u32, w: bool) { if g == 31 { self.a.imm(d, 0) } else { let h = self.get(g); if d == h { return } self.a.mov(w, d, h) } }
    fn set_const(&mut self, g: u32, v: u64) { if g != 31 { let h = self.def(g); self.a.imm(h, v); self.konst[g as usize] = Some(v); } }
    fn flush(&mut self) { for h in POOL { if self.dirty[h as usize] { let g = self.own[h as usize].unwrap(); self.a.store(true, xr(g), h); self.dirty[h as usize] = false; } } }
    fn forget(&mut self) { self.map = [None; 32]; self.own = [None; 16]; self.dirty = [false; 16]; self.konst = [None; 32]; self.hf = Hf::None; }

    // ---- флаги ----
    fn save(&mut self, k: Hf) {
        self.hf = k; if !self.need { return }
        if k == Hf::Sub { self.a.raw(&[0xf5]); self.hf = Hf::Arm; } // cmc
        self.a.raw(&[0x9f, 0x0f, 0x90, 0xc0]); self.a.store(false, M(CPU, NZCV), RAX); // lahf; seto al
    }
    /// Условие ARM → условие x86; портит rax, если флагов в процессоре нет.
    fn cond(&mut self, c: u32) -> u8 {
        if self.hf == Hf::None { self.a.load(false, RAX, M(CPU, NZCV)); self.a.raw(&[0x04, 0x7f, 0x9e]); self.hf = Hf::Arm; } // add al, 127; sahf
        let r = match c >> 1 { 0 => E, 1 => if self.hf == Hf::Sub { AE } else { B }, 2 => S, 3 => O, 4 => { if self.hf == Hf::Arm { self.a.raw(&[0xf5]); self.hf = Hf::Sub; } A } 5 => GE, _ => G };
        r ^ (c & 1) as u8
    }
    /// Перенос ARM → CF.
    fn carry(&mut self) { self.a.op(0, false, &[0x0f, 0xba], 4, M(CPU, NZCV), 1, false); self.a.raw(&[8]); }

    // ---- выходы ----
    fn exit_to(&mut self, to: u64) {
        let off = self.first + self.links.len() as i32 * 8; self.links.push(Link { off, stub: 0, to }); self.a.op(0, false, &[0xff], 4, M(LINKS, off), 0, false);
    }
    /// Переход по адресу из rax.
    fn exit_rax(&mut self) {
        self.a.store(true, M(CPU, PC), RAX); self.a.mov(false, RCX, RAX); self.a.sh(false, SHR, RCX, 2); self.a.alui(false, AND, R(RCX), SLOTS as i32 - 1); self.a.sh(false, SHL, RCX, 4); self.a.alu(true, ADD, RCX, M(CPU, offset_of!(Cpu, table) as i32));
        self.a.op(0, true, &[0x3b], RAX, M(RCX, 0), 0, false); let miss = self.a.jcc(NE); self.a.op(0, false, &[0xff], 4, M(RCX, 8), 0, false); self.a.land(miss); self.a.imm(RAX, 0); let o = self.out; self.a.jmp_to(o);
    }
    /// Отдать инструкцию по адресу `pc` основному циклу.
    fn exit_here(&mut self) { let pc = self.pc; self.a.imm(RAX, pc); self.a.store(true, M(CPU, PC), RAX); self.a.imm(RAX, 1); let o = self.out; self.a.jmp_to(o); }
    /// Выполнить инструкцию интерпретатором.
    fn slow(&mut self, i: u32) {
        self.flush(); self.forget();
        if stats() { self.a.imm(RAX, count(i)); self.a.op(0, true, &[0xff], 0, M(RAX, 0), 0, false); }
        self.a.mov(true, RDI, CPU); self.a.imm(RSI, i as u64); self.a.imm(RAX, step as *const () as u64); self.a.op(0, false, &[0xff], 2, R(RAX), 0, false); self.a.test(false, RAX, RAX); let ok = self.a.jcc(E); self.exit_here(); self.a.land(ok);
    }

    // ---- инструкции ----
    fn one(&mut self, i: u32) -> Go {
        match b(i, 28, 25) { 8 | 9 => self.dp_imm(i), 10 | 11 => self.branch(i), 4 | 6 | 12 | 14 => self.ldst(i), 5 | 13 => self.dp_reg(i), 7 | 15 => self.simd(i), _ => Go::Slow }
    }
    fn dp_imm(&mut self, i: u32) -> Go {
        let (rd, rn, sf) = (b(i, 4, 0), b(i, 9, 5), bit(i, 31));
        match b(i, 25, 23) {
            0 | 1 => { let imm = sx(((b(i, 23, 5) << 2) | b(i, 30, 29)) as u64, 21); let v = if sf { (self.pc & !0xfff).wrapping_add((imm << 12) as u64) } else { self.pc.wrapping_add(imm as u64) }; self.set_const(rd, v) }
            2 => {
                let imm = (b(i, 21, 10) << if bit(i, 22) { 12 } else { 0 }) as i32; let sub = bit(i, 30);
                if let (Some(k), false, true) = (self.konst[rn as usize], bit(i, 29), sf) { let v = if sub { k.wrapping_sub(imm as u64) } else { k.wrapping_add(imm as u64) }; let h = self.def(rd); self.a.imm(h, v); self.konst[rd as usize] = Some(v); return Go::Next }
                let n = self.get(rn);
                if !bit(i, 29) { let h = self.def(rd); if imm == 0 { self.a.mov(sf, h, n) } else { self.a.lea(sf, h, M(n, if sub { -imm } else { imm })) } return Go::Next }
                if rd == 31 && sub { self.a.alui(sf, CMP, R(n), imm) }
                else if rd == rn && rd != 31 { let h = self.def(rd); self.a.alui(sf, if sub { SUB } else { ADD }, R(h), imm); }
                else { self.a.mov(sf, RAX, n); self.a.alui(sf, if sub { SUB } else { ADD }, R(RAX), imm); self.put(rd, RAX, sf); }
                self.save(if sub { Hf::Sub } else { Hf::Arm });
            }
            4 => {
                let Some((m, _)) = bitmask(b(i, 22, 22), b(i, 15, 10), b(i, 21, 16), sf) else { return Go::Slow }; if m == !0 { return Go::Slow }
                let m = if sf { m } else { m as u32 as u64 }; let op = b(i, 30, 29);
                if op == 1 && rn == 31 { if rd != 31 { self.set_const(rd, m) } else { let h = self.def(31); self.a.imm(h, m); } return Go::Next }
                self.to(RAX, rn, sf); let aop = match op { 0 | 3 => AND, 1 => OR, _ => XOR };
                if !sf { self.a.alui(false, aop, R(RAX), m as i32) } else if m as i32 as i64 as u64 == m { self.a.alui(true, aop, R(RAX), m as i32) } else if op == 0 && m >> 32 == 0 { self.a.alui(false, AND, R(RAX), m as i32) } else { self.a.imm(RCX, m); self.a.alu(true, aop, RAX, R(RCX)); }
                self.hf = Hf::None; if op == 3 { self.put(rd, RAX, sf); self.save(Hf::Arm); } else { self.put_sp(rd, RAX, sf) }
            }
            5 => {
                let (hw, imm) = (b(i, 22, 21) * 16, b(i, 20, 5) as u64); if !sf && hw > 16 { return Go::Slow } let w = |v: u64| if sf { v } else { v as u32 as u64 };
                match b(i, 30, 29) {
                    0 => self.set_const(rd, w(!(imm << hw))), 2 => self.set_const(rd, imm << hw), 1 => return Go::Slow,
                    _ => { if rd == 31 { return Go::Next } if let Some(k) = self.konst[rd as usize] { self.set_const(rd, w(k & !(0xffff << hw) | imm << hw)); return Go::Next }
                        self.hf = Hf::None; self.to(RAX, rd, sf); self.a.imm(RCX, !(0xffffu64 << hw)); self.a.alu(true, AND, RAX, R(RCX)); if imm != 0 { self.a.imm(RCX, imm << hw); self.a.alu(true, OR, RAX, R(RCX)); } self.put(rd, RAX, sf); }
                }
            }
            6 => {
                let (r, s, n) = (b(i, 21, 16), b(i, 15, 10), b(i, 22, 22)); if n != sf as u32 || (!sf && (r > 31 || s > 31)) { return Go::Slow }
                let sz = if sf { 64 } else { 32 }; let op = b(i, 30, 29); if op == 3 { return Go::Slow } self.hf = Hf::None;
                if op != 1 {
                    if rn != 31 && r == 0 && matches!(s, 7 | 15 | 31) && !(s == 31 && !sf) { let h = self.get(rn); let z = s / 16 + (s == 15) as u32; let z = if s == 31 { 2 } else { z }; if op == 2 { self.a.load_sz(z, RAX, R(h)) } else { self.a.load_sx(z, sf, RAX, R(h)) } self.put(rd, RAX, sf); return Go::Next }
                    self.to(RAX, rn, sf); let up = sz - 1 - s; let down = if s >= r { up + r } else { up - (sz - r) }; let right = if op == 0 { SAR } else { SHR };
                    self.a.sh(sf, SHL, RAX, up as u8); self.a.sh(sf, right, RAX, down as u8); self.put(rd, RAX, sf);
                } else {
                    if rd == 31 { return Go::Next } let (mask, lsb) = if s >= r { ((!0u64 >> (63 - (s - r))), 0) } else { (!0u64 >> (63 - s), sz - r) };
                    self.to(RAX, rn, sf); if s >= r { self.a.sh(sf, SHR, RAX, r as u8); } self.a.imm(RCX, mask); self.a.alu(true, AND, RAX, R(RCX)); self.a.sh(true, SHL, RAX, lsb as u8);
                    self.to(RDX, rd, sf); self.a.imm(RCX, !(mask << lsb)); self.a.alu(true, AND, RDX, R(RCX)); self.a.alu(true, OR, RAX, R(RDX)); self.put(rd, RAX, sf);
                }
            }
            7 => {
                let (l, sz) = (b(i, 15, 10), if sf { 64 } else { 32 }); if b(i, 30, 29) != 0 || bit(i, 21) || bit(i, 22) != sf || l >= sz { return Go::Slow }
                self.hf = Hf::None; let rm = b(i, 20, 16); self.to(RAX, rm, sf);
                if l != 0 { self.to(RCX, rn, sf); self.a.op(0, sf, &[0x0f, 0xac], RCX, R(RAX), 1, false); self.a.raw(&[l as u8]); } self.put(rd, RAX, sf);
            }
            _ => return Go::Slow,
        }
        Go::Next
    }
    fn dp_reg(&mut self, i: u32) -> Go {
        let (rd, rn, rm, sf, op) = (b(i, 4, 0), b(i, 9, 5), b(i, 20, 16), bit(i, 31), b(i, 30, 29));
        match b(i, 28, 24) {
            0b01010 | 0b01011 if b(i, 24, 24) == 0 || !bit(i, 21) => {
                let (ty, n) = (b(i, 23, 22), b(i, 15, 10)); if !sf && n > 31 { return Go::Slow } let sop = [SHL, SHR, SAR, ROR][ty as usize];
                if bit(i, 24) {
                    if ty == 3 { return Go::Slow } let (sub, s) = (op & 2 != 0, op & 1 != 0);
                    if !s && !sub && ty == 0 && n < 4 && rn != 31 && rm != 31 { let (x, y) = (self.get(rn), self.get(rm)); if rd != 31 { let h = self.def(rd); self.a.lea(sf, h, X(x, y, n as u8, 0)); } return Go::Next }
                    if s && rd == 31 && n == 0 && rn != 31 && rm != 31 && sub { let (x, y) = (self.get(rn), self.get(rm)); self.a.alu(sf, CMP, x, R(y)); self.save(Hf::Sub); return Go::Next }
                    self.to(RCX, rm, sf); self.a.sh(sf, sop, RCX, n as u8); self.to(RAX, rn, sf); self.a.alu(sf, if sub { SUB } else { ADD }, RAX, R(RCX)); self.hf = Hf::None; self.put(rd, RAX, sf); if s { self.save(if sub { Hf::Sub } else { Hf::Arm }); }
                } else {
                    let inv = bit(i, 21);
                    if op == 1 && rn == 31 && n == 0 { if rd == 31 { return Go::Next } self.to(RAX, rm, sf); if inv { self.a.not(sf, RAX); } self.put(rd, RAX, sf); return Go::Next }
                    self.to(RCX, rm, sf); self.a.sh(sf, sop, RCX, n as u8); if inv { self.a.not(sf, RCX); } self.to(RAX, rn, sf); self.a.alu(sf, match op { 0 | 3 => AND, 1 => OR, _ => XOR }, RAX, R(RCX)); self.hf = Hf::None; self.put(rd, RAX, sf); if op == 3 { self.save(Hf::Arm); }
                }
            }
            0b01011 => {
                let (ty, sh) = (b(i, 15, 13), b(i, 12, 10)); if sh > 4 || b(i, 23, 22) != 0 { return Go::Slow } let (sub, s) = (op & 2 != 0, op & 1 != 0);
                self.ext(RCX, rm, ty, sh); let h = self.get(rn); self.a.mov(sf, RAX, h); self.a.alu(sf, if sub { SUB } else { ADD }, RAX, R(RCX)); self.hf = Hf::None;
                if s { self.put(rd, RAX, sf); self.save(if sub { Hf::Sub } else { Hf::Arm }); } else { self.put_sp(rd, RAX, sf) }
            }
            0b11010 => match b(i, 23, 21) {
                0 if b(i, 15, 10) == 0 => {
                    let sub = op & 2 != 0; self.to(RCX, rm, sf); self.to(RAX, rn, sf); self.carry(); if sub { self.a.raw(&[0xf5]); } self.a.alu(sf, if sub { SBB } else { ADC }, RAX, R(RCX)); self.hf = Hf::None; self.put(rd, RAX, sf); if op & 1 != 0 { self.save(if sub { Hf::Sub } else { Hf::Arm }); }
                }
                2 if op & 1 != 0 && !bit(i, 10) && !bit(i, 4) => {
                    let c = b(i, 15, 12); let sub = op & 2 != 0; let y = if bit(i, 11) || rm == 31 { None } else { Some(self.get(rm)) }; self.to(RDX, rn, sf);
                    let cc = if c < 14 { Some(self.cond(c)) } else { None }; let no = cc.map(|c| self.a.jcc(c ^ 1));
                    let op = if sub { CMP } else { ADD }; match y { Some(y) => self.a.alu(sf, op, RDX, R(y)), None => self.a.alui(sf, op, R(RDX), if bit(i, 11) { rm as i32 } else { 0 }) }
                    let k = self.need; self.need = true; self.save(if sub { Hf::Sub } else { Hf::Arm }); self.need = k;
                    if let Some(no) = no { let end = self.a.jmp(); self.a.land(no); self.a.movi(false, M(CPU, NZCV), flags(b(i, 3, 0)) as i32); self.a.land(end); self.hf = Hf::None; }
                }
                4 if op & 1 == 0 && !bit(i, 11) => {
                    let c = b(i, 15, 12); if c >= 14 { self.to(RAX, rn, sf); self.put(rd, RAX, sf); return Go::Next }
                    let (inv, inc) = (op & 2 != 0, bit(i, 10));
                    self.to(RDX, rm, sf); if inv { self.a.not(sf, RDX); } if inc { self.a.lea(sf, RDX, M(RDX, 1)); }
                    self.to(RCX, rn, sf); let cc = self.cond(c); self.a.cmov(sf, cc ^ 1, RCX, R(RDX)); self.put(rd, RCX, sf);
                }
                6 if op == 0 => match b(i, 15, 10) {
                    2 | 3 => {
                        let signed = bit(i, 10); self.hf = Hf::None; self.to(RAX, rn, sf); self.to(RCX, rm, sf); self.a.test(sf, RCX, RCX); let z = self.a.jcc(E);
                        if signed { self.a.alui(sf, CMP, R(RCX), -1); let m1 = self.a.jcc(E); if sf { self.a.raw(&[0x48, 0x99]) } else { self.a.raw(&[0x99]) } self.a.op(0, sf, &[0xf7], 7, R(RCX), 0, false); let e = self.a.jmp(); self.a.land(m1); self.a.neg(sf, RAX); let e2 = self.a.jmp(); self.a.land(z); self.a.imm(RAX, 0); self.a.land(e); self.a.land(e2); }
                        else { self.a.imm(RDX, 0); self.a.op(0, sf, &[0xf7], 6, R(RCX), 0, false); let e = self.a.jmp(); self.a.land(z); self.a.imm(RAX, 0); self.a.land(e); }
                        self.put(rd, RAX, sf);
                    }
                    k @ 8..=11 => { self.hf = Hf::None; self.to(RCX, rm, sf); self.to(RAX, rn, sf); self.a.shcl(sf, [SHL, SHR, SAR, ROR][k as usize - 8], RAX); self.put(rd, RAX, sf); }
                    k @ 20..=23 if (k == 23) == sf => { // CRC32C — команда SSE4.2
                        self.to(RAX, rn, false); self.to(RCX, rm, true); self.crc32c(k & 3); self.put(rd, RAX, false);
                    }
                    _ => return Go::Slow,
                },
                6 if op == 2 && rm == 0 => match (b(i, 15, 10), sf) {
                    (0, _) => { self.hf = Hf::None; self.to(RAX, rn, sf);
                        for (s, m) in [(1, 0x5555555555555555u64), (2, 0x3333333333333333), (4, 0x0f0f0f0f0f0f0f0f)] { self.a.mov(true, RDX, RAX); self.a.sh(true, SHR, RDX, s); self.a.imm(RCX, m); self.a.alu(true, AND, RAX, R(RCX)); self.a.alu(true, AND, RDX, R(RCX)); self.a.sh(true, SHL, RAX, s); self.a.alu(true, OR, RAX, R(RDX)); }
                        self.bswap(sf); self.put(rd, RAX, sf); }
                    (2, false) | (3, true) => { self.to(RAX, rn, sf); self.bswap(sf); self.put(rd, RAX, sf); }
                    (2, true) => { self.hf = Hf::None; self.to(RAX, rn, true); self.bswap(true); self.a.sh(true, ROR, RAX, 32); self.put(rd, RAX, true); }
                    (1, _) => { self.hf = Hf::None; self.to(RAX, rn, sf); self.a.mov(true, RDX, RAX); self.a.imm(RCX, 0x00ff00ff00ff00ff); self.a.sh(true, SHR, RDX, 8); self.a.alu(true, AND, RAX, R(RCX)); self.a.alu(true, AND, RDX, R(RCX)); self.a.sh(true, SHL, RAX, 8); self.a.alu(true, OR, RAX, R(RDX)); self.put(rd, RAX, sf); }
                    (4, _) => { self.hf = Hf::None; self.to(RAX, rn, sf); self.clz(sf); self.put(rd, RAX, false); }
                    (5, _) => { self.hf = Hf::None; self.to(RAX, rn, sf); self.a.mov(sf, RDX, RAX); self.a.sh(sf, SAR, RDX, if sf { 63 } else { 31 }); self.a.alu(sf, XOR, RAX, R(RDX)); self.clz(sf); self.a.alui(false, SUB, R(RAX), 1); self.put(rd, RAX, false); }
                    _ => return Go::Slow,
                },
                _ => return Go::Slow,
            },
            0b11011 if op == 0 => {
                let ra = b(i, 14, 10); let sub = bit(i, 15); let k = b(i, 23, 21); self.hf = Hf::None;
                match (k, sf) {
                    (0, _) => { self.to(RAX, rn, sf); if rm == 31 { self.a.imm(RAX, 0) } else { let h = self.get(rm); self.a.op(0, sf, &[0x0f, 0xaf], RAX, R(h), 0, false); } }
                    (1, true) | (5, true) => { for (d, g) in [(RAX, rn), (RCX, rm)] { if g == 31 { self.a.imm(d, 0) } else { let h = self.get(g); if k == 1 { self.a.load_sx(2, true, d, R(h)) } else { self.a.op(0, false, &[0x8b], d, R(h), 0, false) } } } self.a.op(0, true, &[0x0f, 0xaf], RAX, R(RCX), 0, false); }
                    (2, true) | (6, true) if !sub => { self.to(RAX, rn, true); self.to(RCX, rm, true); self.a.op(0, true, &[0xf7], if k == 2 { 5 } else { 4 }, R(RCX), 0, false); self.put(rd, RDX, true); return Go::Next }
                    _ => return Go::Slow,
                }
                if ra == 31 { if sub { self.a.neg(sf, RAX); } } else { let h = self.get(ra); if sub { self.a.mov(sf, RCX, h); self.a.alu(sf, SUB, RCX, R(RAX)); self.a.mov(sf, RAX, RCX); } else { self.a.alu(sf, ADD, RAX, R(h)); } }
                self.put(rd, RAX, sf);
            }
            _ => return Go::Slow,
        }
        Go::Next
    }
    fn crc32c(&mut self, z: u32) { if z == 1 { self.a.raw(&[0x66]); } self.a.raw(&[0xf2]); if z == 3 { self.a.raw(&[0x48]); } self.a.raw(&[0x0f, 0x38, if z == 0 { 0xf0 } else { 0xf1 }, 0xc1]); }
    fn bswap(&mut self, w: bool) { if w { self.a.raw(&[0x48]); } self.a.raw(&[0x0f, 0xc8]); }
    /// rax → число нулей сверху.
    fn clz(&mut self, w: bool) { let n = if w { 63 } else { 31 }; self.a.op(0, w, &[0x0f, 0xbd], RAX, R(RAX), 0, false); self.a.imm(RCX, n * 2 + 1); self.a.cmov(false, E, RAX, R(RCX)); self.a.alui(false, XOR, R(RAX), n as i32); }
    fn ext(&mut self, d: u8, g: u32, ty: u32, sh: u32) {
        if g == 31 { self.a.imm(d, 0); return } let h = self.get(g);
        match ty { 0..=2 => self.a.load_sz(ty, d, R(h)), 3 | 7 => self.a.mov(true, d, h), _ => self.a.load_sx(ty - 4, true, d, R(h)) }
        if sh != 0 { self.hf = Hf::None; self.a.sh(true, SHL, d, sh as u8); }
    }

    fn branch(&mut self, i: u32) -> Go {
        let to = |s: &Tr, off: i64| s.pc.wrapping_add(off as u64); let next = self.pc + 4;
        match b(i, 31, 29) {
            0 | 4 => { if i >> 31 != 0 { self.set_const(30, next); } self.flush(); let t = to(self, sx(b(i, 25, 0) as u64, 26) * 4); self.exit_to(t) }
            1 | 5 => {
                let (sf, rt) = (bit(i, 31), b(i, 4, 0)); let (t, cc);
                if rt == 31 { self.a.imm(RAX, 0); } let h = if rt == 31 { RAX } else { self.get(rt) }; self.flush();
                if !bit(i, 25) { self.a.test(sf, h, h); cc = if bit(i, 24) { NE } else { E }; t = to(self, sx(b(i, 23, 5) as u64, 19) * 4); }
                else { let n = (sf as u32) << 5 | b(i, 23, 19); self.a.op(0, sf, &[0x0f, 0xba], 4, R(h), 1, false); self.a.raw(&[n as u8]); cc = if bit(i, 24) { B } else { AE }; t = to(self, sx(b(i, 18, 5) as u64, 14) * 4); }
                let j = self.a.jcc(cc); self.exit_to(next); self.a.land(j); self.exit_to(t);
            }
            2 if b(i, 25, 24) == 0 && !bit(i, 4) => {
                let c = b(i, 3, 0); let t = to(self, sx(b(i, 23, 5) as u64, 19) * 4); if c >= 14 { self.flush(); self.exit_to(t); return Go::End }
                let cc = self.cond(c); self.flush(); let j = self.a.jcc(cc); self.exit_to(next); self.a.land(j); self.exit_to(t);
            }
            6 if b(i, 25, 24) == 1 => {
                if b(i, 21, 19) == 0 && b(i, 15, 12) == 2 { return Go::Next }
                if b(i, 21, 19) == 0 && b(i, 15, 12) == 3 && matches!(b(i, 7, 5), 4 | 5) { if b(i, 11, 8) & 3 != 1 { self.a.raw(&[0x0f, 0xae, 0xf0]); } return Go::Next } // DMB/DSB → mfence; только чтение — порядок и так держится
                if i & 0xffffffe0 == 0xd53bd040 { let rt = b(i, 4, 0); if rt != 31 { let h = self.def(rt); self.a.load(true, h, M(CPU, TPIDR)); } return Go::Next }
                if i & 0xffffffe0 == 0xd53b00e0 { self.set_const(b(i, 4, 0), 4); return Go::Next } // DCZID
                if i & 0xffffffe0 == 0xd50b7420 { // DC ZVA
                    self.hf = Hf::None; self.to(RAX, b(i, 4, 0), true); self.a.alui(true, AND, R(RAX), -64); self.sse(0, &[0x0f, 0x57], 0, R(0)); for k in 0..4 { self.a.op(0, false, &[0x0f, 0x11], 0, M(RAX, k * 16), 0, false); } return Go::Next
                }
                return Go::Slow;
            }
            6 if b(i, 25, 24) >= 2 => {
                if b(i, 20, 16) != 31 || b(i, 15, 10) != 0 || b(i, 4, 0) != 0 || b(i, 24, 21) > 2 { self.flush(); self.exit_here(); return Go::End }
                self.to(RAX, b(i, 9, 5), true); if b(i, 24, 21) == 1 { self.a.mov(true, RDX, RAX); self.set_const(30, next); self.a.mov(true, RAX, RDX); } self.flush(); self.exit_rax();
            }
            _ => { self.flush(); self.exit_here() }
        }
        Go::End
    }

    fn ldst(&mut self, i: u32) -> Go {
        let (rt, rn, v) = (b(i, 4, 0), b(i, 9, 5), bit(i, 26));
        match (b(i, 29, 28), bit(i, 24)) {
            (0, _) if v && !bit(i, 31) => return self.structs(i),
            (0, false) if !v && bit(i, 23) && !bit(i, 21) => { // LDAR, STLR
                let sz = b(i, 31, 30); let n = self.get(rn);
                if bit(i, 22) { if rt == 31 { self.a.load_sz(sz, RAX, M(n, 0)) } else { let h = self.def(rt); self.a.load_sz(sz, h, M(n, 0)); } }
                else { self.to(RAX, rt, true); match sz { 0 => self.a.op(0, false, &[0x86], RAX, M(n, 0), 0, true), 1 => self.a.op(0x66, false, &[0x87], RAX, M(n, 0), 0, false), z => self.a.op(0, z == 3, &[0x87], RAX, M(n, 0), 0, false) } }
            }
            (0, false) if !v && !bit(i, 21) && b(i, 31, 30) >= 2 => { // LDXR, STXR
                let w = b(i, 31, 30) == 3; let (ex, val) = (offset_of!(Cpu, excl) as i32, offset_of!(Cpu, excl_val) as i32); let n = self.get(rn); self.hf = Hf::None;
                if bit(i, 22) { self.a.load(w, RAX, M(n, 0)); self.a.store(true, M(CPU, ex), n); self.a.store(true, M(CPU, val), RAX); self.a.movi(true, M(CPU, val + 8), 0); self.put(rt, RAX, true) }
                else {
                    let rs = b(i, 20, 16); self.to(RDX, rt, true); self.a.mov(true, RCX, n); self.a.load(w, RAX, M(CPU, val)); self.a.alu(true, CMP, RCX, M(CPU, ex)); let no = self.a.jcc(NE);
                    self.a.raw(&[0xf0]); self.a.op(0, w, &[0x0f, 0xb1], RDX, M(RCX, 0), 0, false); self.a.land(no); self.a.op(0, false, &[0x0f, 0x90 | NE], 0, R(RAX), 0, true); self.a.load_sz(0, RAX, R(RAX));
                    self.a.movi(true, M(CPU, ex), 0); self.put(rs, RAX, true);
                }
            }
            (0, false) if !v && bit(i, 23) && bit(i, 21) && b(i, 31, 30) >= 2 => { // CAS
                let w = b(i, 31, 30) == 3; let rs = b(i, 20, 16); let n = self.get(rn); self.to(RAX, rs, w); self.to(RDX, rt, w); self.hf = Hf::None; self.a.raw(&[0xf0]); self.a.op(0, w, &[0x0f, 0xb1], RDX, M(n, 0), 0, false); self.put(rs, RAX, w)
            }
            (3, false) if !v && bit(i, 21) && b(i, 11, 10) == 0 && b(i, 31, 30) >= 2 && matches!(b(i, 15, 12), 0 | 8) => { // LDADD, SWP
                let w = b(i, 31, 30) == 3; let n = self.get(rn); self.to(RAX, b(i, 20, 16), w); self.hf = Hf::None;
                if bit(i, 15) { self.a.op(0, w, &[0x87], RAX, M(n, 0), 0, false) } else { self.a.raw(&[0xf0]); self.a.op(0, w, &[0x0f, 0xc1], RAX, M(n, 0), 0, false) } self.put(rt, RAX, w)
            }
            (1, false) => {
                let a = self.pc.wrapping_add((sx(b(i, 23, 5) as u64, 19) * 4) as u64); let o = b(i, 31, 30); self.a.imm(RCX, a);
                if v { if o == 3 { return Go::Slow } self.vload(rt, M(RCX, 0), o + 2) } else if o < 3 && rt != 31 { let h = self.def(rt); if o == 2 { self.a.load_sx(2, true, h, M(RCX, 0)) } else { self.a.load_sz(o + 2, h, M(RCX, 0)) } }
            }
            (2, _) => {
                let (opc, mode, load, rt2) = (b(i, 31, 30), b(i, 24, 23), bit(i, 22), b(i, 14, 10)); let sz = if v { opc + 2 } else if opc < 2 { 2 } else { 3 };
                if opc == 3 || (!v && opc == 1 && (!load || mode == 0)) { return Go::Slow }
                let off = (sx(b(i, 21, 15) as u64, 7) << sz) as i32; let n = self.get(rn); let d = if mode == 1 { 0 } else { off }; let k = 1 << sz;
                if v { if load { self.vread(0, M(n, d), sz); self.vread(1, M(n, d + k), sz); self.vkeep(rt, 0); self.vkeep(rt2, 1); } else { self.vstore(rt, M(n, d), sz); self.vstore(rt2, M(n, d + k), sz); } }
                else if load { for (r, d) in [(RAX, d), (RDX, d + k)] { if opc == 1 { self.a.load_sx(2, true, r, M(n, d)) } else { self.a.load_sz(sz, r, M(n, d)) } } self.put(rt, RAX, true); self.put(rt2, RDX, true); }
                else { for (r, d) in [(rt, d), (rt2, d + k)] { let h = if r == 31 { self.a.imm(RAX, 0); RAX } else { self.get(r) }; self.a.store_sz(sz, M(n, d), h); } }
                if mode & 1 != 0 { let n = self.get(rn); let h = self.def(rn); self.a.lea(true, h, M(n, off)); }
            }
            (3, up) => {
                let (size, opc) = (b(i, 31, 30), b(i, 23, 22)); let sz = if v { size | (opc & 2) << 1 } else { size }; if sz > 4 { return Go::Slow }
                let mut wb = None; let m;
                if up { let n = self.get(rn); m = M(n, (b(i, 21, 10) << sz) as i32) }
                else if bit(i, 21) {
                    if b(i, 11, 10) != 2 || !bit(i, 14) { return Go::Slow } let (rm, ty, sh) = (b(i, 20, 16), b(i, 15, 13), if bit(i, 12) { sz } else { 0 }); let n = self.get(rn);
                    if rm == 31 { m = M(n, 0) } else if sh < 4 { let x = self.get(rm); let x = if ty == 3 || ty == 7 { x } else { self.ext(RCX, rm, ty, 0); RCX }; m = X(n, x, sh as u8, 0) } else { self.ext(RCX, rm, ty, 0); self.hf = Hf::None; self.a.sh(true, SHL, RCX, 4); m = X(n, RCX, 0, 0) }
                } else {
                    let o = sx(b(i, 20, 12) as u64, 9) as i32; let n = self.get(rn);
                    m = match b(i, 11, 10) { 2 if v => return Go::Slow, 1 => { wb = Some(o); M(n, 0) } 3 => { wb = Some(o); M(n, o) } _ => M(n, o) };
                }
                if !v && size == 3 && opc == 2 { return if up || bit(i, 21) || b(i, 11, 10) == 0 { Go::Next } else { Go::Slow } } if !v && opc == 3 && sz > 1 { return Go::Slow }
                if v { if opc & 1 != 0 { self.vload(rt, m, sz) } else { self.vstore(rt, m, sz) } }
                else if opc == 0 { let h = if rt == 31 { self.a.imm(RAX, 0); RAX } else { self.get(rt) }; self.a.store_sz(sz, m, h) }
                else { let h = if rt == 31 { RAX } else if wb.is_some() { RAX } else { self.def(rt) }; if opc == 1 { self.a.load_sz(sz, h, m) } else { self.a.load_sx(sz, opc == 2, h, m) } if wb.is_some() { self.put(rt, RAX, true); } }
                if let Some(o) = wb { let n = self.get(rn); let h = self.def(rn); self.a.lea(true, h, M(n, o)); }
            }
            _ => return Go::Slow,
        }
        Go::Next
    }

    // ---- регистры V: всегда в памяти, xmm0…xmm5 — рабочие ----
    fn vread(&mut self, x: u8, m: Rm, sz: u32) { match sz { 0 | 1 => { self.a.load_sz(sz, RAX, m); self.a.op(0x66, false, &[0x0f, 0x6e], x, R(RAX), 0, false) } 2 => self.a.op(0xf3, false, &[0x0f, 0x10], x, m, 0, false), 3 => self.a.op(0xf2, false, &[0x0f, 0x10], x, m, 0, false), _ => self.a.op(0, false, &[0x0f, 0x10], x, m, 0, false) } }
    fn vkeep(&mut self, g: u32, x: u8) { self.a.op(0, false, &[0x0f, 0x29], x, vr(g), 0, false) }
    fn vload(&mut self, g: u32, m: Rm, sz: u32) { self.vread(0, m, sz); self.vkeep(g, 0) }
    fn vstore(&mut self, g: u32, m: Rm, sz: u32) { if sz == 4 { self.vget(0, g); self.a.op(0, false, &[0x0f, 0x11], 0, m, 0, false) } else { self.a.load(true, RAX, vr(g)); self.a.store_sz(sz, m, RAX) } }
    fn vget(&mut self, x: u8, g: u32) { self.a.op(0, false, &[0x0f, 0x28], x, vr(g), 0, false) }
    fn vget_x(&mut self, x: u8, from: u8) { self.a.op(0, false, &[0x0f, 0x28], x, R(from), 0, false) }
    /// Команда SSE «xmm op= операнд».
    fn sse(&mut self, pre: u8, op: &[u8], x: u8, m: Rm) { self.a.op(pre, false, op, x, m, 0, false) }
    /// Результат в xmm0: обнулить верх для 64-битной формы и сохранить.
    fn vput(&mut self, g: u32, q: bool) { if !q { self.sse(0xf3, &[0x0f, 0x7e], 0, R(0)); } self.vkeep(g, 0) }

    /// Константа в xmm (через rax).
    fn vconst(&mut self, x: u8, v: u128) {
        let (lo, hi) = (v as u64, (v >> 64) as u64);
        if v == 0 { self.sse(0x66, &[0x0f, 0xef], x, R(x)) } else if v == !0 { self.sse(0x66, &[0x0f, 0x76], x, R(x)) }
        else { self.a.imm(RAX, lo); self.movq_in(x, RAX); if hi == lo { self.sse(0x66, &[0x0f, 0x6c], x, R(x)) } else if hi != 0 { self.a.imm(RAX, hi); self.a.op(0x66, true, &[0x0f, 0x3a, 0x22], x, R(RAX), 1, false); self.a.raw(&[1]); } }
    }
    fn movq_in(&mut self, x: u8, r: u8) { self.a.op(0x66, true, &[0x0f, 0x6e], x, R(r), 0, false) }
    fn vnot(&mut self, x: u8, tmp: u8) { self.sse(0x66, &[0x0f, 0x76], tmp, R(tmp)); self.sse(0x66, &[0x0f, 0xef], x, R(tmp)) }
    /// Сдвиг полос (размер 1…3): вид — 6 влево, 2 вправо, 4 вправо со знаком.
    fn vsh(&mut self, x: u8, z: u32, kind: u8, n: u32) { self.a.op(0x66, false, &[0x0f, 0x70 + z as u8], kind, R(x), 1, false); self.a.raw(&[n as u8]) }
    /// Размножить rax по всем полосам xmm0.
    fn splat(&mut self, z: u32) {
        self.movq_in(0, RAX);
        match z { 0 => { self.sse(0x66, &[0x0f, 0xef], 1, R(1)); self.sse(0x66, &[0x0f, 0x38, 0x00], 0, R(1)) } 1 => { self.sse(0xf2, &[0x0f, 0x70], 0, R(0)); self.a.raw(&[0]); self.sse(0x66, &[0x0f, 0x70], 0, R(0)); self.a.raw(&[0]) } 2 => { self.sse(0x66, &[0x0f, 0x70], 0, R(0)); self.a.raw(&[0]) } _ => self.sse(0x66, &[0x0f, 0x6c], 0, R(0)) }
    }
    /// По условию уйти к интерпретатору; продолжение — там, где вызовут `back`.
    fn cold(&mut self, cc: u8, i: u32) { self.hf = Hf::None; let from = self.a.jcc(cc); self.cold.push(Cold { from, back: 0, i, own: self.own, dirty: self.dirty }) }
    fn back(&mut self) { let n = self.a.b.len(); for c in self.cold.iter_mut().rev() { if c.back != 0 { break } c.back = n; } }
    fn cold_paths(&mut self) {
        for c in std::mem::take(&mut self.cold) {
            self.a.land(c.from); for h in POOL { if c.dirty[h as usize] { self.a.store(true, xr(c.own[h as usize].unwrap()), h); } }
            if stats() { self.a.imm(RAX, count(c.i)); self.a.op(0, true, &[0xff], 0, M(RAX, 0), 0, false); }
            self.a.mov(true, RDI, CPU); self.a.imm(RSI, c.i as u64); self.a.imm(RAX, step as *const () as u64); self.a.op(0, false, &[0xff], 2, R(RAX), 0, false);
            for h in POOL { if let Some(g) = c.own[h as usize] { self.a.load(true, h, xr(g)); } } let to = self.a.at + c.back as u64; self.a.jmp_to(to);
        }
    }
    /// NaN в xmm0 — дальше решает интерпретатор: у x86 другие правила, какой NaN вернуть.
    fn no_nan(&mut self, d: bool, i: u32) { self.sse(if d { 0x66 } else { 0 }, &[0x0f, 0x2e], 0, R(0)); self.cold(P, i) }

    fn structs(&mut self, i: u32) -> Go {
        let (q, post, load, rm, op, size, rn, rt) = (bit(i, 30), bit(i, 23), bit(i, 22), b(i, 20, 16), b(i, 15, 12), b(i, 11, 10), b(i, 9, 5), b(i, 4, 0));
        if !post && rm != 0 { return Go::Slow } let r = |k: u32| (rt + k) & 31; let sz = if q { 4 } else { 3 }; let len;
        if !bit(i, 24) {
            let regs = match op { 2 => 4, 6 => 3, 7 => 1, 10 => 2, _ => return Go::Slow }; if bit(i, 21) { return Go::Slow } let n = self.get(rn);
            for k in 0..regs { let m = M(n, (k << sz) as i32); if load { self.vload(r(k), m, sz) } else { self.vstore(r(k), m, sz) } } len = regs << sz;
        } else {
            if bit(i, 21) || bit(i, 13) { return Go::Slow } let sc = b(i, 15, 14); let s = bit(i, 12); let n = self.get(rn);
            if sc == 3 { if !load || s { return Go::Slow } self.a.load_sz(size, RAX, M(n, 0)); self.splat(size); self.vput(rt, q); len = 1 << size; }
            else {
                let (z, ix) = match sc { 0 => (0, (q as u32) << 3 | (s as u32) << 2 | size), 1 if size & 1 == 0 => (1, (q as u32) << 2 | (s as u32) << 1 | size >> 1), 2 if size == 0 => (2, (q as u32) << 1 | s as u32), 2 if size == 1 && !s => (3, q as u32), _ => return Go::Slow };
                let at = ve(rt, z, ix); if load { self.a.load_sz(z, RAX, M(n, 0)); self.a.store_sz(z, at, RAX) } else { self.a.load_sz(z, RAX, at); self.a.store_sz(z, M(n, 0), RAX) } len = 1 << z;
            }
        }
        if post { if rm == 31 { let n = self.get(rn); let h = self.def(rn); self.a.lea(true, h, M(n, len as i32)) } else { let (n, x) = (self.get(rn), self.get(rm)); let h = self.def(rn); self.a.lea(true, h, X(n, x, 0, 0)) } }
        Go::Next
    }

    fn simd(&mut self, i: u32) -> Go {
        let (rd, rn, rm, q, u, z) = (b(i, 4, 0), b(i, 9, 5), b(i, 20, 16), bit(i, 30), bit(i, 29), b(i, 23, 22)); let is = |m: u32, v: u32| i & m == v;
        const P66: u8 = 0x66;
        if b(i, 28, 24) == 0b11110 && !u && !q && bit(i, 21) || b(i, 28, 24) == 0b11111 && !u && !q && !bit(i, 31) { return self.fp(i) }
        if bit(i, 31) { return Go::Slow }
        if is(0x9f200400, 0x0e200400) { // три одинаковых
            let op = b(i, 15, 11);
            if op == 3 {
                self.vget(0, rn);
                match (u, z) {
                    (false, 0) => self.sse(P66, &[0x0f, 0xdb], 0, vr(rm)), (false, 2) => self.sse(P66, &[0x0f, 0xeb], 0, vr(rm)), (true, 0) => self.sse(P66, &[0x0f, 0xef], 0, vr(rm)),
                    (false, 1) => { self.vget(0, rm); self.sse(P66, &[0x0f, 0xdf], 0, vr(rn)) }
                    (false, _) => { self.vget(0, rm); self.vnot(0, 1); self.sse(P66, &[0x0f, 0xeb], 0, vr(rn)) }
                    (true, 1) => { self.sse(P66, &[0x0f, 0xef], 0, vr(rm)); self.sse(P66, &[0x0f, 0xdb], 0, vr(rd)); self.sse(P66, &[0x0f, 0xef], 0, vr(rm)) }
                    (true, 2) => { self.sse(P66, &[0x0f, 0xef], 0, vr(rd)); self.sse(P66, &[0x0f, 0xdb], 0, vr(rm)); self.sse(P66, &[0x0f, 0xef], 0, vr(rd)) }
                    _ => { self.sse(P66, &[0x0f, 0xef], 0, vr(rd)); self.vget(1, rm); self.sse(P66, &[0x0f, 0xdf], 1, R(0)); self.a.op(0, false, &[0x0f, 0x28], 0, R(1), 0, false); self.sse(P66, &[0x0f, 0xef], 0, vr(rd)) }
                }
                self.vput(rd, q); return Go::Next
            }
            if op >= 0x18 {
                let d = z & 1 != 0; if d && !q { return Go::Slow } let pre = if d { P66 } else { 0 };
                let o = match (u, z >> 1, op) { (false, 0, 0x1a) => 0x58, (false, 1, 0x1a) => 0x5c, (true, 0, 0x1b) => 0x59, (true, 0, 0x1f) if q => 0x5e, _ => return Go::Slow };
                self.vget(0, rn); self.sse(pre, &[0x0f, o], 0, vr(rm)); self.packed_nan(pre, i); self.vput(rd, q); self.back(); return Go::Next
            }
            if z == 3 && !q { return Go::Slow } let zz = z as usize;
            let gt: [&[u8]; 4] = [&[0x0f, 0x64], &[0x0f, 0x65], &[0x0f, 0x66], &[0x0f, 0x38, 0x37]]; let eq: [&[u8]; 4] = [&[0x0f, 0x74], &[0x0f, 0x75], &[0x0f, 0x76], &[0x0f, 0x38, 0x29]];
            let smax: [&[u8]; 3] = [&[0x0f, 0x38, 0x3c], &[0x0f, 0xee], &[0x0f, 0x38, 0x3d]]; let umax: [&[u8]; 3] = [&[0x0f, 0xde], &[0x0f, 0x38, 0x3e], &[0x0f, 0x38, 0x3f]];
            let smin: [&[u8]; 3] = [&[0x0f, 0x38, 0x38], &[0x0f, 0xea], &[0x0f, 0x38, 0x39]]; let umin: [&[u8]; 3] = [&[0x0f, 0xda], &[0x0f, 0x38, 0x3a], &[0x0f, 0x38, 0x3b]];
            match (op, u) {
                (0x10, false) => { self.vget(0, rn); self.sse(P66, &[0x0f, [0xfc, 0xfd, 0xfe, 0xd4][zz]], 0, vr(rm)) }
                (0x10, true) => { self.vget(0, rn); self.sse(P66, &[0x0f, [0xf8, 0xf9, 0xfa, 0xfb][zz]], 0, vr(rm)) }
                (0x11, true) => { self.vget(0, rn); self.sse(P66, eq[zz], 0, vr(rm)) }
                (0x11, false) => { self.vget(0, rn); self.sse(P66, &[0x0f, 0xdb], 0, vr(rm)); self.sse(P66, &[0x0f, 0xef], 1, R(1)); self.sse(P66, eq[zz], 0, R(1)); self.vnot(0, 1) }
                (6, false) => { self.vget(0, rn); self.sse(P66, gt[zz], 0, vr(rm)) }
                (7, false) => { self.vget(0, rm); self.sse(P66, gt[zz], 0, vr(rn)); self.vnot(0, 1) }
                (7, true) if z < 3 => { self.vget(0, rn); self.sse(P66, umax[zz], 0, vr(rm)); self.sse(P66, eq[zz], 0, vr(rn)) }
                (6, true) if z < 3 => { self.vget(0, rm); self.sse(P66, umax[zz], 0, vr(rn)); self.sse(P66, eq[zz], 0, vr(rm)); self.vnot(0, 1) }
                (0xc, _) if z < 3 => { self.vget(0, rn); self.sse(P66, if u { umax } else { smax }[zz], 0, vr(rm)) }
                (0xd, _) if z < 3 => { self.vget(0, rn); self.sse(P66, if u { umin } else { smin }[zz], 0, vr(rm)) }
                (0x13, false) if z == 1 || z == 2 => { self.vget(0, rn); self.sse(P66, if z == 1 { &[0x0f, 0xd5] } else { &[0x0f, 0x38, 0x40] }, 0, vr(rm)) }
                (0x12, _) if z == 1 || z == 2 => { self.vget(0, rn); self.sse(P66, if z == 1 { &[0x0f, 0xd5] } else { &[0x0f, 0x38, 0x40] }, 0, vr(rm)); if u { self.vget(1, rd); self.sse(P66, &[0x0f, [0xf8, 0xf9, 0xfa][zz]], 1, R(0)); self.a.op(0, false, &[0x0f, 0x28], 0, R(1), 0, false) } else { self.sse(P66, &[0x0f, [0xfc, 0xfd, 0xfe][zz]], 0, vr(rd)) } }
                (0x17, false) if z > 0 => {
                    self.vget(0, rn); if !q { self.sse(P66, &[0x0f, 0x6c], 0, vr(rm)); }
                    match z {
                        1 | 2 => if q { self.sse(P66, &[0x0f, 0x38, z as u8], 0, vr(rm)) } else { self.sse(P66, &[0x0f, 0x38, z as u8], 0, R(0)) },
                        3 => { self.a.op(0, false, &[0x0f, 0x28], 1, R(0), 0, false); self.sse(P66, &[0x0f, 0x6c], 0, vr(rm)); self.sse(P66, &[0x0f, 0x6d], 1, vr(rm)); self.sse(P66, &[0x0f, 0xd4], 0, R(1)) }
                        _ => return Go::Slow,
                    }
                }
                (0x14 | 0x15, true) | (0x17, _) if z == 0 => { // попарно байты: UMAXP, UMINP, ADDP
                    self.vconst(3, 0x00ff00ff_00ff00ff_00ff00ff_00ff00ff); let o = match op { 0x14 => 0xde, 0x15 => 0xda, _ => 0xfc };
                    for (x, t, g) in [(0, 2, rn), (1, 4, rm)] { self.vget(x, g); if !q && x == 0 { self.sse(P66, &[0x0f, 0x6c], 0, vr(rm)); } self.vget_x(t, x); self.vsh(t, 1, 2, 8); self.sse(P66, &[0x0f, o], x, R(t)); self.sse(P66, &[0x0f, 0xdb], x, R(3)); if !q { break } }
                    self.sse(P66, &[0x0f, 0x67], 0, R(if q { 1 } else { 0 }))
                }
                _ => return Go::Slow,
            }
            self.vput(rd, q); return Go::Next
        }
        if is(0x9ff80400, 0x0f000400) { // константа
            let cmode = b(i, 15, 12); if cmode & 1 == 1 && cmode < 12 || bit(i, 11) { return Go::Slow } let mut c = Cpu::default(); if c.exec(i) != Ev::Next { return Go::Slow }
            self.vconst(0, c.v[rd as usize]); self.vkeep(rd, 0); return Go::Next
        }
        if is(0x9fe08400, 0x0e000400) || is(0xffe0fc00, 0x5e000400) { // копирование
            if rm & 15 == 0 { return Go::Slow } let z = rm.trailing_zeros(); let ix = rm >> (z + 1); let k = b(i, 14, 11);
            if bit(i, 28) { self.a.load_sz(z, RAX, ve(rn, z, ix)); self.a.store(true, vr(rd), RAX); self.a.movi(true, vh(rd), 0); return Go::Next }
            match (u, k) {
                (false, 0) | (false, 1) => { if z == 3 && !q { return Go::Slow } if k == 0 { self.a.load_sz(z, RAX, ve(rn, z, ix)) } else { self.to(RAX, rn, true) } self.splat(z); self.vput(rd, q) }
                (false, 7) => { if (z == 3) != q { return Go::Slow } self.a.load_sz(z, RAX, ve(rn, z, ix)); self.put(rd, RAX, true) }
                (false, 5) => { if z == 3 || z == 2 && !q { return Go::Slow } self.a.load_sx(z, q, RAX, ve(rn, z, ix)); self.put(rd, RAX, true) }
                (false, 3) if q => { self.to(RAX, rn, true); self.a.store_sz(z, ve(rd, z, ix), RAX) }
                (true, _) if q => { let from = k >> z; if k & ((1 << z) - 1) != 0 { return Go::Slow } self.a.load_sz(z, RAX, ve(rn, z, from)); self.a.store_sz(z, ve(rd, z, ix), RAX) }
                _ => return Go::Slow,
            }
            return Go::Next
        }
        if is(0xbfe08400, 0x2e000000) { // EXT
            let n = b(i, 14, 11); if !q && n > 7 { return Go::Slow }
            if q { self.vget(0, rm); self.a.op(P66, false, &[0x0f, 0x3a, 0x0f], 0, vr(rn), 1, false); self.a.raw(&[n as u8]) } else { self.vget(0, rn); self.sse(P66, &[0x0f, 0x6c], 0, vr(rm)); self.vsh(0, 3, 3, n) }
            self.vput(rd, q); return Go::Next
        }
        if is(0xbfe0fc00, 0x0e000000) { self.vget(1, rm); self.vconst(2, 0x70707070_70707070_70707070_70707070); self.sse(P66, &[0x0f, 0xdc], 1, R(2)); self.vget(0, rn); self.sse(P66, &[0x0f, 0x38, 0x00], 0, R(1)); self.vput(rd, q); return Go::Next } // TBL
        if is(0xbf208c00, 0x0e000800) { // ZIP; остальное для 2D
            let op = b(i, 14, 12); if z == 3 && !q { return Go::Slow } let zz = z as usize;
            let hi = match op { 3 => false, 7 => true, 1 | 2 if z == 3 => false, 5 | 6 if z == 3 => true, _ => return Go::Slow };
            self.vget(0, rn); self.sse(P66, &[0x0f, if hi && q { [0x68, 0x69, 0x6a, 0x6d] } else { [0x60, 0x61, 0x62, 0x6c] }[zz]], 0, vr(rm)); if hi && !q { self.vsh(0, 3, 3, 8); } self.vput(rd, q); return Go::Next
        }
        if is(0x9f800400, 0x0f000400) { // сдвиг на константу
            let h = b(i, 22, 19); if h == 0 { return Go::Slow } let z = 31 - h.leading_zeros(); let n = b(i, 22, 16); let op = b(i, 15, 11); let bits = 8 << z;
            match (op, u) {
                (0, _) | (2, _) | (0xa, false) => {
                    if z == 3 && !q { return Go::Slow } let left = op == 0xa; let k = if left { n - bits } else { bits * 2 - n }; let k = if z == 0 && !u && !left { k.min(7) } else { k }; self.vget(0, rn);
                    if z == 0 {
                        if left { self.vsh(0, 1, 6, k); self.vconst(1, rep8((0xffu32 << k) as u8)); self.sse(P66, &[0x0f, 0xdb], 0, R(1)); }
                        else { self.vsh(0, 1, 2, k); self.vconst(1, rep8((0xffu32 >> k) as u8)); self.sse(P66, &[0x0f, 0xdb], 0, R(1)); if !u { self.vconst(1, rep8((0x80u32 >> k) as u8)); self.sse(P66, &[0x0f, 0xef], 0, R(1)); self.sse(P66, &[0x0f, 0xf8], 0, R(1)); } }
                    } else if left { self.vsh(0, z, 6, k) } else if u { self.vsh(0, z, 2, k) } else if z < 3 { self.vsh(0, z, 4, k) }
                    else { self.sse(P66, &[0x0f, 0xef], 1, R(1)); self.sse(P66, &[0x0f, 0x38, 0x37], 1, R(0)); self.vsh(0, 3, 2, k); if k == 64 { self.a.op(0, false, &[0x0f, 0x28], 0, R(1), 0, false) } else { self.vsh(1, 3, 6, 64 - k); self.sse(P66, &[0x0f, 0xeb], 0, R(1)) } }
                    if op == 2 { self.sse(P66, &[0x0f, [0xfc, 0xfd, 0xfe, 0xd4][z as usize]], 0, vr(rd)); }
                    self.vput(rd, q); return Go::Next
                }
                (0x14, _) if z < 3 => { let k = n - bits; self.a.op(P66, false, &[0x0f, 0x38, if u { [0x30, 0x33, 0x35] } else { [0x20, 0x23, 0x25] }[z as usize]], 0, if q { vh(rn) } else { vr(rn) }, 0, false); if k != 0 { self.vsh(0, z + 1, 6, k); } self.vkeep(rd, 0); return Go::Next }
                (0x10, false) if z < 3 => { let k = bits * 2 - n; self.vget(0, rn); self.vsh(0, z + 1, 2, k); self.narrow(z); self.vhalf(rd, q); return Go::Next }
                _ => return Go::Slow,
            }
        }
        if is(0x9f3e0c00, 0x0e200800) { // один операнд
            let op = b(i, 16, 12); let zz = z as usize; let eq: [&[u8]; 4] = [&[0x0f, 0x74], &[0x0f, 0x75], &[0x0f, 0x76], &[0x0f, 0x38, 0x29]]; let gt: [&[u8]; 4] = [&[0x0f, 0x64], &[0x0f, 0x65], &[0x0f, 0x66], &[0x0f, 0x38, 0x37]];
            match (op, u) {
                (0, _) | (1, false) => {
                    let whole = if op == 1 { 2 } else if u { 4 } else { 8u32 }; let e = 1 << z; if e >= whole { return Go::Slow } let mut m = 0u128;
                    for k in 0..16u32 { let w = k / whole * whole; let o = k - w; let from = w + (whole / e - 1 - o / e) * e + o % e; m |= (from as u128) << (k * 8); }
                    self.vconst(1, m); self.vget(0, rn); self.sse(P66, &[0x0f, 0x38, 0x00], 0, R(1));
                }
                (5, true) if z == 0 => { self.vget(0, rn); self.vnot(0, 1) }
                (5, false) if z == 0 => { // CNT: таблица на 16
                    self.vconst(3, rep8(15)); self.vconst(1, 0x04030302_03020201_03020201_02010100); self.vget(0, rn); self.a.op(0, false, &[0x0f, 0x28], 2, R(0), 0, false); self.sse(P66, &[0x0f, 0xdb], 0, R(3)); self.vsh(2, 1, 2, 4); self.sse(P66, &[0x0f, 0xdb], 2, R(3));
                    self.a.op(0, false, &[0x0f, 0x28], 3, R(1), 0, false); self.sse(P66, &[0x0f, 0x38, 0x00], 1, R(0)); self.sse(P66, &[0x0f, 0x38, 0x00], 3, R(2)); self.sse(P66, &[0x0f, 0xfc], 1, R(3)); self.a.op(0, false, &[0x0f, 0x28], 0, R(1), 0, false);
                }
                (0x12, false) if z < 3 => { self.vget(0, rn); self.narrow(z); self.vhalf(rd, q); return Go::Next }
                _ if z == 3 && !q => return Go::Slow,
                (0xb, true) => { self.sse(P66, &[0x0f, 0xef], 0, R(0)); self.sse(P66, &[0x0f, [0xf8, 0xf9, 0xfa, 0xfb][zz]], 0, vr(rn)) }
                (0xb, false) if z < 3 => self.sse(P66, &[0x0f, 0x38, 0x1c + z as u8], 0, vr(rn)),
                (9, false) => { self.sse(P66, &[0x0f, 0xef], 0, R(0)); self.sse(P66, eq[zz], 0, vr(rn)) }
                (0xa, false) => { self.sse(P66, &[0x0f, 0xef], 0, R(0)); self.sse(P66, gt[zz], 0, vr(rn)) }
                (8, true) => { self.sse(P66, &[0x0f, 0xef], 0, R(0)); self.sse(P66, gt[zz], 0, vr(rn)); self.vnot(0, 1) }
                (8, false) | (9, true) => { self.vget(0, rn); self.sse(P66, &[0x0f, 0xef], 1, R(1)); self.sse(P66, gt[zz], 0, R(1)); if u { self.vnot(0, 1) } }
                _ => return Go::Slow,
            }
            self.vput(rd, q); return Go::Next
        }
        if is(0x9f200c00, 0x0e200000) && z < 3 { // разной ширины
            let op = b(i, 15, 12); let zz = z as usize; let wide = if u { [0x30, 0x33, 0x35] } else { [0x20, 0x23, 0x25] }[zz]; let half = |g| if q { vh(g) } else { vr(g) };
            match op {
                0 | 2 => { self.sse(P66, &[0x0f, 0x38, wide], 0, half(rn)); self.sse(P66, &[0x0f, 0x38, wide], 1, half(rm)); self.sse(P66, &[0x0f, if op == 0 { [0xfd, 0xfe, 0xd4] } else { [0xf9, 0xfa, 0xfb] }[zz]], 0, R(1)) }
                1 | 3 => { self.sse(P66, &[0x0f, 0x38, wide], 1, half(rm)); self.vget(0, rn); self.sse(P66, &[0x0f, if op == 1 { [0xfd, 0xfe, 0xd4] } else { [0xf9, 0xfa, 0xfb] }[zz]], 0, R(1)) }
                8 | 10 | 12 => { self.sse(P66, &[0x0f, 0x38, wide], 0, half(rn)); self.sse(P66, &[0x0f, 0x38, wide], 1, half(rm)); self.wide_mul(z, u); self.accumulate(z, op, rd) }
                _ => return Go::Slow,
            }
            self.vkeep(rd, 0); return Go::Next
        }
        if is(0x9f000400, 0x0f000000) { // на один элемент
            let op = b(i, 15, 12); let (z2, ix, m) = match z { 1 => (1, b(i, 11, 11) << 2 | b(i, 21, 20), rm & 15), 2 => (2, b(i, 11, 11) << 1 | b(i, 21, 21), rm), _ => return Go::Slow };
            match (op, u) {
                (8, false) | (0, true) | (4, true) => { self.a.load_sz(z2, RAX, ve(m, z2, ix)); self.splat(z2); self.sse(P66, if z == 1 { &[0x0f, 0xd5] } else { &[0x0f, 0x38, 0x40] }, 0, vr(rn)); if op == 0 { self.sse(P66, &[0x0f, [0, 0xfd, 0xfe][z as usize]], 0, vr(rd)) } else if op == 4 { self.a.op(0, false, &[0x0f, 0x28], 1, R(0), 0, false); self.vget(0, rd); self.sse(P66, &[0x0f, [0, 0xf9, 0xfa][z as usize]], 0, R(1)) } self.vput(rd, q) }
                (2, _) | (6, _) | (10, _) => { let wide = if u { [0x30, 0x33, 0x35] } else { [0x20, 0x23, 0x25] }[z as usize]; self.a.load_sz(z2, RAX, ve(m, z2, ix)); self.splat(z2); self.sse(P66, &[0x0f, 0x38, wide], 1, R(0)); self.sse(P66, &[0x0f, 0x38, wide], 0, if q { vh(rn) } else { vr(rn) }); self.wide_mul(z, u); self.accumulate(z, match op { 2 => 8, 6 => 10, _ => 12 }, rd); self.vkeep(rd, 0) }
                _ => return Go::Slow,
            }
            return Go::Next
        }
        Go::Slow
    }
    /// Произведение расширенных полос xmm0 и xmm1.
    fn wide_mul(&mut self, z: u32, u: bool) { match z { 0 => self.sse(0x66, &[0x0f, 0xd5], 0, R(1)), 1 => self.sse(0x66, &[0x0f, 0x38, 0x40], 0, R(1)), _ => if u { self.sse(0x66, &[0x0f, 0xf4], 0, R(1)) } else { self.sse(0x66, &[0x0f, 0x38, 0x28], 0, R(1)) } } }
    fn accumulate(&mut self, z: u32, op: u32, rd: u32) { let zz = z as usize; match op { 8 => self.sse(0x66, &[0x0f, [0xfd, 0xfe, 0xd4][zz]], 0, vr(rd)), 10 => { self.a.op(0, false, &[0x0f, 0x28], 1, R(0), 0, false); self.vget(0, rd); self.sse(0x66, &[0x0f, [0xf9, 0xfa, 0xfb][zz]], 0, R(1)) } _ => {} } }
    /// Младшие половины широких полос xmm0 — подряд в нижние 64 бита.
    fn narrow(&mut self, z: u32) { let m = match z { 0 => 0x0e0c0a08_06040200u128, 1 => 0x0d0c0908_05040100, _ => 0x0b0a0908_03020100 }; self.vconst(1, m); self.sse(0x66, &[0x0f, 0x38, 0x00], 0, R(1)) }
    /// Нижние 64 бита xmm0 — в нижнюю (верх обнулить) или верхнюю половину регистра.
    fn vhalf(&mut self, g: u32, hi: bool) { if hi { self.a.op(0x66, false, &[0x0f, 0xd6], 0, vh(g), 0, false) } else { self.vput(g, false) } }
    fn packed_nan(&mut self, pre: u8, i: u32) { self.a.op(0, false, &[0x0f, 0x28], 1, R(0), 0, false); self.a.op(pre, false, &[0x0f, 0xc2], 1, R(1), 1, false); self.a.raw(&[3]); self.a.op(pre, false, &[0x0f, 0x50], RAX, R(1), 0, false); self.a.test(false, RAX, RAX); self.cold(NE, i) }

    /// Плавающая точка, одно число.
    fn fp(&mut self, i: u32) -> Go {
        let (rd, rn, rm, ty, sf) = (b(i, 4, 0), b(i, 9, 5), b(i, 20, 16), b(i, 23, 22), bit(i, 31)); let d = ty == 1; let is = |m: u32, v: u32| i & m == v; let (ss, cmp) = (if d { 0xf2 } else { 0xf3 }, if d { 0x66 } else { 0 });
        if is(0x7f20fc00, 0x1e200000) { // целые ↔ дробные
            match (b(i, 20, 19), b(i, 18, 16), ty, sf) {
                (0, 6, 0, false) | (0, 6, 1, true) => { self.a.load(sf, RAX, vr(rn)); self.put(rd, RAX, true) }
                (0, 7, 0, false) | (0, 7, 1, true) => { self.to(RAX, rn, sf); self.a.store(true, vr(rd), RAX); self.a.movi(true, vh(rd), 0) }
                (1, 6, 2, true) => { self.a.load(true, RAX, vh(rn)); self.put(rd, RAX, true) } (1, 7, 2, true) => { self.to(RAX, rn, true); self.a.store(true, vh(rd), RAX) }
                (0, 2 | 3, 0 | 1, _) => { let un = bit(i, 16); if un && sf { return Go::Slow } self.to(RAX, rn, sf); self.sse(0, &[0x0f, 0x57], 0, R(0)); self.a.op(ss, sf || un, &[0x0f, 0x2a], 0, R(RAX), 0, false); self.vput(rd, false) }
                (3, 0 | 1, 0 | 1, _) => {
                    let un = bit(i, 16); if un && sf { return Go::Slow } if rd == 31 { return Go::Next } let h = self.def(rd); self.a.op(ss, sf || un, &[0x0f, 0x2c], RAX, vr(rn), 0, false);
                    if un { self.a.mov(false, RCX, RAX); self.a.alu(true, CMP, RCX, R(RAX)); self.cold(NE, i) } else { self.a.alui(sf, CMP, R(RAX), 1); self.cold(O, i) } self.a.mov(sf, h, RAX); self.back()
                }
                _ => return Go::Slow,
            }
            return Go::Next
        }
        if ty > 1 { return Go::Slow }
        if is(0xff201fe0, 0x1e201000) { let mut c = Cpu::default(); c.exec(i); self.a.imm(RAX, c.v[rd as usize] as u64); self.a.store(true, vr(rd), RAX); self.a.movi(true, vh(rd), 0); return Go::Next }
        if is(0xff20fc07, 0x1e202000) { // FCMP
            if bit(i, 3) && rm != 0 { return Go::Slow } self.hf = Hf::None; self.vget(0, rn); if bit(i, 3) { self.sse(0x66, &[0x0f, 0xef], 1, R(1)); self.sse(cmp, &[0x0f, 0x2e], 0, R(1)) } else { self.sse(cmp, &[0x0f, 0x2e], 0, vr(rm)) }
            let nan = self.a.jcc(P); self.a.raw(&[0x9f]); self.a.alui(false, AND, R(RAX), 0x4100); self.a.mov(false, RCX, RAX); self.a.alui(false, AND, R(RCX), 0x100); self.a.sh(false, SHL, RCX, 7); self.a.alu(false, OR, RAX, R(RCX)); self.a.alui(false, XOR, R(RAX), 0x100);
            let end = self.a.jmp(); self.a.land(nan); self.a.imm(RAX, 0x101); self.a.land(end); self.a.store(false, M(CPU, NZCV), RAX); return Go::Next
        }
        if is(0xff200c00, 0x1e200c00) { // FCSEL
            let c = b(i, 15, 12); self.a.load(d, RDX, vr(rn)); if c < 14 { self.a.load(d, RCX, vr(rm)); let cc = self.cond(c); self.a.cmov(true, cc ^ 1, RDX, R(RCX)); } self.a.store(true, vr(rd), RDX); self.a.movi(true, vh(rd), 0); return Go::Next
        }
        if is(0xff200c00, 0x1e200800) {
            let op = b(i, 15, 12); let o = match op { 0 | 8 => 0x59, 1 => 0x5e, 2 => 0x58, 3 => 0x5c, _ => return Go::Slow };
            self.a.load(d, RAX, vr(rn)); self.movq_in(0, RAX); self.sse(ss, &[0x0f, o], 0, vr(rm)); self.no_nan(d, i); if op == 8 { self.sign(d); } self.vput(rd, false); self.back(); return Go::Next
        }
        if is(0xff207c00, 0x1e204000) {
            let op = b(i, 20, 15); self.a.load(d, RAX, vr(rn));
            match op {
                0 => {} 1 | 2 => { self.hf = Hf::None; self.a.op(0, d, &[0x0f, 0xba], if op == 1 { 6 } else { 7 }, R(RAX), 1, false); self.a.raw(&[if d { 63 } else { 31 }]); }
                3 | 4 | 5 | 8..=11 => {
                    if op == 4 && !d || op == 5 && d { return Go::Slow } self.movq_in(0, RAX);
                    match op { 3 => self.sse(ss, &[0x0f, 0x51], 0, R(0)), 4 | 5 => { self.movq_in(1, RAX); self.sse(0, &[0x0f, 0x57], 0, R(0)); self.sse(ss, &[0x0f, 0x5a], 0, R(1)) } _ => { self.sse(0x66, &[0x0f, 0x3a, if d { 0x0b } else { 0x0a }], 0, R(0)); self.a.raw(&[8 | [0, 2, 1, 3][op as usize - 8]]) } }
                    self.no_nan(if op == 4 || op == 5 { !d } else { d }, i); self.vput(rd, false); self.back(); return Go::Next
                }
                _ => return Go::Slow,
            }
            self.a.store(true, vr(rd), RAX); self.a.movi(true, vh(rd), 0); return Go::Next
        }
        Go::Slow
    }
    fn sign(&mut self, d: bool) { self.a.imm(RAX, if d { 1 << 63 } else { 1 << 31 }); self.movq_in(1, RAX); self.sse(0x66, &[0x0f, 0xef], 0, R(1)); }
}

/// Шаг интерпретатора из готового кода: 0 — обычная инструкция, иначе её разберёт основной цикл.
unsafe extern "sysv64" fn step(c: *mut Cpu, i: u32) -> u32 { let c = unsafe { &mut *c }; match c.exec(i) { Ev::Next => 0, _ => 1 } }

/// Нужен SSE4.2 (есть на всех процессорах, на которых идёт Windows 11); `WR_JIT=0` — выключить.
pub fn on() -> bool { static S: OnceLock<bool> = OnceLock::new(); *S.get_or_init(|| std::arch::is_x86_feature_detected!("sse4.2") && std::env::var("WR_JIT").map_or(true, |x| x != "0")) }
fn stats() -> bool { static S: OnceLock<bool> = OnceLock::new(); *S.get_or_init(|| { let y = std::env::var_os("WR_JIT_STATS").is_some(); if y { std::thread::spawn(|| loop { std::thread::sleep(std::time::Duration::from_secs(15)); report() }); } y }) }
static COUNTS: Mutex<BTreeMap<u32, Box<(u64, u32)>>> = Mutex::new(BTreeMap::new());
fn count(i: u32) -> u64 { let k = i & 0xffe0fc00 & !0x40000000; &**COUNTS.lock().unwrap().entry(k).or_insert(Box::new((0, i))) as *const _ as u64 }
/// Что чаще всего достаётся интерпретатору.
fn report() { eprintln!("JIT: кода {} КБ", CACHE.lock().unwrap().as_ref().map_or(0, |c| c.at - c.base >> 10)); let c = COUNTS.lock().unwrap(); let mut v: Vec<_> = c.values().map(|x| **x).collect(); v.sort_by_key(|x| std::cmp::Reverse(x.0)); for (n, i) in v.iter().take(60) { eprintln!("  {n:>12} {i:08x}"); } }

// ---- кэш кода ----
const SLOTS: usize = 1024;
const SIZE: usize = 128 << 20;
const CHUNK: u64 = 1 << 20;
const LINKS_SIZE: usize = 32 << 20;
pub struct Table(Box<[[AtomicU64; 2]]>);
impl Table { pub fn new() -> Table { let t = Table((0..SLOTS).map(|_| [AtomicU64::new(1), AtomicU64::new(0)]).collect()); TABLES.lock().unwrap().push(t.0.as_ptr() as usize); t } }
impl Drop for Table { fn drop(&mut self) { let p = self.0.as_ptr() as usize; TABLES.lock().unwrap().retain(|x| *x != p); } }
static TABLES: Mutex<Vec<usize>> = Mutex::new(vec![]);
/// Код лежит по `base` (исполнять) и `base + rw` (писать); ячейки переходов — отдельно.
struct Cache { base: u64, rw: u64, full: u64, slots: u64, used: usize, at: u64, blocks: BTreeMap<u64, (u64, u32)>, links: HashMap<u64, Vec<u64>>, stubs: HashMap<u64, u64>, enter: u64, out: u64 }
static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

fn new_cache() -> Cache {
    let (x, w) = crate::os::code(SIZE); let (base, rw) = (x as u64, (w as u64).wrapping_sub(x as u64)); let mut a = Asm { b: vec![], at: base };
    // вход: rdi — Cpu, rsi — код, rdx — ячейки
    a.raw(&[0x53, 0x55, 0x41, 0x54, 0x41, 0x55, 0x41, 0x56, 0x41, 0x57, 0x48, 0x83, 0xec, 0x08]); a.mov(true, CPU, RDI); a.mov(true, LINKS, RDX); a.op(0, false, &[0xff], 4, R(RSI), 0, false);
    while a.b.len() % 16 != 0 { a.raw(&[0xcc]); } let out = a.here();
    a.raw(&[0x48, 0x83, 0xc4, 0x08, 0x41, 0x5f, 0x41, 0x5e, 0x41, 0x5d, 0x41, 0x5c, 0x5d, 0x5b, 0xc3]); while a.b.len() % 64 != 0 { a.raw(&[0xcc]); }
    crate::os::commit(w, CHUNK as usize); unsafe { std::ptr::copy_nonoverlapping(a.b.as_ptr(), w, a.b.len()) };
    Cache { base, rw, full: base + CHUNK, slots: crate::os::reserve(LINKS_SIZE) as u64, used: 0, at: base + a.b.len() as u64, blocks: BTreeMap::new(), links: HashMap::new(), stubs: HashMap::new(), enter: base, out }
}
impl Cache {
    fn block(&mut self, pc: u64) -> Option<u64> {
        if let Some(x) = self.blocks.get(&pc) { return Some(x.0) }
        if self.at + (64 << 10) > self.base + SIZE as u64 || self.used + 4096 > LINKS_SIZE { return None }
        let mut t = Tr { a: Asm { b: Vec::with_capacity(1024), at: self.at }, pc, map: [None; 32], own: [None; 16], dirty: [false; 16], used: [0; 16], pin: 0, tick: 0, hf: Hf::None, konst: [None; 32], links: vec![], first: self.used as i32, out: self.out, need: true, cold: vec![] };
        // сначала границы участка и кому нужны флаги
        let mut code = vec![]; let mut p = pc; loop { let i = unsafe { *(p as *const u32) }; code.push(i); p += 4; if matches!(b(i, 28, 25), 10 | 11) && !(b(i, 31, 24) == 0xd5) || code.len() == 100 { break } }
        let n = code.len(); let last = code[n - 1]; let end = pc + n as u64 * 4;
        let mut live = match b(last, 31, 24) { 0x54 => alive(end) || alive((end - 4).wrapping_add((sx(b(last, 23, 5) as u64, 19) * 4) as u64)), x if x & 0x7e == 0x34 => alive(end) || alive((end - 4).wrapping_add((sx(b(last, 23, 5) as u64, 19) * 4) as u64)), _ => true };
        let mut need = vec![true; n]; for k in (0..n).rev() { need[k] = live; let (r, w) = flag_use(code[k]); if w { live = false } if r { live = true } }
        let mut open = true;
        for (k, &i) in code.iter().enumerate() { t.pin = 0; t.need = need[k]; match t.one(i) { Go::Next => {} Go::Slow => { t.need = true; t.slow(i) } Go::End => { open = false; break } } t.pc += 4; }
        if open { t.flush(); let p = t.pc; t.exit_to(p); }
        t.cold_paths();
        // заглушки: записать адрес и вернуться с адресом ячейки
        let mut links = std::mem::take(&mut t.links);
        for l in links.iter_mut() { l.stub = t.a.here(); t.a.imm(RAX, l.to); t.a.store(true, M(CPU, PC), RAX); t.a.lea(true, RAX, M(LINKS, l.off)); let o = t.out; t.a.jmp_to(o); }
        while t.a.b.len() % 16 != 0 { t.a.raw(&[0xcc]); }
        let at = self.at; while at + t.a.b.len() as u64 > self.full { crate::os::commit((self.full + self.rw) as *mut u8, CHUNK as usize); self.full += CHUNK; }
        unsafe { std::ptr::copy_nonoverlapping(t.a.b.as_ptr(), at.wrapping_add(self.rw) as *mut u8, t.a.b.len()) }; self.at += t.a.b.len() as u64;
        crate::os::commit((self.slots + self.used as u64) as *mut u8, links.len() * 8 + 8); self.used += links.len() * 8;
        for l in &links { let a = self.slots + l.off as u64; self.stubs.insert(a, l.stub); slot(a).store(l.stub, SeqCst); if let Some(&(x, _)) = self.blocks.get(&l.to) { slot(a).store(x, SeqCst); self.links.entry(l.to).or_default().push(a); } }
        self.blocks.insert(pc, (at, n as u32 * 4)); Some(at)
    }
}
fn slot(a: u64) -> &'static AtomicU64 { unsafe { &*(a as *const AtomicU64) } }

/// Выполнять готовый код с `c.pc`, пока не встретится то, что решает основной цикл (вызов системы и подобное).
/// false — места под код больше нет, дальше работает интерпретатор.
pub fn run(c: &mut Cpu, t: &Table) -> bool {
    let mut from = 0u64; c.table = t.0.as_ptr() as u64;
    loop {
        let (code, enter, links) = {
            let mut g = CACHE.lock().unwrap(); let g = g.get_or_insert_with(new_cache); let Some(x) = g.block(c.pc) else { return false };
            if from > 1 { slot(from).store(x, SeqCst); let v = g.links.entry(c.pc).or_default(); if !v.contains(&from) { v.push(from); } }
            else { let e = &t.0[(c.pc >> 2) as usize & (SLOTS - 1)]; e[1].store(x, SeqCst); e[0].store(c.pc, SeqCst); }
            (x, g.enter, g.slots)
        };
        let f: extern "sysv64" fn(*mut Cpu, u64, u64) -> u64 = unsafe { std::mem::transmute(enter) };
        from = f(c, code, links); if from == 1 { return true }
    }
}
/// Код по этим адресам сменился: забыть переведённое.
pub fn changed(a: u64, n: u64) {
    let mut g = CACHE.lock().unwrap(); let Some(g) = g.as_mut() else { return };
    let dead: Vec<u64> = g.blocks.range(a.saturating_sub(4096)..a + n).filter(|(p, (_, l))| **p + *l as u64 > a).map(|x| *x.0).collect(); if dead.is_empty() { return }
    for p in &dead { g.blocks.remove(p); for s in g.links.remove(p).unwrap_or_default() { slot(s).store(g.stubs[&s], SeqCst); } }
    for t in TABLES.lock().unwrap().iter() { for k in 0..SLOTS { let e = unsafe { &*((*t as *const [AtomicU64; 2]).add(k)) }; if dead.contains(&e[0].load(SeqCst)) { e[0].store(1, SeqCst); } } }
}
