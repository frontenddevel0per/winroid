//! Ассемблер x86-64: ровно те формы команд, что нужны транслятору.
pub const RAX: u8 = 0; pub const RCX: u8 = 1; pub const RDX: u8 = 2; pub const RBX: u8 = 3; pub const RSP: u8 = 4; pub const RBP: u8 = 5; pub const RSI: u8 = 6; pub const RDI: u8 = 7;
#[derive(Clone, Copy, Debug)]
pub enum Rm { R(u8), M(u8, i32), X(u8, u8, u8, i32), Abs(u64) }
use Rm::*;
/// Команды «два операнда»: номер для формы с константой; код формы reg←rm = номер*8+3.
pub const ADD: u8 = 0; pub const OR: u8 = 1; pub const ADC: u8 = 2; pub const SBB: u8 = 3; pub const AND: u8 = 4; pub const SUB: u8 = 5; pub const XOR: u8 = 6; pub const CMP: u8 = 7;
pub const ROR: u8 = 1; pub const SHL: u8 = 4; pub const SHR: u8 = 5; pub const SAR: u8 = 7; pub const ROL: u8 = 0;
/// Условия x86.
pub const O: u8 = 0; pub const B: u8 = 2; pub const AE: u8 = 3; pub const E: u8 = 4; pub const NE: u8 = 5; pub const BE: u8 = 6; pub const A: u8 = 7; pub const S: u8 = 8; pub const P: u8 = 10; pub const NP: u8 = 11; pub const L: u8 = 12; pub const GE: u8 = 13; pub const LE: u8 = 14; pub const G: u8 = 15;

