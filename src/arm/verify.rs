//! Сверка с настоящим процессором: случайные инструкции выполняются и нами, и железом (мак на ARM), состояние обязано совпасть.
use super::cpu::{Cpu, Ev};
use std::{arch::naked_asm, collections::BTreeMap, sync::atomic::{AtomicBool, Ordering::SeqCst}};

static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
static ILL: AtomicBool = AtomicBool::new(false);
extern "C" fn on_ill(_: i32, _: *mut libc::siginfo_t, u: *mut libc::c_void) { unsafe { let u = u as *mut libc::ucontext_t; (*(*u).uc_mcontext).__ss.__pc += 4; ILL.store(true, SeqCst); } }

/// Загрузить состояние, выполнить инструкцию по адресу x1, сохранить состояние. Трогает x0…x17 и v0…v31.
#[unsafe(naked)]
unsafe extern "C" fn enter(_s: *mut Cpu, _code: *const u32) {
    naked_asm!(
        "stp x29, x30, [sp, #-176]!", "stp x19, x20, [sp, #16]", "stp x21, x22, [sp, #32]", "stp x23, x24, [sp, #48]", "stp x25, x26, [sp, #64]", "stp x27, x28, [sp, #80]",
        "stp d8, d9, [sp, #96]", "stp d10, d11, [sp, #112]", "stp d12, d13, [sp, #128]", "stp d14, d15, [sp, #144]",
        "mov x19, x0", "mov x20, x1", "add x2, x0, #256",
        "ld1 {{v0.2d, v1.2d, v2.2d, v3.2d}}, [x2], #64", "ld1 {{v4.2d, v5.2d, v6.2d, v7.2d}}, [x2], #64", "ld1 {{v8.2d, v9.2d, v10.2d, v11.2d}}, [x2], #64", "ld1 {{v12.2d, v13.2d, v14.2d, v15.2d}}, [x2], #64",
        "ld1 {{v16.2d, v17.2d, v18.2d, v19.2d}}, [x2], #64", "ld1 {{v20.2d, v21.2d, v22.2d, v23.2d}}, [x2], #64", "ld1 {{v24.2d, v25.2d, v26.2d, v27.2d}}, [x2], #64", "ld1 {{v28.2d, v29.2d, v30.2d, v31.2d}}, [x2], #64",
        "ldr w3, [x2, #8]", "msr nzcv, x3", "msr fpsr, xzr",
        "ldp x0, x1, [x19]", "ldp x2, x3, [x19, #16]", "ldp x4, x5, [x19, #32]", "ldp x6, x7, [x19, #48]", "ldp x8, x9, [x19, #64]", "ldp x10, x11, [x19, #80]", "ldp x12, x13, [x19, #96]", "ldp x14, x15, [x19, #112]", "ldp x16, x17, [x19, #128]",
        "blr x20",
        "stp x0, x1, [x19]", "stp x2, x3, [x19, #16]", "stp x4, x5, [x19, #32]", "stp x6, x7, [x19, #48]", "stp x8, x9, [x19, #64]", "stp x10, x11, [x19, #80]", "stp x12, x13, [x19, #96]", "stp x14, x15, [x19, #112]", "stp x16, x17, [x19, #128]",
        "add x2, x19, #256",
        "st1 {{v0.2d, v1.2d, v2.2d, v3.2d}}, [x2], #64", "st1 {{v4.2d, v5.2d, v6.2d, v7.2d}}, [x2], #64", "st1 {{v8.2d, v9.2d, v10.2d, v11.2d}}, [x2], #64", "st1 {{v12.2d, v13.2d, v14.2d, v15.2d}}, [x2], #64",
        "st1 {{v16.2d, v17.2d, v18.2d, v19.2d}}, [x2], #64", "st1 {{v20.2d, v21.2d, v22.2d, v23.2d}}, [x2], #64", "st1 {{v24.2d, v25.2d, v26.2d, v27.2d}}, [x2], #64", "st1 {{v28.2d, v29.2d, v30.2d, v31.2d}}, [x2], #64",
        "mrs x3, nzcv", "str w3, [x2, #8]", "mrs x3, fpsr", "str w3, [x2, #16]",
        "ldp d8, d9, [sp, #96]", "ldp d10, d11, [sp, #112]", "ldp d12, d13, [sp, #128]", "ldp d14, d15, [sp, #144]",
        "ldp x19, x20, [sp, #16]", "ldp x21, x22, [sp, #32]", "ldp x23, x24, [sp, #48]", "ldp x25, x26, [sp, #64]", "ldp x27, x28, [sp, #80]", "ldp x29, x30, [sp], #176", "ret"
    )
}
/// Расширения после ARMv8.0 (половинная точность, SHA3/SHA512/SM, скалярные произведения, BF16, CSSC, указатели): их не обещаем.
fn later(i: u32) -> bool {
    let simd = i >> 25 & 7 == 7;
    if simd { return i >> 31 != 0 && i >> 28 & 1 == 0 || i >> 24 & 0x5f == 0x1e && i >> 22 & 3 == 3 || i >> 24 & 0x5f == 0x1f && i >> 22 & 3 >= 2 || i >> 21 & 1 == 0 && i >> 24 & 1 == 0 && (i >> 15 & 1 == 1 || i >> 22 & 3 != 0) || i >> 24 & 0x1f == 0x0e && i >> 17 & 0x1f == 0b11100 }
    false
}
struct Rng(u64);
impl Rng { fn n(&mut self) -> u64 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; self.0.wrapping_mul(0x9e3779b97f4a7c15) } }
fn value(r: &mut Rng) -> u64 {
    let x = r.n();
    match x % 13 { 0 => 0, 1 => !0, 2 => 1 << 63, 3 => i64::MAX as u64, 4 => (x >> 32) & 0xff, 5 => (((x >> 32) as i32 as f32) / 7.0).to_bits() as u64 * 0x1_0000_0001, 6 => ((x as i32 as f64) / 77.0).to_bits(),
        7 => [0x7ff0000000000000, 0xfff8000000000001, 0x7ff0000000000001, 0x3ff0000000000000, 0x8000000000000000, 0x000fffffffffffff, 0x43e0000000000000, 0xc3e0000000000000][(x >> 40) as usize % 8],
        8 => [0x7f800000u64, 0xffc00001, 0x7f800001, 0x3f800000, 0x80000000, 0x007fffff, 0x4f000000, 0xcf000000][(x >> 40) as usize % 8] | [0x7f800000u64, 0x3f000000, 0, 0xbf800000][(x >> 50) as usize % 4] << 32,
        9 => 0x8000_8000_8000_8000, 10 => (x >> 58) * 0x0101010101010101, _ => r.n() }
}

