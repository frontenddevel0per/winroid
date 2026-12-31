//! AssetManager, ApkAssets, StringBlock, XmlBlock.
use super::*;
use crate::{heap, joff, natives::{io, lang::nop}, posix, res::*};
use std::sync::Arc;

struct Asset { b: std::borrow::Cow<'static, [u8]>, pos: usize }
enum Strings { Pool(Pool), Owned(Pool, #[allow(dead_code)] Box<[u8]>), None }
impl Strings { fn pool(&self) -> Option<&Pool> { match self { Strings::Pool(p) | Strings::Owned(p, _) => Some(p), Strings::None => None } } }
pub fn asset_bytes(a: A, i: usize) -> &'static [u8] { &obj::<Asset>(a, i).b }
struct ApkRef { apk: &'static Apk }

fn apk(a: A, i: usize) -> &'static Apk { obj::<ApkRef>(a, i).apk }
fn man(a: A) -> &'static mut Manager { obj(a, 0) }
fn missing(t: &mut Thread, p: &str) -> Exc { t.throw("Ljava/io/FileNotFoundException;", p) }
fn str16(t: &mut Thread, s: Option<Vec<u16>>) -> R<u64> { Ok(match s { Some(s) => t.string16(&s)?, None => 0 } as u64) }
fn opt_str(t: &mut Thread, s: Option<String>) -> R<u64> { Ok(match s { Some(s) => t.string(&s)?, None => 0 } as u64) }

macro_rules! tv { ($t:expr, $n:literal, $d:literal) => { joff!($t, "Landroid/util/TypedValue;", $n, $d) }; }
fn fill(t: &mut Thread, o: Ref, f: Found) -> R<u64> {
    let c = if f.cookie < 0 { -1 } else { f.cookie + 1 };
    heap::put(o, tv!(t, "type", "I"), f.v.kind as i32);
    heap::put(o, tv!(t, "assetCookie", "I"), c);
    heap::put(o, tv!(t, "data", "I"), f.v.data);
    heap::put(o, tv!(t, "string", "Ljava/lang/CharSequence;"), 0u32);
    heap::put(o, tv!(t, "resourceId", "I"), f.res);
    heap::put(o, tv!(t, "changingConfigurations", "I"), f.flags);
    heap::put(o, tv!(t, "density", "I"), f.density as i32);
    Ok(c as u32 as u64)
}
fn entry_fd(t: &mut Thread, a: &'static Apk, name: &str, out: Ref) -> R<u64> {
    let bad = |t: &mut Thread| missing(t, "This file can not be opened as a file descriptor; it is probably compressed");
    let (Some(z), true) = (a.zip, a.file(name).is_some()) else { return Err(missing(t, name)) };
    let e = z.find(name).unwrap();
    let Some(raw) = z.raw(&e).filter(|_| e.method == 0) else { return Err(bad(t)) };
    let off = raw.as_ptr() as usize - z.b.as_ptr() as usize;
    let Ok(fd) = posix::open(&a.path, 0, 0) else { return Err(bad(t)) };
    array_mut::<i64>(out)[..2].copy_from_slice(&[off as i64, raw.len() as i64]);
    let f = io::new_fd(t, fd)?;
    Ok(new_with(t, "Landroid/os/ParcelFileDescriptor;", "(Ljava/io/FileDescriptor;)V", &[f])? as u64)
}
fn asset(b: &'static [u8]) -> R<u64> { boxed(Asset { b: b.into(), pos: 0 }) }
/// Файл в любом из архивов: последний добавленный важнее.
fn anywhere(m: &Manager, name: &str) -> Option<(usize, &'static [u8])> { m.apks.iter().enumerate().rev().find_map(|(i, a)| Some((i, a.file(name)?))) }
/// Для нативного кода: указатель на менеджер и содержимое файла из assets/.
pub fn manager(t: &mut Thread, o: Ref) -> u64 { let f = crate::class::class_of(o).field("mObject", "J").off(); let _ = t; heap::get(o, f) }
pub fn asset_file(m: u64, n: &str) -> Option<&'static [u8]> { if m == 0 { return None } anywhere(unsafe { &*(m as *const Manager) }, &format!("assets/{}", posix::normal(&format!("/{n}")).trim_start_matches('/'))).map(|x| x.1) }
fn xml(t: &mut Thread, b: Option<&'static [u8]>, name: &str) -> R<u64> {
    let Some(b) = b else { return Err(missing(t, name)) };
    match Xml::new(b) { Some(x) => Ok(Arc::into_raw(Arc::new(x)) as u64), None => Err(missing(t, &format!("Corrupt XML binary file: {name}"))) }
}
fn cookie(t: &mut Thread, a: A, i: usize) -> R<&'static Apk> { match man(a).apks.get((a.i(i) as usize).wrapping_sub(1)) { Some(x) => Ok(x), None => Err(iae(t, "Bad cookie")) } }
fn style_args(a: A, i: usize) -> Option<&'static XmlState> { opt::<XmlState>(a, i).map(|x| &*x) }
fn raw<'a>(p: i64, n: usize) -> &'a mut [i32] { unsafe { std::slice::from_raw_parts_mut(p as usize as *mut i32, n) } }
fn ints<'a>(o: Ref) -> Option<&'a mut [i32]> { (o != 0).then(|| array_mut::<i32>(o)) }

pub static TABLE: Table = &[
    // ---- ApkAssets ----
    ("Landroid/content/res/ApkAssets;->nativeLoad(ILjava/lang/String;ILandroid/content/res/loader/AssetsProvider;)J", |t, a| {
        let p = text(a.r(1));
        match a.i(0) {
            0 => match Apk::open(&p) { Ok(x) => boxed(ApkRef { apk: x }), Err(e) => Err(t.throw("Ljava/io/IOException;", &format!("Failed to load asset path {p}: {e}"))) },
            2 => match std::fs::read(posix::host(&p)) { Ok(b) => boxed(ApkRef { apk: Apk::arsc(b, &p) }), Err(_) => Err(t.throw("Ljava/io/IOException;", &format!("Failed to load asset path {p}"))) },
            _ => Err(t.throw("Ljava/io/IOException;", &format!("Failed to load asset path {p}"))),
        }
    }),
    ("Landroid/content/res/ApkAssets;->nativeLoadEmpty(ILandroid/content/res/loader/AssetsProvider;)J", |_, _| boxed(ApkRef { apk: Apk::empty("empty") })),
    ("Landroid/content/res/ApkAssets;->nativeDestroy(J)V", |_, a| { drop_box::<ApkRef>(a.j(0) as usize); Ok(0) }),
    ("Landroid/content/res/ApkAssets;->nativeGetAssetPath(J)Ljava/lang/String;", |t, a| Ok(t.string(&apk(a, 0).path)? as u64)),
    ("Landroid/content/res/ApkAssets;->nativeGetStringBlock(J)J", |_, a| boxed(apk(a, 0).pool.map_or(Strings::None, Strings::Pool))),
    ("Landroid/content/res/ApkAssets;->nativeIsUpToDate(J)Z", |_, _| Ok(1)),
    ("Landroid/content/res/ApkAssets;->nativeOpenXml(JLjava/lang/String;)J", |t, a| { let n = text(a.r(2)); xml(t, apk(a, 0).file(&n), &n) }),
    ("Landroid/content/res/ApkAssets;->nativeDefinesOverlayable(J)Z", |_, _| Ok(0)),
    ("Landroid/content/res/ApkAssets;->nativeGetOverlayableInfo(JLjava/lang/String;)Landroid/content/om/OverlayableInfo;", nop),
    // ---- StringBlock ----
    ("Landroid/content/res/StringBlock;->nativeCreate([BII)J", |t, a| {
        let b: Box<[u8]> = array::<u8>(a.r(0)).get(a.u(1)..a.u(1) + a.u(2)).unwrap_or(&[]).into();
        let Some(p) = Pool::new(unsafe { &*(&*b as *const [u8]) }) else { return Err(iae(t, "bad string block")) };
        boxed(Strings::Owned(p, b))
    }),
    ("Landroid/content/res/StringBlock;->nativeDestroy(J)V", |_, a| { drop_box::<Strings>(a.j(0) as usize); Ok(0) }),
    ("Landroid/content/res/StringBlock;->nativeGetSize(J)I", |_, a| Ok(obj::<Strings>(a, 0).pool().map_or(0, |p| p.count) as u64)),
    ("Landroid/content/res/StringBlock;->nativeGetString(JI)Ljava/lang/String;", |t, a| { let s = obj::<Strings>(a, 0).pool().and_then(|p| p.utf16(a.u(2))); str16(t, s) }),
    ("Landroid/content/res/StringBlock;->nativeGetStyle(JI)[I", |t, a| {
        let s = obj::<Strings>(a, 0).pool().map_or(vec![], |p| p.style(a.u(2)));
        if s.is_empty() { return Ok(0); }
        let r = t.array_of("I", s.len())?;
        array_mut::<i32>(r).copy_from_slice(&s);
        Ok(r as u64)
    }),
    // ---- AssetManager ----
    ("Landroid/content/res/AssetManager;->nativeCreate()J", |_, _| boxed(Manager::default())),
    ("Landroid/content/res/AssetManager;->nativeDestroy(J)V", |_, a| { drop_box::<Manager>(a.j(0) as usize); Ok(0) }),
    ("Landroid/content/res/AssetManager;->nativeSetApkAssets(J[Landroid/content/res/ApkAssets;Z)V", |t, a| {
        let off = joff!(t, "Landroid/content/res/ApkAssets;", "mNativePtr", "J");
        man(a).set(array::<Ref>(a.r(2)).iter().map(|&o| unsafe { (*(heap::get::<i64>(o, off) as usize as *const ApkRef)).apk }).collect());
        Ok(0)
    }),
    ("Landroid/content/res/AssetManager;->nativeSetConfiguration(JIILjava/lang/String;IIIIIIIIIIIIIII)V", |_, a| {
        let mut c = Config { mcc: a.i(2) as u16, mnc: a.i(3) as u16, orientation: a.i(5) as u8, touch: a.i(6) as u8, density: a.i(7) as u16, keyboard: a.i(8) as u8, input: a.i(9) as u8, navigation: a.i(10) as u8, width: a.i(11) as u16, height: a.i(12) as u16,
            sw: a.i(13) as u16, wdp: a.i(14) as u16, hdp: a.i(15) as u16, layout: a.i(16) as u8, layout2: (a.i(16) >> 8 & 3) as u8, ui: a.i(17) as u8, color: a.i(18) as u8, sdk: a.i(19) as u16, ..Config::default() };
        if a.r(4) != 0 { c.set_locale(&text(a.r(4))); }
        man(a).configure(c);
        Ok(0)
    }),
    ("Landroid/content/res/AssetManager;->nativeGetAssignedPackageIdentifiers(JZZ)Landroid/util/SparseArray;", |t, a| {
        let o = new_with(t, "Landroid/util/SparseArray;", "()V", &[])?;
        for (id, n) in man(a).packages() { let s = t.string(&n)?; let m = crate::jmethod!(t, "Landroid/util/SparseArray;", "put", "(ILjava/lang/Object;)V"); t.call(m, &[o, id as u32, s])?; }
        Ok(o as u64)
    }),
    ("Landroid/content/res/AssetManager;->nativeContainsAllocatedTable(J)Z", |_, _| Ok(0)),
    ("Landroid/content/res/AssetManager;->nativeGetOverlayableMap(JLjava/lang/String;)Ljava/util/Map;", nop),
    ("Landroid/content/res/AssetManager;->nativeGetOverlayablesToString(JLjava/lang/String;)Ljava/lang/String;", |t, _| Ok(t.string("")? as u64)),
    ("Landroid/content/res/AssetManager;->nativeCreateIdmapsForStaticOverlaysTargetingAndroid()[Ljava/lang/String;", |t, _| Ok(t.array_of("Ljava/lang/String;", 0)? as u64)),
    ("Landroid/content/res/AssetManager;->nativeGetSizeConfigurations(J)[Landroid/content/res/Configuration;", |t, _| Ok(t.array_of("Landroid/content/res/Configuration;", 0)? as u64)),
    ("Landroid/content/res/AssetManager;->nativeGetLocales(JZ)[Ljava/lang/String;", |t, a| { let v = man(a).locales(a.b(2)); Ok(t.string_array(&v)? as u64) }),
    ("Landroid/content/res/AssetManager;->nativeSetResourceResolutionLoggingEnabled(JZ)V", nop),
    ("Landroid/content/res/AssetManager;->nativeGetLastResourceResolution(J)Ljava/lang/String;", nop),
    ("Landroid/content/res/AssetManager;->getGlobalAssetCount()I", nop), ("Landroid/content/res/AssetManager;->getGlobalAssetManagerCount()I", nop), ("Landroid/content/res/AssetManager;->getAssetAllocations()Ljava/lang/String;", nop),
    // файлы
    ("Landroid/content/res/AssetManager;->nativeList(JLjava/lang/String;)[Ljava/lang/String;", |t, a| {
        let p = text(a.r(2));
        let pre = if p.is_empty() { "assets/".to_string() } else { format!("assets/{}/", p.trim_matches('/')) };
        let mut s = std::collections::BTreeSet::new();
        for z in man(a).apks.iter().filter_map(|x| x.zip) { for (n, _) in &z.entries { if let Some(r) = n.strip_prefix(pre.as_bytes()) { let r = String::from_utf8_lossy(r); let r = r.split('/').next().unwrap(); if !r.is_empty() { s.insert(r.to_string()); } } } }
        Ok(t.string_array(&s.into_iter().collect::<Vec<_>>())? as u64)
    }),
    ("Landroid/content/res/AssetManager;->nativeOpenAsset(JLjava/lang/String;I)J", |t, a| { let n = text(a.r(2)); match anywhere(man(a), &format!("assets/{}", posix::normal(&format!("/{n}")).trim_start_matches('/'))) { Some((_, b)) => asset(b), None => Err(missing(t, &n)) } }),
    ("Landroid/content/res/AssetManager;->nativeOpenAssetFd(JLjava/lang/String;[J)Landroid/os/ParcelFileDescriptor;", |t, a| { let n = format!("assets/{}", text(a.r(2))); match anywhere(man(a), &n) { Some((i, _)) => entry_fd(t, man(a).apks[i], &n, a.r(3)), None => Err(missing(t, &text(a.r(2)))) } }),
    ("Landroid/content/res/AssetManager;->nativeOpenNonAsset(JILjava/lang/String;I)J", |t, a| {
        let n = text(a.r(3));
        let b = if a.i(2) != 0 { cookie(t, a, 2)?.file(&n) } else { anywhere(man(a), &n).map(|x| x.1) };
        match b { Some(b) => asset(b), None => Err(missing(t, &n)) }
    }),
    ("Landroid/content/res/AssetManager;->nativeOpenNonAssetFd(JILjava/lang/String;[J)Landroid/os/ParcelFileDescriptor;", |t, a| {
        let n = text(a.r(3));
        let x = if a.i(2) != 0 { cookie(t, a, 2)? } else { match anywhere(man(a), &n) { Some((i, _)) => man(a).apks[i], None => return Err(missing(t, &n)) } };
        entry_fd(t, x, &n, a.r(4))
    }),
    ("Landroid/content/res/AssetManager;->nativeOpenXmlAsset(JILjava/lang/String;)J", |t, a| { let n = text(a.r(3)); let b = if a.i(2) != 0 { cookie(t, a, 2)?.file(&n) } else { anywhere(man(a), &n).map(|x| x.1) }; xml(t, b, &n) }),
    ("Landroid/content/res/AssetManager;->nativeAssetDestroy(J)V", |_, a| { drop_box::<Asset>(a.j(0) as usize); Ok(0) }),
    ("Landroid/content/res/AssetManager;->nativeAssetReadChar(J)I", |_, a| { let x = obj::<Asset>(a, 0); Ok(match x.b.get(x.pos) { Some(&c) => { x.pos += 1; c as u64 } None => u32::MAX as u64 }) }),
    ("Landroid/content/res/AssetManager;->nativeAssetRead(J[BII)I", |t, a| {
        let x = obj::<Asset>(a, 0);
        if a.i(4) == 0 { return Ok(0); }
        let Some(out) = array_mut::<u8>(a.r(2)).get_mut(a.u(3)..a.u(3).wrapping_add(a.u(4))) else { return Err(t.throw("Ljava/lang/IndexOutOfBoundsException;", "read")) };
        let n = out.len().min(x.b.len() - x.pos);
        if n == 0 { return Ok(u32::MAX as u64); }
        out[..n].copy_from_slice(&x.b[x.pos..x.pos + n]);
        x.pos += n;
        Ok(n as u64)
    }),
    ("Landroid/content/res/AssetManager;->nativeAssetSeek(JJI)J", |_, a| { let x = obj::<Asset>(a, 0); let base = match a.i(4) { 0 => x.pos as i64, w if w > 0 => x.b.len() as i64, _ => 0 }; x.pos = (base + a.j(2)).clamp(0, x.b.len() as i64) as usize; Ok(x.pos as u64) }),
    ("Landroid/content/res/AssetManager;->nativeAssetGetLength(J)J", |_, a| Ok(obj::<Asset>(a, 0).b.len() as u64)),
    ("Landroid/content/res/AssetManager;->nativeAssetGetRemainingLength(J)J", |_, a| { let x = obj::<Asset>(a, 0); Ok((x.b.len() - x.pos) as u64) }),
    // значения
    ("Landroid/content/res/AssetManager;->nativeGetResourceValue(JISLandroid/util/TypedValue;Z)I", |t, a| {
        let m = man(a);
        let Some(mut f) = m.get(a.r(2), false, a.i(3) as u16) else { return Ok(u32::MAX as u64) };
        if a.b(5) { f = m.resolve(f); }
        fill(t, a.r(4), f)
    }),
    ("Landroid/content/res/AssetManager;->nativeGetResourceBagValue(JIILandroid/util/TypedValue;)I", |t, a| {
        let m = man(a);
        let Some(b) = m.bag(a.r(2)) else { return Ok(u32::MAX as u64) };
        let Some(e) = b.e.iter().find(|e| e.key == a.r(3)) else { return Ok(u32::MAX as u64) };
        let f = m.resolve(Found { v: e.v, cookie: e.cookie, density: 0, flags: b.flags, res: 0 });
        fill(t, a.r(4), f)
    }),
    ("Landroid/content/res/AssetManager;->nativeGetStyleAttributes(JI)[I", |t, a| { let Some(b) = man(a).bag(a.r(2)) else { return Ok(0) }; let r = t.array_of("I", b.e.len())?; for (x, e) in array_mut::<u32>(r).iter_mut().zip(&b.e) { *x = e.key; } Ok(r as u64) }),
    ("Landroid/content/res/AssetManager;->nativeGetResourceStringArray(JI)[Ljava/lang/String;", |t, a| {
        let m = man(a);
        let Some(b) = m.bag(a.r(2)) else { return Ok(0) };
        let r = t.array_of("Ljava/lang/String;", b.e.len())?;
        for (i, e) in b.e.iter().enumerate() {
            let f = m.resolve(Found { v: e.v, cookie: e.cookie, density: 0, flags: 0, res: 0 });
            if f.v.kind == STRING { if let Some(s) = m.apks[f.cookie as usize].pool.and_then(|p| p.utf16(f.v.data as usize)) { let s = t.string16(&s)?; array_mut::<Ref>(r)[i] = s; } }
        }
        Ok(r as u64)
    }),
    ("Landroid/content/res/AssetManager;->nativeGetResourceStringArrayInfo(JI)[I", |t, a| {
        let m = man(a);
        let Some(b) = m.bag(a.r(2)) else { return Ok(0) };
        let r = t.array_of("I", b.e.len() * 2)?;
        for (i, e) in b.e.iter().enumerate() { let f = m.resolve(Found { v: e.v, cookie: e.cookie, density: 0, flags: 0, res: 0 }); let s = f.v.kind == STRING; array_mut::<i32>(r)[i * 2..i * 2 + 2].copy_from_slice(&if s { [f.cookie + 1, f.v.data as i32] } else { [-1, -1] }); }
        Ok(r as u64)
    }),
    ("Landroid/content/res/AssetManager;->nativeGetResourceIntArray(JI)[I", |t, a| {
        let m = man(a);
        let Some(b) = m.bag(a.r(2)) else { return Ok(0) };
        let r = t.array_of("I", b.e.len())?;
        for (x, e) in array_mut::<u32>(r).iter_mut().zip(&b.e) { let f = m.resolve(Found { v: e.v, cookie: e.cookie, density: 0, flags: 0, res: 0 }); *x = if (0x10..=0x1f).contains(&f.v.kind) { f.v.data } else { 0 }; }
        Ok(r as u64)
    }),
    ("Landroid/content/res/AssetManager;->nativeGetResourceArraySize(JI)I", |_, a| Ok(man(a).bag(a.r(2)).map_or(-1, |b| b.e.len() as i32) as u32 as u64)),
    ("Landroid/content/res/AssetManager;->nativeGetResourceArray(JI[I)I", |t, a| {
        let m = man(a);
        let Some(b) = m.bag(a.r(2)) else { return Ok(u32::MAX as u64) };
        let out = array_mut::<i32>(a.r(3));
        if out.len() < b.e.len() * FIELDS { return Err(iae(t, "Input array is not large enough")); }
        for (o, e) in out.chunks_exact_mut(FIELDS).zip(&b.e) {
            let mut f = m.resolve(Found { v: e.v, cookie: e.cookie, density: 0, flags: b.flags, res: 0 });
            if f.v.kind == REFERENCE && f.v.data == 0 { f.v = Value::default(); f.cookie = -1; }
            o.copy_from_slice(&[f.v.kind as i32, f.v.data as i32, if f.cookie < 0 { -1 } else { f.cookie + 1 }, f.res as i32, f.flags as i32, f.density as i32, 0]);
        }
        Ok(b.e.len() as u64)
    }),
    ("Landroid/content/res/AssetManager;->nativeGetResourceIdentifier(JLjava/lang/String;Ljava/lang/String;Ljava/lang/String;)I", |_, a| { let s = |i: usize| if a.r(i) == 0 { String::new() } else { text(a.r(i)) }; Ok(man(a).find(&s(2), &s(3), &s(4)) as u64) }),
    ("Landroid/content/res/AssetManager;->nativeGetResourceName(JI)Ljava/lang/String;", |t, a| { let n = man(a).name(a.r(2)).map(|(p, y, n)| format!("{p}:{y}/{n}")); opt_str(t, n) }),
    ("Landroid/content/res/AssetManager;->nativeGetResourcePackageName(JI)Ljava/lang/String;", |t, a| { let n = man(a).name(a.r(2)).map(|x| x.0); opt_str(t, n) }),
    ("Landroid/content/res/AssetManager;->nativeGetResourceTypeName(JI)Ljava/lang/String;", |t, a| { let n = man(a).name(a.r(2)).map(|x| x.1); opt_str(t, n) }),
    ("Landroid/content/res/AssetManager;->nativeGetResourceEntryName(JI)Ljava/lang/String;", |t, a| { let n = man(a).name(a.r(2)).map(|x| x.2); opt_str(t, n) }),
    // стили и темы
    ("Landroid/content/res/AssetManager;->nativeApplyStyle(JJIIJ[IJJ)V", |_, a| {
        let at = array::<i32>(a.r(8));
        let s = Sources { xml: style_args(a, 6), values: None, theme: opt::<Theme>(a, 2).map(|x| &*x), style_attr: a.r(4), style_res: a.r(5), plain: false };
        style(man(a), s, at, raw(a.j(9), at.len() * FIELDS), Some(raw(a.j(11), at.len() + 1)));
        Ok(0)
    }),
    ("Landroid/content/res/AssetManager;->nativeResolveAttrs(JJII[I[I[I[I)Z", |_, a| {
        let at = array::<i32>(a.r(7));
        let s = Sources { xml: None, values: ints(a.r(6)).map(|x| &*x), theme: opt::<Theme>(a, 2).map(|x| &*x), style_attr: a.r(4), style_res: a.r(5), plain: true };
        style(man(a), s, at, array_mut(a.r(8)), ints(a.r(9)));
        Ok(1)
    }),
    ("Landroid/content/res/AssetManager;->nativeRetrieveAttributes(JJ[I[I[I)Z", |_, a| {
        let at = array::<i32>(a.r(4));
        style(man(a), Sources { xml: style_args(a, 2), values: None, theme: None, style_attr: 0, style_res: 0, plain: true }, at, array_mut(a.r(5)), ints(a.r(6)));
        Ok(1)
    }),
    ("Landroid/content/res/AssetManager;->nativeAttributeResolutionStack(JJIII)[I", |t, _| Ok(t.array_of("I", 0)? as u64)),
    ("Landroid/content/res/AssetManager;->nativeThemeCreate(J)J", |_, _| boxed(Theme::default())),
    ("Landroid/content/res/AssetManager;->nativeThemeDestroy(J)V", |_, a| { drop_box::<Theme>(a.j(0) as usize); Ok(0) }),
    ("Landroid/content/res/AssetManager;->nativeThemeApplyStyle(JJIZ)V", |_, a| { obj::<Theme>(a, 2).apply(man(a), a.r(4), a.b(5)); Ok(0) }),
    ("Landroid/content/res/AssetManager;->nativeThemeCopy(JJJJ)V", |_, a| { *obj::<Theme>(a, 2) = obj::<Theme>(a, 6).clone(); Ok(0) }),
    ("Landroid/content/res/AssetManager;->nativeThemeClear(J)V", |_, a| { obj::<Theme>(a, 0).clear(); Ok(0) }),
    ("Landroid/content/res/AssetManager;->nativeThemeGetAttributeValue(JJILandroid/util/TypedValue;Z)I", |t, a| {
        let Some(mut f) = obj::<Theme>(a, 2).get(a.r(4)) else { return Ok(u32::MAX as u64) };
        if a.b(6) { f = man(a).resolve(f); }
        fill(t, a.r(5), f)
    }),
    ("Landroid/content/res/AssetManager;->nativeThemeGetChangingConfigurations(J)I", |_, a| Ok(obj::<Theme>(a, 0).flags as u64)),
    ("Landroid/content/res/AssetManager;->nativeThemeDump(JJILjava/lang/String;Ljava/lang/String;)V", nop),
    // ---- XmlBlock ----
    ("Landroid/content/res/XmlBlock;->nativeCreate([BII)J", |t, a| {
        let b = array::<u8>(a.r(0)).get(a.u(1)..a.u(1) + a.u(2)).unwrap_or(&[]).to_vec();
        match Xml::owned(b) { Some(x) => Ok(Arc::into_raw(Arc::new(x)) as u64), None => Err(iae(t, "bad XML block")) }
    }),
    ("Landroid/content/res/XmlBlock;->nativeDestroy(J)V", |_, a| { drop(unsafe { Arc::from_raw(a.j(0) as usize as *const Xml) }); Ok(0) }),
    ("Landroid/content/res/XmlBlock;->nativeGetStringBlock(J)J", |_, a| boxed(Strings::Pool(obj::<Xml>(a, 0).pool))),
    ("Landroid/content/res/XmlBlock;->nativeCreateParseState(JI)J", |_, a| { let p = a.j(0) as usize as *const Xml; boxed(XmlState::new(unsafe { Arc::increment_strong_count(p); Arc::from_raw(p) }, a.r(2))) }),
    ("Landroid/content/res/XmlBlock;->nativeDestroyParseState(J)V", |_, a| { drop_box::<XmlState>(a.j(0) as usize); Ok(0) }),
    ("Landroid/content/res/XmlBlock;->nativeNext(J)I", |_, a| { let s = obj::<XmlState>(a, 0); loop { let e = s.step(); if e < 0x100 { return Ok(e as u64); } } }),
    ("Landroid/content/res/XmlBlock;->nativeGetNamespace(J)I", |_, a| n(obj::<XmlState>(a, 0).ns())),
    ("Landroid/content/res/XmlBlock;->nativeGetName(J)I", |_, a| n(obj::<XmlState>(a, 0).name())),
    ("Landroid/content/res/XmlBlock;->nativeGetText(J)I", |_, a| n(obj::<XmlState>(a, 0).text())),
    ("Landroid/content/res/XmlBlock;->nativeGetLineNumber(J)I", |_, a| n(obj::<XmlState>(a, 0).line())),
    ("Landroid/content/res/XmlBlock;->nativeGetAttributeCount(J)I", |_, a| n(obj::<XmlState>(a, 0).attrs() as i32)),
    ("Landroid/content/res/XmlBlock;->nativeGetAttributeNamespace(JI)I", |_, a| n(obj::<XmlState>(a, 0).attr_field(a.u(2), 0))),
    ("Landroid/content/res/XmlBlock;->nativeGetAttributeName(JI)I", |_, a| n(obj::<XmlState>(a, 0).attr_field(a.u(2), 1))),
    ("Landroid/content/res/XmlBlock;->nativeGetAttributeStringValue(JI)I", |_, a| n(obj::<XmlState>(a, 0).attr_field(a.u(2), 2))),
    ("Landroid/content/res/XmlBlock;->nativeGetAttributeResource(JI)I", |_, a| n(obj::<XmlState>(a, 0).attr_res(a.u(2)) as i32)),
    ("Landroid/content/res/XmlBlock;->nativeGetAttributeDataType(JI)I", |_, a| n(obj::<XmlState>(a, 0).attr_value(a.u(2)).kind as i32)),
    ("Landroid/content/res/XmlBlock;->nativeGetAttributeData(JI)I", |_, a| n(obj::<XmlState>(a, 0).attr_value(a.u(2)).data as i32)),
    ("Landroid/content/res/XmlBlock;->nativeGetAttributeIndex(JLjava/lang/String;Ljava/lang/String;)I", |t, a| {
        if a.r(3) == 0 { return Err(t.npe("name == null")); }
        let s = obj::<XmlState>(a, 0);
        let (ns, name) = ((a.r(2) != 0).then(|| chars(a.r(2))), chars(a.r(3)));
        n((0..s.attrs()).find(|&i| { let f = |k| { let x = s.attr_field(i, k); (x >= 0).then(|| s.x.pool.utf16(x as usize)).flatten() }; f(1).as_ref() == Some(&name) && f(0) == ns }).map_or(-1, |i| i as i32))
    }),
    ("Landroid/content/res/XmlBlock;->nativeGetIdAttribute(J)I", |_, a| { let s = obj::<XmlState>(a, 0); n(s.special(7).map_or(-1, |i| s.attr_field(i, 2))) }),
    ("Landroid/content/res/XmlBlock;->nativeGetClassAttribute(J)I", |_, a| { let s = obj::<XmlState>(a, 0); n(s.special(8).map_or(-1, |i| s.attr_field(i, 2))) }),
    ("Landroid/content/res/XmlBlock;->nativeGetStyleAttribute(J)I", |_, a| n(obj::<XmlState>(a, 0).style().filter(|v| v.kind == REFERENCE || v.kind == ATTRIBUTE).map_or(0, |v| v.data as i32))),
    ("Landroid/content/res/XmlBlock;->nativeGetSourceResId(J)I", |_, a| n(obj::<XmlState>(a, 0).source as i32)),
];
fn n(v: i32) -> R<u64> { Ok(v as u32 as u64) }