pub struct Asm { pub b: Vec<u8>, pub at: u64 }
impl Asm {
    pub fn here(&self) -> u64 { self.at + self.b.len() as u64 }
    fn d32(&mut self, v: i32) { self.b.extend(v.to_le_bytes()) }
    /// `pre` — обязательный префикс (0x66/f2/f3 или 0), `tail` — сколько байт константы идёт следом (для адреса от rip).
    pub fn op(&mut self, pre: u8, w: bool, op: &[u8], reg: u8, rm: Rm, tail: u8, low8: bool) {
        if pre != 0 { self.b.push(pre); }
        let (rb, rx) = match rm { R(r) => (r >> 3, 0), M(r, _) => (r >> 3, 0), X(r, x, ..) => (r >> 3, x >> 3), Abs(_) => (0, 0) };
        let rex = 0x40 | (w as u8) << 3 | (reg >> 3) << 2 | rx << 1 | rb;
        if rex != 0x40 || low8 && (reg >= 4 || matches!(rm, R(r) if r >= 4)) { self.b.push(rex); }
        self.b.extend(op); let g = (reg & 7) << 3;
        let disp = |s: &mut Asm, base: u8, d: i32, low: u8, sib: Option<u8>| {
            let m = if d == 0 && base & 7 != 5 { 0 } else if d as i8 as i32 == d { 1 } else { 2 }; s.b.push(m << 6 | g | low); if let Some(x) = sib { s.b.push(x); }
            if m == 1 { s.b.push(d as u8) } else if m == 2 { s.d32(d) }
        };
        match rm {
            R(r) => self.b.push(0xc0 | g | r & 7),
            M(r, d) => if r & 7 == 4 { disp(self, r, d, 4, Some(0x24)) } else { disp(self, r, d, r & 7, None) },
            X(r, x, sc, d) => disp(self, r, d, 4, Some(sc << 6 | (x & 7) << 3 | r & 7)),
            Abs(a) => { self.b.push(g | 5); let from = self.here() + 4 + tail as u64; self.d32((a as i64 - from as i64) as i32) }
        }
    }
    pub fn mov(&mut self, w: bool, d: u8, s: u8) { if d != s || !w { self.op(0, w, &[0x8b], d, R(s), 0, false) } }
    pub fn load(&mut self, w: bool, d: u8, m: Rm) { self.op(0, w, &[0x8b], d, m, 0, false) }
    pub fn store(&mut self, w: bool, m: Rm, s: u8) { self.op(0, w, &[0x89], s, m, 0, false) }
    pub fn store_sz(&mut self, sz: u32, m: Rm, s: u8) { match sz { 0 => self.op(0, false, &[0x88], s, m, 0, true), 1 => self.op(0x66, false, &[0x89], s, m, 0, false), 2 => self.store(false, m, s), _ => self.store(true, m, s) } }
    /// Чтение 1/2/4/8 байт с расширением нулём.
    pub fn load_sz(&mut self, sz: u32, d: u8, m: Rm) { match sz { 0 => self.op(0, false, &[0x0f, 0xb6], d, m, 0, true), 1 => self.op(0, false, &[0x0f, 0xb7], d, m, 0, false), 2 => self.load(false, d, m), _ => self.load(true, d, m) } }
    /// …со знаком: до 64 (w) или 32 бит.
    pub fn load_sx(&mut self, sz: u32, w: bool, d: u8, m: Rm) { match sz { 0 => self.op(0, w, &[0x0f, 0xbe], d, m, 0, true), 1 => self.op(0, w, &[0x0f, 0xbf], d, m, 0, false), _ => self.op(0, w, &[0x63], d, m, 0, false) } }
    pub fn imm(&mut self, d: u8, v: u64) {
        if v >> 32 == 0 { if d >= 8 { self.b.push(0x41); } self.b.push(0xb8 | d & 7); self.d32(v as i32); }
        else if v as i32 as i64 as u64 == v { self.op(0, true, &[0xc7], 0, R(d), 4, false); self.d32(v as i32); }
        else { self.b.push(0x48 | d >> 3); self.b.push(0xb8 | d & 7); self.b.extend(v.to_le_bytes()); }
    }
    pub fn alu(&mut self, w: bool, op: u8, d: u8, s: Rm) { self.op(0, w, &[op * 8 + 3], d, s, 0, false) }
    pub fn alui(&mut self, w: bool, op: u8, d: Rm, v: i32) { if v as i8 as i32 == v { self.op(0, w, &[0x83], op, d, 1, false); self.b.push(v as u8) } else { self.op(0, w, &[0x81], op, d, 4, false); self.d32(v) } }
    /// Операция с байтом памяти.
    pub fn alui_b(&mut self, op: u8, d: Rm, v: u8) { self.op(0, false, &[0x80], op, d, 1, false); self.b.push(v) }
    pub fn movi(&mut self, w: bool, m: Rm, v: i32) { self.op(0, w, &[0xc7], 0, m, 4, false); self.d32(v) }
    pub fn test(&mut self, w: bool, a: u8, b: u8) { self.op(0, w, &[0x85], b, R(a), 0, false) }
    pub fn sh(&mut self, w: bool, op: u8, d: u8, n: u8) { if n != 0 { self.op(0, w, &[0xc1], op, R(d), 1, false); self.b.push(n) } }
    pub fn shcl(&mut self, w: bool, op: u8, d: u8) { self.op(0, w, &[0xd3], op, R(d), 0, false) }
    pub fn not(&mut self, w: bool, d: u8) { self.op(0, w, &[0xf7], 2, R(d), 0, false) }
    pub fn neg(&mut self, w: bool, d: u8) { self.op(0, w, &[0xf7], 3, R(d), 0, false) }
    pub fn lea(&mut self, w: bool, d: u8, m: Rm) { self.op(0, w, &[0x8d], d, m, 0, false) }
    pub fn cmov(&mut self, w: bool, cc: u8, d: u8, s: Rm) { self.op(0, w, &[0x0f, 0x40 | cc], d, s, 0, false) }
    pub fn raw(&mut self, b: &[u8]) { self.b.extend(b) }
    /// Переход вперёд; куда — скажет `land`.
    pub fn jcc(&mut self, cc: u8) -> usize { self.raw(&[0x0f, 0x80 | cc]); self.d32(0); self.b.len() }
    pub fn jmp(&mut self) -> usize { self.raw(&[0xe9]); self.d32(0); self.b.len() }
    pub fn land(&mut self, at: usize) { let n = (self.b.len() - at) as i32; self.b[at - 4..at].copy_from_slice(&n.to_le_bytes()) }
    pub fn jcc_to(&mut self, cc: u8, to: u64) { self.raw(&[0x0f, 0x80 | cc]); let f = self.here() + 4; self.d32((to as i64 - f as i64) as i32) }
    pub fn jmp_to(&mut self, to: u64) { self.raw(&[0xe9]); let f = self.here() + 4; self.d32((to as i64 - f as i64) as i32) }
}
