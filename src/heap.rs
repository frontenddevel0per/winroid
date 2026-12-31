//! Куча Java. Ссылка — 32-битное смещение от `base()`, 0 — null. Объекты не двигаются.
//!
//! Блоки по 16 КБ. Мелкие объекты (до 4 КБ) — ячейки одного размера в блоке, крупные занимают целые блоки.
//! Живые ячейки и пометки сборщика — в битовых картах вне кучи: чтобы узнать, жив ли объект, его страницу не трогаем.
use crate::os;
use std::{
    collections::BTreeMap,
    sync::{atomic::{AtomicU64, AtomicU8, AtomicUsize, Ordering::Relaxed}, Mutex},
};

pub type Ref = u32;

pub const BLOCK: usize = 16 << 10;
const SIZES: [u16; 24] = [16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 512, 672, 904, 1168, 1632, 2720, 4088];
const CLASSES: usize = SIZES.len();
pub const MAX: usize = 1 << 30;
const COMMIT: usize = 1 << 20;

const FREE: u8 = 0;
const SMALL: u8 = 1;
const LARGE: u8 = 2;
const TAIL: u8 = 3;

pub struct Meta {
    kind: AtomicU8,
    class: AtomicU8,
    /// Крупный объект: сколько блоков. Хвост: расстояние до головы.
    span: AtomicUsize,
    alloc: [AtomicU64; 16],
    mark: [AtomicU64; 16],
}

struct Central {
    partial: [Vec<u32>; CLASSES],
    free: BTreeMap<u32, u32>,
    fresh: usize,
}

static mut BASE: *mut u8 = std::ptr::null_mut();
static mut META: &[Meta] = &[];
static CENTRAL: Mutex<Option<Central>> = Mutex::new(None);
/// Выделено с прошлой сборки / живо после неё.
const SPARE: usize = 48 << 20;
/// Сколько выделить до следующей сборки. `WR_GC_MB=1` — собирать постоянно (проверка самого сборщика).
pub static LIMIT: AtomicUsize = AtomicUsize::new(32 << 20);
pub static SINCE_GC: AtomicUsize = AtomicUsize::new(0);
pub static LIVE: AtomicUsize = AtomicUsize::new(0);
static COMMITTED: AtomicUsize = AtomicUsize::new(0);

/// Свой блок каждого размера у каждого потока: выделение без замков.
pub struct Local {
    block: [u32; CLASSES],
    next: [u32; CLASSES],
}
impl Local {
    pub const fn new() -> Self { Local { block: [0; CLASSES], next: [0; CLASSES] } }
}

pub fn init() {
    unsafe {
        BASE = os::reserve(MAX);
        META = os::zeroed::<Meta>(MAX / BLOCK);
    }
    // нулевой блок не выдаём: ссылка 0 — это null
    *CENTRAL.lock().unwrap() = Some(Central { partial: [const { Vec::new() }; CLASSES], free: BTreeMap::new(), fresh: 1 });
}

#[inline(always)]
pub fn base() -> *mut u8 { unsafe { BASE } }
#[inline(always)]
pub fn at<T>(r: Ref, off: usize) -> *mut T { unsafe { BASE.add(r as usize + off) as *mut T } }
#[inline(always)]
pub fn get<T: Copy>(r: Ref, off: usize) -> T { unsafe { at::<T>(r, off).read() } }
#[inline(always)]
pub fn put<T>(r: Ref, off: usize, v: T) { unsafe { at::<T>(r, off).write(v) } }

fn meta(b: u32) -> &'static Meta { unsafe { &META[b as usize] } }

fn class_of(size: usize) -> usize {
    SIZES.iter().position(|&s| s as usize >= size).unwrap()
}

