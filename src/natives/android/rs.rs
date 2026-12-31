//! RenderScript: размытие и YUV → RGB — всё, для чего его зовут приложения. Считает процессор.
use super::*;
use crate::heap;
use skia_safe::Data;
use std::{collections::HashMap, sync::{atomic::{AtomicI64, Ordering}, Arc, Condvar, Mutex}};

struct Type { cell: usize, x: usize, y: usize, z: usize, yuv: i32 }
impl Type { fn len(&self) -> usize { let n = self.x * self.y.max(1) * self.z.max(1) * self.cell; if self.yuv != 0 { n * 3 / 2 } else { n } } }
/// Память ячеек: своя или пиксели картинки (тогда результат виден в ней сразу).
enum Mem { Own(Mutex<Vec<u8>>), Pic(Data, usize) }
struct Alloc { ty: Arc<Type>, mem: Mem }
#[derive(Default)]
struct Script { kind: i32, radius: f32, input: Option<Arc<Alloc>> }
#[derive(Clone)]
enum Obj { Ctx(Arc<(Mutex<bool>, Condvar)>), Elem(usize), Type(Arc<Type>), Alloc(Arc<Alloc>), Script(Arc<Mutex<Script>>) }
static ALL: Mutex<Option<HashMap<i64, Obj>>> = Mutex::new(None);
fn put(o: Obj) -> R<u64> { static N: AtomicI64 = AtomicI64::new(16); let i = N.fetch_add(16, Ordering::Relaxed); ALL.lock().unwrap().get_or_insert_with(HashMap::new).insert(i, o); Ok(i as u64) }
fn get(i: i64) -> Option<Obj> { ALL.lock().unwrap().as_ref()?.get(&i).cloned() }
fn alloc(i: i64) -> Option<Arc<Alloc>> { match get(i) { Some(Obj::Alloc(a)) => Some(a), _ => None } }
fn bad(t: &mut Thread, s: &str) -> crate::thread::Exc { t.throw("Landroid/renderscript/RSRuntimeException;", s) }

impl Alloc {
    fn own(ty: Arc<Type>, v: Vec<u8>) -> Alloc { Alloc { ty, mem: Mem::Own(Mutex::new(v)) } }
    /// Строки подряд, без пропусков.
    fn read(&self) -> Vec<u8> {
        match &self.mem {
            Mem::Own(v) => v.lock().unwrap().clone(),
            Mem::Pic(d, row) => { let w = self.ty.x * self.ty.cell; d.as_bytes().chunks(*row).take(self.ty.y.max(1)).flat_map(|r| &r[..w]).copied().collect() }
        }
    }
    fn write(&self, at: usize, b: &[u8]) {
        match &self.mem {
            Mem::Own(v) => { let mut v = v.lock().unwrap(); if at < v.len() { let n = b.len().min(v.len() - at); v[at..at + n].copy_from_slice(&b[..n]) } }
            Mem::Pic(d, row) => {
                // гонку с рисованием Android тоже допускает: картинка общая
                let all = unsafe { std::slice::from_raw_parts_mut(d.as_ptr() as *mut u8, d.size()) }; let w = self.ty.x * self.ty.cell; let mut at = at; let mut b = b;
                while !b.is_empty() && w > 0 { let (y, x) = (at / w, at % w); let n = b.len().min(w - x); let Some(o) = all.get_mut(y * row + x..y * row + x + n) else { return }; o.copy_from_slice(&b[..n]); at += n; b = &b[n..] }
            }
        }
    }
}

