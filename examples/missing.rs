//! `missing <корень системы> <apk>…` — нативные методы системы без реализации, до которых приложение может дойти: цепочка вызовов от
//! метода, на который ссылается сам APK (приближённо: переопределения не учитываются, глубина до 6).
use winroid::{dex::Dex, insn, natives, vm};
use std::{collections::{HashMap, HashSet, VecDeque}, fs::File, io::Read};
fn s(b: &[u8]) -> String { String::from_utf8_lossy(b).into_owned() }
fn dexes(p: &str) -> Vec<Vec<u8>> { let mut z = zip::ZipArchive::new(File::open(p).unwrap()).unwrap(); let n: Vec<String> = z.file_names().filter(|n| n.starts_with("classes") && n.ends_with(".dex")).map(String::from).collect(); n.iter().map(|n| { let mut b = vec![]; z.by_name(n).unwrap().read_to_end(&mut b).unwrap(); b }).collect() }
fn me(d: &Dex, i: u32) -> String { let m = d.method(i).unwrap(); let (_, r, p) = d.proto(m.kind as u32).unwrap(); format!("{}->{}({}){}", s(d.type_name(m.class as u32).unwrap()), s(d.string(m.name).unwrap().0), p.iter().map(|&x| s(d.type_name(x as u32).unwrap())).collect::<String>(), s(d.type_name(r).unwrap())) }
fn main() {
    let a: Vec<String> = std::env::args().collect(); let mut callers: HashMap<String, HashSet<String>> = HashMap::new(); let mut native = vec![]; let mut twins = HashSet::new();
    let mut boot = vec![include_bytes!("../support/support.dex").to_vec()]; for j in vm::boot_jars() { let p = format!("{}{j}", a[1]); if std::path::Path::new(&p).is_file() { boot.extend(dexes(&p)) } }
    for b in &boot {
        let d = Dex::new(b).unwrap();
        for i in 0..d.class_count() { let c = d.class(i).unwrap(); let name = s(d.type_name(c.class).unwrap()); let Ok(cd) = d.class_data(&c) else { continue };
            for m in cd.direct.iter().chain(&cd.virtuals) {
                let f = me(&d, m.id); if let Some(t) = name.strip_prefix("Ldroid/") { twins.insert(format!("L{t}->{}", f.split_once("->").unwrap().1.split('(').next().unwrap())); }
                if m.access & 0x100 != 0 { native.push(f); continue } if m.code_off == 0 { continue } let k = d.code(m.code_off).unwrap(); let v = &k.insns[..]; let mut at = 0;
                while at < v.len() { let w = insn::width(v, at).unwrap(); let op = v[at] & 255; if matches!(op, 0x6e..=0x72 | 0x74..=0x78) { callers.entry(me(&d, v[at + 1] as u32)).or_default().insert(f.clone()); } at += w; }
            } }
    }
    let mut used: HashSet<String> = HashSet::new(); for p in &a[2..] { for b in dexes(p) { let d = Dex::new(&b).unwrap(); for i in 0..d.method_count() { let m = me(&d, i); if m.starts_with("Landroid/") || m.starts_with("Ljava/") || m.starts_with("Ljavax/") { used.insert(m); } } } }
    let mut n = 0; native.sort();
    for f in &native {
        let short = f.split('(').next().unwrap(); if natives::find(f).is_some() || twins.contains(short) || f.contains("->registerNatives") || f.contains("->initIDs") || f.contains("->initNative") || f.starts_with("Landroid/media/") || (f.starts_with("Landroid/view/SurfaceControl;") || f.starts_with("Landroid/graphics/HardwareRenderer;")) && f.ends_with('V') { continue }
        let mut from: HashMap<String, String> = HashMap::new(); let mut q = VecDeque::from([(f.clone(), 0)]); let mut hit = None;
        while let Some((x, k)) = q.pop_front() { if used.contains(&x) { hit = Some(x); break } if k == 6 { continue } for c in callers.get(&x).into_iter().flatten() { if !from.contains_key(c) && c != f { from.insert(c.clone(), x.clone()); q.push_back((c.clone(), k + 1)); } } }
        if hit.is_none() && std::env::var("ALL").is_ok_and(|a| a.split(',').any(|p| f.starts_with(p))) { println!("- {f}") }
        if let Some(h) = hit { n += 1; println!("{f}\n      <- {h}") }
    }
    println!("всего {n} из {}", native.len());
}
