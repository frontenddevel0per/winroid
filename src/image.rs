//! Установка системы: из архива образа эмулятора Android (`x86_64-30…zip`) достаём только то, что нужно движку, — библиотеки
//! Java, ресурсы, шрифты, таблицы ICU и часовых поясов. Архив качает и сверяет хозяин; внутри: диск → super-раздел → ext4 → APEX.
use crate::zip::Zip;
use std::{fs::File, io::{Read, Seek, SeekFrom, Write}, path::Path};

type E<T> = Result<T, String>;
fn bad(s: &str) -> String { format!("образ: {s}") }
fn le(b: &[u8], o: usize, n: usize) -> E<u64> { let mut r = 0; for (i, x) in b.get(o..o + n).ok_or_else(|| bad("оборван"))?.iter().enumerate() { r |= (*x as u64) << (i * 8) } Ok(r) }

// ---- super-раздел ----
/// Где начинается super-раздел на диске образа.
const SUPER: u64 = 4096 * 512;
/// Куски раздела: (откуда на диске, сколько байт).
fn extents_of(head: &[u8], name: &str) -> E<Vec<(u64, u64)>> {
    let s = SUPER as usize; if le(head, s + 4096, 4)? != 0x616c4467 { return Err(bad("нет super-раздела")) }
    let h = s + 12288; if le(head, h, 4)? != 0x414C5030 { return Err(bad("нет таблицы разделов")) }
    let t = h + le(head, h + 8, 4)? as usize; let d = |i: usize| -> E<(usize, usize, usize)> { let o = h + 80 + i * 12; Ok((le(head, o, 4)? as usize, le(head, o + 4, 4)? as usize, le(head, o + 8, 4)? as usize)) };
    let ((p, n, sz), (x, _, xs)) = (d(0)?, d(1)?);
    for i in 0..n {
        let o = t + p + i * sz; let e = head.get(o..o + 52).ok_or_else(|| bad("оборван"))?; if e[..36].split(|c| *c == 0).next() != Some(name.as_bytes()) { continue }
        return (le(e, 40, 4)?..le(e, 40, 4)? + le(e, 44, 4)?).map(|k| { let o = t + x + k as usize * xs; if le(head, o + 8, 4)? != 0 { return Err(bad("раздел не линейный")) } Ok((SUPER + le(head, o + 12, 8)? * 512, le(head, o, 8)? * 512)) }).collect();
    }
    Err(bad("нет раздела system"))
}
/// Распаковать из архива один раздел диска, не раскладывая на компьютере все три гигабайта.
fn partition(zip: &Zip, name: &str, to: &mut File, progress: &mut dyn FnMut(u64, u64)) -> E<()> {
    use miniz_oxide::inflate::{core::{decompress, inflate_flags::*, DecompressorOxide}, TINFLStatus};
    let e = zip.find("x86_64/system.img").ok_or_else(|| bad("в архиве нет system.img"))?; if e.method != 8 { return Err(bad("system.img не сжат")) }
    let src = zip.raw(&e).ok_or_else(|| bad("оборван"))?;
    const HEAD: usize = SUPER as usize + (1 << 20); const WIN: usize = 1 << 20;
    let (mut z, mut w, mut at, mut pos, mut out) = (Box::<DecompressorOxide>::default(), vec![0u8; WIN], 0, 0usize, 0u64);
    let mut head: Vec<u8> = vec![]; let mut parts: Option<Vec<(u64, u64, u64)>> = None; let mut end = u64::MAX;
    let mut put = |parts: &[(u64, u64, u64)], b: &[u8], at: u64| -> E<()> {
        for &(from, len, dst) in parts {
            let (a, z) = (from.max(at), (from + len).min(at + b.len() as u64)); if a >= z { continue }
            to.seek(SeekFrom::Start(dst + a - from)).and_then(|_| to.write_all(&b[(a - at) as usize..(z - at) as usize])).map_err(|e| e.to_string())?;
        }
        Ok(())
    };
    loop {
        let (st, used, made) = decompress(&mut z, &src[at..], &mut w, pos, 0); at += used; let b = &w[pos..pos + made];
        match &parts {
            Some(p) => put(p, b, out)?,
            None => { head.extend_from_slice(b); if head.len() >= HEAD { let mut d = 0; let p: Vec<_> = extents_of(&head, name)?.into_iter().map(|(f, l)| { d += l; (f, l, d - l) }).collect(); end = p.iter().map(|x| x.0 + x.1).max().unwrap_or(0); put(&p, &head, 0)?; head = vec![]; parts = Some(p) } }
        }
        out += made as u64; pos = (pos + made) % WIN; progress(at as u64, src.len() as u64);
        match st { TINFLStatus::Done => break, _ if out >= end => break, TINFLStatus::HasMoreOutput => {} _ => return Err(bad("архив повреждён")) }
    }
    if parts.is_none() || out < end { return Err(bad("оборван")) } Ok(())
}