/// Размытие по Гауссу с теми же весами, что у Android: sigma = 0.4·r + 0.6, края повторяются.
fn blur(src: &[u8], w: usize, h: usize, cell: usize, radius: f32) -> Vec<u8> {
    if w == 0 || h == 0 || src.len() < w * h * cell { return src.to_vec() }
    let r = radius.ceil().clamp(1., 25.) as usize; let s = 0.4 * radius + 0.6;
    let mut k: Vec<f32> = (0..=2 * r).map(|i| { let d = i as f32 - r as f32; (-d * d / (2. * s * s)).exp() }).collect(); let sum: f32 = k.iter().sum(); k.iter_mut().for_each(|x| *x /= sum);
    let row = w * cell; let mut mid = vec![0f32; row * h]; let mut pad = vec![0f32; (w + 2 * r) * cell];
    for y in 0..h {
        let line = &src[y * row..(y + 1) * row];
        for x in 0..w + 2 * r { let q = x.saturating_sub(r).min(w - 1); for c in 0..cell { pad[x * cell + c] = line[q * cell + c] as f32 } }
        let o = &mut mid[y * row..(y + 1) * row];
        for (i, &f) in k.iter().enumerate() { for (o, p) in o.iter_mut().zip(&pad[i * cell..]) { *o += f * p } }
    }
    let mut out = vec![0u8; row * h]; let mut acc = vec![0f32; row];
    for y in 0..h {
        acc.fill(0.5);
        for (i, &f) in k.iter().enumerate() { let q = (y + i).saturating_sub(r).min(h - 1); for (a, m) in acc.iter_mut().zip(&mid[q * row..(q + 1) * row]) { *a += f * m } }
        for (o, a) in out[y * row..(y + 1) * row].iter_mut().zip(&acc) { *o = *a as u8 }
    }
    out
}
/// Кадр камеры (NV21, YV12, 420) → RGBA.
fn rgb(src: &[u8], w: usize, h: usize, yuv: i32) -> Vec<u8> {
    const YV12: i32 = 0x32315659; let al = |x: usize| x.div_ceil(16) * 16;
    let plain = w * h + w.div_ceil(2) * h.div_ceil(2) * 2; let sy = if yuv == YV12 || src.len() > plain { al(w) } else { w }; let base = sy * h; let sc = al(sy / 2);
    let at = |i: usize, d: i32| src.get(i).map_or(d, |&x| x as i32); let mut o = Vec::with_capacity(w * h * 4);
    for y in 0..h { for x in 0..w {
        let l = at(y * sy + x, 16) - 16; let (v, u) = if yuv == YV12 { (at(base + y / 2 * sc + x / 2, 128), at(base + sc * h.div_ceil(2) + y / 2 * sc + x / 2, 128)) } else { let i = base + y / 2 * sy + (x & !1); (at(i, 128), at(i + 1, 128)) }; let (v, u) = (v - 128, u - 128); let l = l * 298 + 128;
        o.extend([(l + 409 * v) >> 8, (l - 100 * u - 208 * v) >> 8, (l + 516 * u) >> 8].map(|c| c.clamp(0, 255) as u8)); o.push(255);
    } }
    o
}
/// Байт на число по типу RenderScript.
fn size(dt: i32) -> usize { match dt { 1 | 5 | 9 | 13 | 14 | 15 => 2, 2 | 6 | 10 => 4, 3 | 7 | 11 => 8, _ => 1 } }
fn raw(o: Ref, dt: i32) -> &'static mut [u8] { let n = crate::thread::array_len(o) * size(dt); unsafe { std::slice::from_raw_parts_mut(heap::at(o, crate::thread::ARRAY_DATA), n) } }