/// Обнулённая память под объект; 0 — кончилась (пора собирать мусор).
#[inline]
pub fn alloc(l: &mut Local, size: usize) -> Ref {
    if size > 4088 { return alloc_large(size); }
    let k = class_of(size);
    let s = SIZES[k] as usize;
    let cells = (BLOCK / s) as u32;
    loop {
        let b = l.block[k];
        if b != 0 {
            let m = meta(b);
            let mut i = l.next[k];
            while i < cells {
                let w = m.alloc[i as usize / 64].load(Relaxed);
                let free = !w >> (i % 64);
                if free == 0 { i = (i / 64 + 1) * 64; continue; }
                i += free.trailing_zeros();
                if i >= cells { break; }
                m.alloc[i as usize / 64].store(w | 1 << (i % 64), Relaxed);
                l.next[k] = i + 1;
                let r = (b as usize * BLOCK + i as usize * s) as Ref;
                unsafe { std::ptr::write_bytes(at::<u8>(r, 0), 0, s) };
                return r;
            }
        }
        let mut g = CENTRAL.lock().unwrap();
        let c = g.as_mut().unwrap();
        let b = match c.partial[k].pop() {
            Some(b) => b,
            None => match take(c, 1) { Some(b) => b, None => { l.block[k] = 0; return 0; } },
        };
        let m = meta(b);
        m.class.store(k as u8, Relaxed);
        m.kind.store(SMALL, Relaxed);
        let used: u32 = m.alloc.iter().map(|w| w.load(Relaxed).count_ones()).sum();
        SINCE_GC.fetch_add((cells - used) as usize * s, Relaxed);
        l.block[k] = b;
        l.next[k] = 0;
    }
}

fn take(c: &mut Central, n: u32) -> Option<u32> {
    if let Some((&b, &len)) = c.free.iter().find(|(_, &len)| len >= n) {
        c.free.remove(&b);
        if len > n { c.free.insert(b + n, len - n); }
        return Some(b);
    }
    let end = (c.fresh + n as usize) * BLOCK;
    if end > MAX { return None; }
    let have = COMMITTED.load(Relaxed);
    if end > have {
        let want = (end - have).next_multiple_of(COMMIT).min(MAX - have);
        if !os::commit(unsafe { BASE.add(have) }, want) { return None; }
        COMMITTED.store(have + want, Relaxed);
    }
    let b = c.fresh as u32;
    c.fresh += n as usize;
    Some(b)
}

fn alloc_large(size: usize) -> Ref {
    let n = size.div_ceil(BLOCK) as u32;
    let b = {
        let mut g = CENTRAL.lock().unwrap();
        let Some(b) = take(g.as_mut().unwrap(), n) else { return 0 };
        b
    };
    SINCE_GC.fetch_add(n as usize * BLOCK, Relaxed);
    let r = (b as usize * BLOCK) as Ref;
    unsafe { std::ptr::write_bytes(at::<u8>(r, 0), 0, size) };
    for i in 1..n {
        let m = meta(b + i);
        m.span.store(i as usize, Relaxed);
        m.kind.store(TAIL, Relaxed);
    }
    let m = meta(b);
    m.span.store(n as usize, Relaxed);
    m.alloc[0].store(1, Relaxed);
    m.kind.store(LARGE, Relaxed);
    r
}

/// Начинается ли по этому смещению живой объект (для слов со стека, которые лишь похожи на ссылку).
pub fn is_object(r: u32) -> bool {
    if r as usize >= MAX || r & 7 != 0 { return false; }
    let m = meta(r / BLOCK as u32);
    match m.kind.load(Relaxed) {
        SMALL => {
            let (o, s) = (r as usize % BLOCK, SIZES[m.class.load(Relaxed) as usize] as usize);
            o % s == 0 && o / s < BLOCK / s && m.alloc[o / s / 64].load(Relaxed) >> (o / s % 64) & 1 != 0
        }
        LARGE => r as usize % BLOCK == 0,
        _ => false,
    }
}