// ---- ext4, только чтение ----
enum Src { File(File), Mem(Vec<u8>) }
struct Ext4 { s: Src, block: u64, per_group: u64, inode: u64, desc: u64, first: u64 }
#[derive(PartialEq)] enum What { Dir, File, Other }
impl Ext4 {
    fn at(&mut self, o: u64, n: usize) -> E<Vec<u8>> {
        match &mut self.s {
            Src::Mem(b) => b.get(o as usize..).and_then(|b| b.get(..n)).map(<[u8]>::to_vec).ok_or_else(|| bad("оборван")),
            Src::File(f) => { let mut b = vec![0; n]; f.seek(SeekFrom::Start(o)).and_then(|_| f.read_exact(&mut b)).map_err(|e| e.to_string())?; Ok(b) }
        }
    }
    fn open(s: Src) -> E<Ext4> {
        let mut x = Ext4 { s, block: 0, per_group: 0, inode: 0, desc: 0, first: 0 }; let b = x.at(1024, 1024)?; if le(&b, 56, 2)? != 0xef53 { return Err(bad("не ext4")) }
        x.block = 1024 << le(&b, 24, 4)?.min(6); x.per_group = le(&b, 40, 4)?.max(1); x.inode = le(&b, 88, 2)?; x.desc = if le(&b, 96, 4)? & 0x80 != 0 { le(&b, 254, 2)? } else { 32 }; x.first = le(&b, 20, 4)?; Ok(x)
    }
    fn node(&mut self, i: u64) -> E<Vec<u8>> {
        let (g, k) = ((i.max(1) - 1) / self.per_group, (i.max(1) - 1) % self.per_group); let d = self.at((self.first + 1) * self.block + g * self.desc, self.desc as usize)?;
        let t = le(&d, 8, 4)? | if self.desc >= 64 { le(&d, 40, 4)? << 32 } else { 0 }; self.at(t * self.block + k * self.inode, self.inode as usize)
    }
    fn what(n: &[u8]) -> What { match n[1] >> 4 { 4 => What::Dir, 8 => What::File, _ => What::Other } }
    /// (номер блока файла, сколько, блок диска, пустые)
    fn extents(&mut self, b: &[u8], out: &mut Vec<(u64, u64, u64, bool)>, depth: u32) -> E<()> {
        if le(b, 0, 2)? != 0xf30a || depth > 5 { return Err(bad("файл устроен иначе")) }
        for i in 0..le(b, 2, 2)? as usize {
            let o = 12 + i * 12;
            if le(b, 6, 2)? == 0 { let n = le(b, o + 4, 2)?; out.push((le(b, o, 4)?, if n > 32768 { n - 32768 } else { n }, le(b, o + 6, 2)? << 32 | le(b, o + 8, 4)?, n > 32768)) }
            else { let c = self.at((le(b, o + 8, 2)? << 32 | le(b, o + 4, 4)?) * self.block, self.block as usize)?; self.extents(&c, out, depth + 1)? }
        }
        Ok(())
    }
    fn data(&mut self, n: &[u8]) -> E<Vec<u8>> {
        let size = (le(n, 4, 4)? | le(n, 108, 4)? << 32) as usize; let fl = le(n, 32, 4)?; if size > 1 << 30 { return Err(bad("слишком большой файл")) }
        if fl & 0x1000_0000 != 0 { return n.get(40..40 + size).map(<[u8]>::to_vec).ok_or_else(|| bad("оборван")) }
        let mut l = vec![];
        if fl & 0x80000 != 0 { self.extents(&n[40..100].to_vec(), &mut l, 0)? } else {
            // старое устройство: 12 блоков прямо, дальше — через таблицы
            let per = self.block / 4; let mut k = 0; let mut tab = |x: &mut Ext4, b: u64| -> E<Vec<u64>> { if b == 0 { return Ok(vec![0; per as usize]) } let d = x.at(b * x.block, x.block as usize)?; (0..per as usize).map(|i| le(&d, i * 4, 4)).collect() };
            let mut all: Vec<u64> = (0..12).map(|i| le(n, 40 + i * 4, 4)).collect::<E<_>>()?; let need = (size as u64).div_ceil(self.block);
            if need > 12 { let b = le(n, 88, 4)?; all.extend(tab(self, b)?) } if need > 12 + per { let b = le(n, 92, 4)?; for q in tab(self, b)? { if all.len() as u64 >= need { break } all.extend(tab(self, q)?) } } if need > all.len() as u64 { return Err(bad("слишком большой файл")) }
            for b in all { if b != 0 { l.push((k, 1, b, false)) } k += 1 }
        }
        let mut r = vec![0; size];
        for (at, n, b, empty) in l { let o = (at * self.block) as usize; if empty || o >= size { continue } let k = ((n * self.block) as usize).min(size - o); let d = self.at(b * self.block, k)?; r[o..o + k].copy_from_slice(&d) }
        Ok(r)
    }
    fn list(&mut self, n: &[u8]) -> E<Vec<(String, u64)>> {
        let d = self.data(n)?; let (mut o, mut r) = (0, vec![]);
        while o + 8 <= d.len() { let (i, l, k) = (le(&d, o, 4)?, le(&d, o + 4, 2)? as usize, d[o + 6] as usize); if l < 8 { break } if i != 0 { let s = String::from_utf8_lossy(d.get(o + 8..o + 8 + k).ok_or_else(|| bad("оборван"))?).into_owned(); if s != "." && s != ".." { r.push((s, i)) } } o += l }
        Ok(r)
    }
    fn find(&mut self, p: &str) -> E<Vec<u8>> { let mut n = self.node(2)?; for x in p.split('/').filter(|x| !x.is_empty()) { let i = self.list(&n)?.into_iter().find(|e| e.0 == x).ok_or_else(|| bad(&format!("нет {p}")))?.1; n = self.node(i)? } Ok(n) }
    /// Сложить папку или файл; `want` решает по пути внутри образа.
    fn save(&mut self, n: &[u8], p: &str, to: &Path, want: &dyn Fn(&str) -> bool) -> E<()> {
        match Self::what(n) {
            What::Dir => for (k, i) in self.list(n)? { if k.contains(['/', '\\', ':', '\0']) { return Err(bad("странное имя файла")) } let c = self.node(i)?; self.save(&c, &format!("{p}/{k}"), &to.join(&k), want)? },
            What::File if want(p) => { let d = self.data(n)?; if let Some(x) = to.parent() { std::fs::create_dir_all(x).map_err(|e| e.to_string())? } std::fs::write(to, d).map_err(|e| format!("{}: {e}", to.display()))? }
            _ => {}
        }
        Ok(())
    }
}