macro_rules! rs { ($($n:literal => $f:expr),* $(,)?) => { &[$((concat!("Landroid/renderscript/RenderScript;->", $n), { let f: $crate::natives::Native = $f; f })),*] as $crate::natives::Table }; }
// номера мест: 0 — сам объект, 1 — контекст, 3 — первый довод
pub static RS: Table = rs!(
    "_nInit()V" => |_, _| Ok(0), "rsnSystemGetPointerSize()I" => |_, _| Ok(8), "nDeviceCreate()J" => |_, _| Ok(16), "nDeviceDestroy(J)V" => |_, _| Ok(0), "nDeviceSetConfig(JII)V" => |_, _| Ok(0),
    "rsnContextCreate(JIII)J" => |_, _| put(Obj::Ctx(Default::default())), "rsnContextDestroy(J)V" => |_, a| { if let Some(m) = ALL.lock().unwrap().as_mut() { m.remove(&a.j(1)); } Ok(0) },
    "rsnContextSetPriority(JI)V" => |_, _| Ok(0), "rsnContextSetCacheDir(JLjava/lang/String;)V" => |_, _| Ok(0), "rsnContextFinish(J)V" => |_, _| Ok(0), "rsnContextDump(JI)V" => |_, _| Ok(0),
    "nContextInitToClient(J)V" => |_, _| Ok(0), "nContextDeinitToClient(J)V" => |_, a| { if let Some(Obj::Ctx(c)) = get(a.j(1)) { *c.0.lock().unwrap() = true; c.1.notify_all(); } Ok(0) },
    // сообщений от сценариев не бывает: ждём конца
    "nContextPeekMessage(J[I)I" => |t, a| { if let Some(Obj::Ctx(c)) = get(a.j(1)) { t.safe(|| { let mut g = c.0.lock().unwrap(); while !*g { g = c.1.wait(g).unwrap(); } }) } Ok(0) },
    "nContextGetUserMessage(J[I)I" => |_, _| Ok(0), "nContextGetErrorMessage(J)Ljava/lang/String;" => |_, _| Ok(0),
    "rsnObjDestroy(JJ)V" => |_, a| { let o = ALL.lock().unwrap().as_mut().and_then(|m| m.remove(&a.j(3))); drop(o); Ok(0) }, "rsnGetName(JJ)Ljava/lang/String;" => |_, _| Ok(0),
    "rsnElementCreate(JJIZI)J" => |_, a| { let n = match a.i(8) { 3 => 4, n => n.clamp(1, 4) as usize }; put(Obj::Elem(size(a.i(3)) * if (13..=15).contains(&a.i(3)) { 1 } else { n })) },
    "rsnTypeCreate(JJIIIZZI)J" => |t, a| {
        let Some(Obj::Elem(cell)) = get(a.j(3)) else { return Err(bad(t, "неизвестный элемент")) }; let d = |i: usize| a.i(i).max(0) as usize; let (x, y, z) = (d(5), d(6), d(7));
        if x.checked_mul(y.max(1)).and_then(|n| n.checked_mul(z.max(1))).is_none_or(|n| n > 1 << 28) { return Err(bad(t, "слишком много ячеек")) } put(Obj::Type(Arc::new(Type { cell, x, y, z, yuv: a.i(10) })))
    },
    "rsnAllocationCreateTyped(JJIIJ)J" => |t, a| { let Some(Obj::Type(ty)) = get(a.j(3)) else { return Err(bad(t, "неизвестный тип")) }; let v = vec![0; ty.len()]; put(Obj::Alloc(Arc::new(Alloc::own(ty, v)))) },
    "rsnAllocationCreateFromBitmap(JJILandroid/graphics/Bitmap;I)J" => |t, a| { let v = take(t, a.r(6))?; let Some(Obj::Type(ty)) = get(a.j(3)) else { return Err(bad(t, "неизвестный тип")) }; let mut v = v; v.resize(ty.len(), 0); put(Obj::Alloc(Arc::new(Alloc::own(ty, v)))) },
    "rsnAllocationCreateBitmapBackedAllocation(JJILandroid/graphics/Bitmap;I)J" => |t, a| {
        let Some(b) = bitmap::of(t, a.r(6)) else { return Err(bad(t, "нет картинки")) }; let Some(Obj::Type(ty)) = get(a.j(3)) else { return Err(bad(t, "неизвестный тип")) };
        if b.info.min_row_bytes() < ty.x * ty.cell || (b.info.height() as usize) < ty.y.max(1) { return Err(bad(t, "картинка меньше, чем ячеек")) } put(Obj::Alloc(Arc::new(Alloc { ty, mem: Mem::Pic(b.data.clone(), b.row) })))
    },
    "rsnAllocationCopyFromBitmap(JJLandroid/graphics/Bitmap;)V" => |t, a| { let v = take(t, a.r(5))?; if let Some(x) = alloc(a.j(3)) { x.write(0, &v) } Ok(0) },
    "rsnAllocationCopyToBitmap(JJLandroid/graphics/Bitmap;)V" => |t, a| {
        let Some(b) = bitmap::of(t, a.r(5)) else { return Err(bad(t, "нет картинки")) }; let Some(x) = alloc(a.j(3)) else { return Ok(0) };
        if !matches!(&x.mem, Mem::Pic(d, _) if d.as_ptr() == b.data.as_ptr()) { let v = x.read(); let (w, row) = (b.info.min_row_bytes(), b.row); for (o, i) in b.pixels().chunks_mut(row).zip(v.chunks(x.ty.x.max(1) * x.ty.cell)) { let n = w.min(i.len()).min(o.len()); o[..n].copy_from_slice(&i[..n]) } } b.touch(); Ok(0)
    },
    "rsnAllocationData1D(JJIIILjava/lang/Object;IIIZ)V" => |t, a| { if a.r(8) == 0 { return Err(t.npe("d == null")) } if let Some(x) = alloc(a.j(3)) { let b = raw(a.r(8), a.i(10)); let n = (a.i(9).max(0) as usize).min(b.len()); x.write(a.i(5).max(0) as usize * x.ty.cell, &b[..n]) } Ok(0) },
    "rsnAllocationData2D(JJIIIIIILjava/lang/Object;IIIZ)V" => |t, a| {
        if a.r(11) == 0 { return Err(t.npe("d == null")) } if let Some(x) = alloc(a.j(3)) { let b = raw(a.r(11), a.i(13)); let w = a.i(9).max(0) as usize * x.ty.cell; if w > 0 { for (i, r) in b.chunks(w).take(a.i(10).max(0) as usize).enumerate() { x.write(((a.i(6).max(0) as usize + i) * x.ty.x + a.i(5).max(0) as usize) * x.ty.cell, r) } } } Ok(0)
    },
    "rsnAllocationRead(JJLjava/lang/Object;IIZ)V" => |t, a| { if a.r(5) == 0 { return Err(t.npe("d == null")) } if let Some(x) = alloc(a.j(3)) { let v = x.read(); let b = raw(a.r(5), a.i(6)); let n = b.len().min(v.len()); b[..n].copy_from_slice(&v[..n]) } Ok(0) },
    "rsnAllocationSyncAll(JJI)V" => |_, _| Ok(0), "rsnAllocationGenerateMipmaps(JJ)V" => |_, _| Ok(0),
    "rsnScriptIntrinsicCreate(JIJ)J" => |t, a| { let kind = a.i(3); if !matches!(kind, 5 | 6) { eprintln!("не сделано: сценарий RenderScript {kind}"); return Err(bad(t, "сценарий не поддерживается")) } put(Obj::Script(Arc::new(Mutex::new(Script { kind, radius: 5., input: None })))) },
    "rsnScriptSetVarF(JJIF)V" => |_, a| { if let Some(Obj::Script(s)) = get(a.j(3)) { s.lock().unwrap().radius = a.f(6).clamp(0.1, 25.) } Ok(0) },
    "rsnScriptSetVarObj(JJIJ)V" => |_, a| { if let Some(Obj::Script(s)) = get(a.j(3)) { s.lock().unwrap().input = alloc(a.j(6)) } Ok(0) },
    "rsnScriptForEach(JJI[JJ[B[I)V" => |t, a| {
        let (Some(Obj::Script(s)), Some(out)) = (get(a.j(3)), alloc(a.j(7))) else { return Ok(0) }; let (kind, r, i) = { let s = s.lock().unwrap(); (s.kind, s.radius, s.input.clone()) }; let Some(i) = i else { return Err(bad(t, "у сценария нет входа")) };
        t.safe(|| { let v = i.read(); let o = if kind == 5 { blur(&v, i.ty.x, i.ty.y.max(1), i.ty.cell, r) } else { rgb(&v, out.ty.x, out.ty.y.max(1), i.ty.yuv) }; if kind == 6 && out.ty.cell != 4 { return } if i.ty.x * i.ty.cell == out.ty.x * out.ty.cell || kind == 6 { out.write(0, &o) } }); Ok(0)
    },
);
/// Пиксели картинки строками подряд.
fn take(t: &mut Thread, o: Ref) -> R<Vec<u8>> { let Some(b) = bitmap::of(t, o) else { return Err(bad(t, "нет картинки")) }; let w = b.info.min_row_bytes(); Ok(b.pixels().chunks(b.row).flat_map(|r| &r[..w.min(r.len())]).copied().collect()) }

#[test]
fn blur_keeps_flat_and_spreads_dot() {
    let flat = vec![77u8; 20 * 9 * 4]; assert_eq!(blur(&flat, 20, 9, 4, 25.), flat);
    let mut dot = vec![0u8; 41 * 41]; dot[20 * 41 + 20] = 255; let o = blur(&dot, 41, 41, 1, 5.); assert!(o[20 * 41 + 20] < 20 && o[20 * 41 + 20] > 3 && o[20 * 41 + 18] == o[20 * 41 + 22] && o[18 * 41 + 20] == o[20 * 41 + 18] && o[0] == 0);
    assert_eq!(rgb(&[235, 235, 235, 235, 128, 128], 2, 2, 0), [255; 16]); assert_eq!(rgb(&[16, 16, 16, 16, 128, 128], 2, 2, 17)[..4], [0, 0, 0, 255]);
}