#[test]
fn against_hardware() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    unsafe {
        let mut sa: libc::sigaction = std::mem::zeroed(); sa.sa_sigaction = on_ill as usize; sa.sa_flags = libc::SA_SIGINFO; libc::sigaction(libc::SIGILL, &sa, std::ptr::null_mut());
        let page = libc::mmap(std::ptr::null_mut(), 16384, libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC, libc::MAP_PRIVATE | libc::MAP_ANON | libc::MAP_JIT, -1, 0) as *mut u32;
        unsafe extern "C" { fn sys_icache_invalidate(p: *mut libc::c_void, n: usize); }
        let mut r = Rng(std::env::var("ARM_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(0x1234567)); let n: u64 = std::env::var("ARM_N").ok().and_then(|s| s.parse().ok()).unwrap_or(3_000_000);
        let (mut ran, mut bad): (u64, BTreeMap<u32, (u32, String)>) = (0, BTreeMap::new()); let mut miss: BTreeMap<u32, (u32, u32)> = BTreeMap::new();
        for _ in 0..n {
            let x = r.n(); let class = [4u32, 5, 7, 7, 7, 7][(x >> 56) as usize % 6];
            let mut i = x as u32 & !(0xf << 25);
            i |= match class { 4 => 0b1000 << 25 | (i & 1 << 25), 5 => 0b0101 << 25 | (i & 1 << 28) | (x >> 40 & 1) as u32 * (1 << 28), _ => 0b0111 << 25 | (x >> 40 & 1) as u32 * (1 << 28) };
            if class == 4 { i |= ((x >> 41) & 1) as u32 * (1 << 25); }
            // номера регистров: без x18…x30 и sp
            for sh in [0, 5, 16, 10] { let f = i >> sh & 31; let keep = class == 7 || sh == 10 && !(class == 5 && i >> 24 & 31 == 27) || sh == 16 && class == 4 && i >> 23 & 7 != 7 || sh == 5 && class == 4 && i >> 23 & 7 == 5; if !keep && f > 17 { i = i & !(31 << sh) | (f % 18) << sh; } }
            if class == 7 && i >> 28 & 1 == 1 && i >> 30 & 1 == 0 && i >> 21 & 1 == 0 || class == 7 && i >> 10 & 63 == 0 && i >> 21 & 1 == 1 || class == 7 && i >> 21 & 7 == 0 { for sh in [0, 5] { let f = i >> sh & 31; if f > 17 { i = i & !(31 << sh) | (f % 18) << sh; } } }
            if class == 4 && i >> 24 & 31 == 16 { continue } // ADR зависит от pc
            let mut a = Cpu::default(); for k in 0..18 { a.x[k] = value(&mut r); } for k in 0..32 { a.v[k] = value(&mut r) as u128 | (value(&mut r) as u128) << 64; } let f = (r.n() as u32) & 0xf0000000; a.nzcv = super::cpu::flags(f >> 28);
            let mut h = a.clone(); h.nzcv = f; let ev = a.exec(i);
            libc::pthread_jit_write_protect_np(0); *page = i; *page.add(1) = 0xd65f03c0; libc::pthread_jit_write_protect_np(1); sys_icache_invalidate(page as _, 8);
            ILL.store(false, SeqCst); enter(&mut h, page); let ill = ILL.load(SeqCst);
            let key = i & 0xffe0fc00 & !(if class == 7 { 0x40000000 } else { 0 }); ran += 1;
            if ill != (ev == Ev::Undef) { if ill { bad.entry(key & 0x3fe0fc00).or_insert((0, format!("{i:08x}: у железа такой нет"))).0 += 1; } else if !later(i) { let e = miss.entry(i & if class == 7 { 0x3f20fc00 } else { 0x7fe00000 }).or_insert((0, i)); e.0 += 1; } continue }
            if ill { continue }
            let mut d = String::new();
            for k in 0..18 { if a.x[k] != h.x[k] { d += &format!(" x{k}: {:x} надо {:x}", a.x[k], h.x[k]); } } for k in 0..32 { if a.v[k] != h.v[k] { d += &format!(" v{k}: {:032x} надо {:032x}", a.v[k], h.v[k]); } }
            if a.arm_flags() != h.nzcv { d += &format!(" nzcv {:x} надо {:x}", a.arm_flags() >> 28, h.nzcv >> 28); } if (a.fpsr ^ h.fpsr) & 1 << 27 != 0 { d += " QC"; }
            if !d.is_empty() { bad.entry(key & 0x3fe0fc00).or_insert((0, format!("{i:08x}{d}"))).0 += 1; }
        }
        println!("проверено {ran}, неверных видов {}, нет у нас {}", bad.len(), miss.len());
        for (k, (n, s)) in bad.iter().take(130) { println!("  {k:08x} ×{n} {s}"); }
        for (k, (n, i)) in miss.iter().take(200) { println!("  нет {k:08x} ×{n} {i:08x}"); }
        assert!(bad.is_empty());
    }
}

/// То же для чтения и записи памяти: буфер после инструкции обязан совпасть.
#[test]
fn memory_against_hardware() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    unsafe {
        let mut sa: libc::sigaction = std::mem::zeroed(); sa.sa_sigaction = on_ill as usize; sa.sa_flags = libc::SA_SIGINFO; libc::sigaction(libc::SIGILL, &sa, std::ptr::null_mut());
        let page = libc::mmap(std::ptr::null_mut(), 16384, libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC, libc::MAP_PRIVATE | libc::MAP_ANON | libc::MAP_JIT, -1, 0) as *mut u32;
        unsafe extern "C" { fn sys_icache_invalidate(p: *mut libc::c_void, n: usize); }
        #[repr(align(64))] struct Buf([u8; 8192]); let mut buf = Box::new(Buf([0; 8192])); let mut r = Rng(0x777);
        for b in buf.0.iter_mut() { *b = r.n() as u8; }
        let (mut ran, mut bad, mut miss): (u32, BTreeMap<u32, (u32, String)>, BTreeMap<u32, (u32, u32)>) = Default::default();
        for _ in 0..1_500_000u32 {
            let x = r.n(); let mut i = x as u32 & !(1 << 25 | 1 << 27) | 1 << 27;
            if i >> 27 & 7 == 3 && i >> 24 & 1 == 0 { continue } // литералы — от pc
            let v = i >> 26 & 1 != 0; let up = i >> 27 & 7 == 7 && i >> 24 & 1 != 0; if up { i &= !(0x3f << 16); }
            for sh in [0, 5, 10, 16] { if v && (sh == 0 || sh == 10) || up && sh > 5 || sh == 16 && i >> 27 & 7 == 7 && i >> 21 & 1 == 0 || sh == 10 && i >> 27 & 7 == 7 { continue } let f = i >> sh & 31; if f > 17 && (f != 31 || sh == 5) { i = i & !(31 << sh) | (f % 18) << sh; } }
            if i >> 24 & 0x3f == 8 { if !(i >> 21 & 5 == 1 && i >> 31 != 0) { i |= 31 << 10; } if i >> 23 & 1 != 0 && i >> 21 & 1 == 0 { i |= 31 << 16; } }
            let (rt, rn, rt2, rm) = (i & 31, i >> 5 & 31, i >> 10 & 31, i >> 16 & 31);
            if rt == rn || rt2 == rn || rm == rn || rt == rt2 || rm == rt || i >> 24 & 0x3f == 0x19 && i >> 21 & 1 == 0 && i >> 30 != 9 || i >> 24 & 0x3f == 0x19 || i >> 24 & 0x3f == 0x1d { continue }
            let mut a = Cpu::default(); for k in 0..18 { a.x[k] = value(&mut r); } for k in 0..32 { a.v[k] = value(&mut r) as u128 | (value(&mut r) as u128) << 64; }
            a.x[rn as usize] = buf.0.as_ptr() as u64 + 4096 + if r.n() & 3 != 0 { (r.n() & 7) * 16 } else { 0 }; if rm < 18 { let w = i >> 13 & 7; a.x[rm as usize] = if w == 2 { r.n() % 65 | r.n() << 32 } else { let k = (r.n() % 129).wrapping_sub(64); if w == 6 { k as u32 as u64 | r.n() << 32 } else { k } }; }
            if i >> 27 & 7 == 1 && !v && rm < 18 && rm + 1 != rn && r.n() & 1 == 0 { a.x[rm as usize] = *(a.x[rn as usize] as *const u64) }
            let mut h = a.clone(); let keep = buf.0; let ev = a.exec(i); let ours = std::mem::replace(&mut buf.0, keep); if ev == Ev::Undef { miss.entry(i & if v { 0x3fa0f000 } else { 0x3fe08c00 }).or_insert((0, i)).0 += 1; continue }
            libc::pthread_jit_write_protect_np(0); *page = i; *page.add(1) = 0xd65f03c0; libc::pthread_jit_write_protect_np(1); sys_icache_invalidate(page as _, 8);
            ILL.store(false, SeqCst); enter(&mut h, page); let ill = ILL.load(SeqCst); ran += 1;
            let key = i & 0xffe0ec00;
            if ill != (ev == Ev::Undef) { if ill { bad.entry(key).or_insert((0, format!("{i:08x}: у железа такой нет"))).0 += 1; } else { miss.entry(i & 0x3fe0fc00).or_insert((0, i)).0 += 1; } buf.0 = keep; continue }
            if ill { continue }
            let mut d = String::new();
            for k in 0..18 { if a.x[k] != h.x[k] { d += &format!(" x{k}: {:x} надо {:x}", a.x[k], h.x[k]); } } for k in 0..32 { if a.v[k] != h.v[k] { d += &format!(" v{k}: {:032x} надо {:032x}", a.v[k], h.v[k]); } }
            if ours != buf.0 { d += " память"; }
            if !d.is_empty() { bad.entry(key).or_insert((0, format!("{i:08x}{d}"))).0 += 1; }
        }
        println!("проверено {ran}, неверных видов {}, нет у нас {}", bad.len(), miss.len());
        for (k, (n, s)) in bad.iter().take(60) { println!("  {k:08x} ×{n} {s}"); }
        for (k, (n, i)) in miss.iter().take(60) { println!("  нет {k:08x} ×{n} {i:08x}"); }
        assert!(bad.is_empty());
    }
}