/// Библиотеки Java системы, которые нужны приложениям.
const JARS: &[&str] = &["framework", "ext", "telephony-common", "voip-common", "ims-common", "framework-atb-backward-compatibility", "org.apache.http.legacy", "android.test.base", "android.test.mock", "android.test.runner"];
fn in_system(p: &str) -> bool {
    match p.strip_prefix("/system/").unwrap_or("") {
        "build.prop" | "framework/framework-res.apk" => true,
        x if x.starts_with("framework/") => x[10..].strip_suffix(".jar").is_some_and(|n| JARS.contains(&n)),
        // китайский с засечками — 24 МБ, которые никто не увидит; без него берётся шрифт без засечек
        x => x.starts_with("fonts/") && !x.contains("NotoSerifCJK") || x.starts_with("etc/") || x.starts_with("usr/"),
    }
}
/// Из APEX — библиотеки Java и таблицы; программы и библиотеки x86 движку не нужны.
fn in_apex(p: &str) -> bool { p.starts_with("/etc/") || p.strip_prefix("/javalib/").is_some_and(|n| !n.contains('/') && n.ends_with(".jar")) }

/// Разложить систему в `root`. `progress` — от 0 до 100.
pub fn unpack(zip: &str, root: &str, progress: &mut dyn FnMut(u32)) -> E<()> {
    let z = Zip::open(zip)?; let root = Path::new(root); std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
    let tmp = root.join("system.tmp"); let r = (|| {
        let mut f = File::options().read(true).write(true).create(true).truncate(true).open(&tmp).map_err(|e| e.to_string())?;
        partition(&z, "system", &mut f, &mut |a, b| progress((a * 80 / b.max(1)) as u32))?;
        let mut x = Ext4::open(Src::File(f))?;
        for d in ["framework", "fonts", "etc", "usr", "build.prop"] { let p = format!("/system/{d}"); let n = x.find(&p)?; x.save(&n, &p, &root.join("system").join(d), &in_system)? }
        progress(90); let n = x.find("/system/apex")?; let all = x.list(&n)?;
        for (name, i) in &all {
            let Some(id) = name.strip_suffix(".apex") else { continue }; let id = id.strip_suffix(".debug").unwrap_or(id); if id.contains(['/', '\\', ':']) { return Err(bad("странное имя файла")) }
            let n = x.node(*i)?; let b = x.data(&n)?; let a = Zip::of(b, name)?; let Some(e) = a.find("apex_payload.img") else { continue };
            let mut p = Ext4::open(Src::Mem(a.read(&e)?))?; let n = p.node(2)?; p.save(&n, "", &root.join("apex").join(id), &in_apex)?;
        }
        for (p, what) in [("system/framework/framework.jar", "framework"), ("system/framework/framework-res.apk", "ресурсов"), ("system/etc/fonts.xml", "шрифтов"), ("apex/com.android.art/javalib/core-oj.jar", "Java"), ("apex/com.android.i18n/etc/icu/icudt66l.dat", "ICU"), ("apex/com.android.conscrypt/javalib/conscrypt.jar", "TLS")] { if !root.join(p).is_file() { return Err(bad(&format!("нет {what}"))) } }
        Ok(())
    })();
    let _ = std::fs::remove_file(&tmp); if r.is_ok() { progress(100) } r
}