/// Живой объект, внутрь которого смотрит указатель.
pub fn holder(p: usize) -> Option<Ref> {
    let o = p.wrapping_sub(base() as usize);
    if o >= MAX || o < BLOCK { return None; }
    let b = (o / BLOCK) as u32;
    let m = meta(b);
    match m.kind.load(Relaxed) {
        SMALL => {
            let s = SIZES[m.class.load(Relaxed) as usize] as usize;
            let i = o % BLOCK / s;
            if i < BLOCK / s && m.alloc[i / 64].load(Relaxed) >> (i % 64) & 1 != 0 { Some((b as usize * BLOCK + i * s) as Ref) } else { None }
        }
        LARGE => Some((b as usize * BLOCK) as Ref),
        TAIL => Some(((b as usize - m.span.load(Relaxed)) * BLOCK) as Ref),
        _ => None,
    }
}

fn mark_bit(r: Ref) -> (&'static AtomicU64, u64) {
    let m = meta(r / BLOCK as u32);
    let i = if m.kind.load(Relaxed) == LARGE { 0 } else { r as usize % BLOCK / SIZES[m.class.load(Relaxed) as usize] as usize };
    (&m.mark[i / 64], 1 << (i % 64))
}
/// Пометить; true — раньше не был помечен.
pub fn mark(r: Ref) -> bool {
    let (w, b) = mark_bit(r);
    w.fetch_or(b, Relaxed) & b == 0
}
pub fn marked(r: Ref) -> bool {
    let (w, b) = mark_bit(r);
    w.load(Relaxed) & b != 0
}

/// Освободить непомеченное. Потоки стоят, их `Local` вызывающий сбросил.
pub fn sweep() {
    let mut g = CENTRAL.lock().unwrap();
    let c = g.as_mut().unwrap();
    let mut live = 0;
    for p in &mut c.partial { p.clear(); }
    let mut freed: Vec<(u32, u32)> = vec![];
    let mut b = 1u32;
    while (b as usize) < c.fresh {
        let m = meta(b);
        let mut n = 1;
        match m.kind.load(Relaxed) {
            SMALL => {
                let k = m.class.load(Relaxed) as usize;
                let mut used = 0;
                for (a, k) in m.alloc.iter().zip(&m.mark) {
                    let w = k.swap(0, Relaxed);
                    a.store(w, Relaxed);
                    used += w.count_ones() as usize;
                }
                live += used * SIZES[k] as usize;
                if used == 0 {
                    m.kind.store(FREE, Relaxed);
                    freed.push((b, 1));
                } else if used < BLOCK / SIZES[k] as usize {
                    c.partial[k].push(b);
                }
            }
            LARGE => {
                n = m.span.load(Relaxed) as u32;
                if m.mark[0].swap(0, Relaxed) == 0 {
                    for i in 0..n { meta(b + i).kind.store(FREE, Relaxed); }
                    m.alloc[0].store(0, Relaxed);
                    freed.push((b, n));
                } else {
                    live += n as usize * BLOCK;
                }
            }
            _ => {}
        }
        b += n;
    }
    // Память системе возвращаем только сверх запаса: сам возврат долгий, а мир стоит, и запас скоро снова понадобится
    let mut spare = c.free.values().map(|&n| n as usize).sum::<usize>() * BLOCK;
    for &(b, n) in &freed {
        spare += n as usize * BLOCK;
        if spare > SPARE { os::discard(unsafe { BASE.add(b as usize * BLOCK) }, n as usize * BLOCK); }
        c.free.insert(b, n);
    }
    // склеить соседние свободные участки
    let mut out: BTreeMap<u32, u32> = BTreeMap::new();
    for (b, n) in std::mem::take(&mut c.free) {
        if let Some(mut e) = out.last_entry() {
            if e.key() + *e.get() == b { *e.get_mut() += n; continue; }
        }
        out.insert(b, n);
    }
    c.free = out;
    LIVE.store(live, Relaxed);
    LIMIT.store(std::env::var("WR_GC_MB").ok().and_then(|v| v.parse::<usize>().ok()).map_or((live / 4 * 3).max(32 << 20), |m| m << 20), Relaxed);
    SINCE_GC.store(0, Relaxed);
}
