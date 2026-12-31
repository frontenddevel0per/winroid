//! `dexstub <выход.jar> <jar>…` — заготовки классов (только подписи, без кода) из DEX: чтобы javac видел скрытые API Android.
//! Нужны для сборки support/; сами в движок и сборку не попадают.
use winroid::{annot::{self, Value}, dex::{Cur, Dex}};
use std::{collections::{BTreeMap, HashMap}, fs::File, io::{Read, Write}};

fn s(b: &[u8]) -> String { String::from_utf8_lossy(b).into_owned() }
#[derive(Default)]
struct Pool { b: Vec<u8>, n: u16, utf: HashMap<String, u16>, cls: HashMap<String, u16> }
impl Pool {
    fn utf(&mut self, x: &str) -> u16 {
        if let Some(&i) = self.utf.get(x) { return i; }
        self.n += 1; self.b.push(1); self.b.extend((x.len() as u16).to_be_bytes()); self.b.extend(x.as_bytes());
        self.utf.insert(x.into(), self.n); self.n
    }
    fn class(&mut self, x: &str) -> u16 {
        if let Some(&i) = self.cls.get(x) { return i; }
        let u = self.utf(x); self.n += 1; self.b.push(7); self.b.extend(u.to_be_bytes()); self.cls.insert(x.into(), self.n); self.n
    }
    fn int(&mut self, v: i32) -> u16 { self.n += 1; self.b.push(3); self.b.extend(v.to_be_bytes()); self.n }
    fn long(&mut self, v: i64) -> u16 { self.n += 2; self.b.push(5); self.b.extend(v.to_be_bytes()); self.n - 1 }
    fn string(&mut self, x: &str) -> u16 { let u = self.utf(x); self.n += 1; self.b.push(8); self.b.extend(u.to_be_bytes()); self.n }
}
fn sign(p: &mut Pool, o: &mut Vec<u8>, g: &str) { let (a, b) = (p.utf("Signature"), p.utf(g)); o.extend(a.to_be_bytes()); o.extend(2u32.to_be_bytes()); o.extend(b.to_be_bytes()); }
fn cut(d: &str) -> String { d[1..d.len() - 1].to_string() }
/// Подпись с дженериками из системной аннотации по адресу набора аннотаций.
fn generic(d: &Dex, set: u32) -> Option<String> {
    let b = d.bytes();
    let u = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    if set == 0 { return None; }
    for i in 0..u(set as usize) as usize {
        let a = annot::annotation(&mut Cur { b, at: u(set as usize + 4 + i * 4) as usize + 1 }).ok()?;
        if d.type_name(a.ty).unwrap() != b"Ldalvik/annotation/Signature;" { continue; }
        if let Value::Array(v) = &a.elems[0].1.1 { return Some(v.iter().map(|x| if let Value::String(i) = x.1 { s(d.string(i).unwrap().0) } else { String::new() }).collect()); }
    }
    None
}
/// Объявленные исключения метода.
fn throws(d: &Dex, set: u32) -> Vec<String> {
    let b = d.bytes();
    let u = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    if set == 0 { return vec![]; }
    for i in 0..u(set as usize) as usize {
        let Ok(a) = annot::annotation(&mut Cur { b, at: u(set as usize + 4 + i * 4) as usize + 1 }) else { continue };
        if d.type_name(a.ty).unwrap() != b"Ldalvik/annotation/Throws;" { continue; }
        if let Value::Array(v) = &a.elems[0].1.1 { return v.iter().filter_map(|x| if let Value::Type(i) = x.1 { Some(cut(&s(d.type_name(i).unwrap()))) } else { None }).collect(); }
    }
    vec![]
}
/// Наборы аннотаций класса: общий, полей, методов.
fn sets(d: &Dex, at: u32) -> (u32, HashMap<u32, u32>, HashMap<u32, u32>) {
    if at == 0 { return Default::default(); }
    let (b, at) = (d.bytes(), at as usize);
    let u = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    let (f, m) = (u(at + 4) as usize, u(at + 8) as usize);
    let part = |from: usize, n: usize| (0..n).map(|i| (u(at + 16 + (from + i) * 8), u(at + 20 + (from + i) * 8))).collect();
    (u(at), part(0, f), part(f, m))
}
struct C { gen: Option<String>, access: u32, sup: String, ifs: Vec<String>, fields: Vec<(String, String, u32, Option<Const>, Option<String>)>, methods: Vec<(String, String, u32, Option<String>, Vec<String>)> }
enum Const { Int(i32), Long(i64), Str(String) }

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut all: BTreeMap<String, C> = BTreeMap::new();
    for j in &a[2..] {
        let mut z = zip::ZipArchive::new(File::open(j).unwrap()).unwrap();
        let names: Vec<String> = z.file_names().filter(|n| n.ends_with(".dex")).map(String::from).collect();
        for n in names {
            let mut b = vec![];
            z.by_name(&n).unwrap().read_to_end(&mut b).unwrap();
            let d = Dex::new(&b).unwrap();
            let ty = |i: u32| s(d.type_name(i).unwrap());
            for i in 0..d.class_count() {
                let c = d.class(i).unwrap();
                let cd = d.class_data(&c).unwrap();
                let values: Vec<Value> = if c.static_values_off == 0 { vec![] } else { let mut p = Cur { b: d.bytes(), at: c.static_values_off as usize }; let n = p.uleb().unwrap(); (0..n).map(|_| annot::value(&mut p).unwrap()).collect() };
                let (cs, fs, ms) = sets(&d, c.annotations_off);
                let mut o = C { gen: generic(&d, cs), access: c.access, sup: if c.superclass == u32::MAX { String::new() } else { cut(&ty(c.superclass)) }, ifs: d.type_list(c.interfaces_off).unwrap().iter().map(|&x| cut(&ty(x as u32))).collect(), fields: vec![], methods: vec![] };
                for (k, f) in cd.static_fields.iter().chain(&cd.instance_fields).enumerate() {
                    let m = d.field(f.id).unwrap();
                    let kind = ty(m.kind as u32);
                    let v = if k < cd.static_fields.len() && f.access & 0x10 != 0 { values.get(k).and_then(|v| match (kind.as_str(), v) {
                        ("Z", Value::Bool(x)) => Some(Const::Int(*x as i32)),
                        ("I" | "S" | "B" | "C", Value::Int(x)) => Some(Const::Int(*x as i32)),
                        ("J", Value::Int(x)) => Some(Const::Long(*x)),
                        ("Ljava/lang/String;", Value::String(x)) => Some(Const::Str(s(d.string(*x).unwrap().0))),
                        _ => None }) } else { None };
                    o.fields.push((s(d.string(m.name).unwrap().0), kind, f.access & 0xffff, v, fs.get(&f.id).and_then(|&x| generic(&d, x))));
                }
                for m in cd.direct.iter().chain(&cd.virtuals) {
                    if m.access & 0x1000 != 0 { continue; }
                    let id = d.method(m.id).unwrap();
                    let (_, r, p) = d.proto(id.kind as u32).unwrap();
                    let name = s(d.string(id.name).unwrap().0);
                    if name == "<clinit>" { continue; }
                    o.methods.push((name, format!("({}){}", p.iter().map(|&x| ty(x as u32)).collect::<String>(), ty(r)), m.access & 0xffff, ms.get(&m.id).and_then(|&x| generic(&d, x)), ms.get(&m.id).map_or(vec![], |&x| throws(&d, x))));
                }
                all.entry(cut(&ty(c.class))).or_insert(o);
            }
        }
    }
    let mut inner: HashMap<String, Vec<String>> = HashMap::new();
    for n in all.keys() { if let Some(i) = n.rfind('$') { if !n[i + 1..].starts_with(|c: char| c.is_ascii_digit()) && all.contains_key(&n[..i]) { inner.entry(n[..i].into()).or_default().push(n.clone()); inner.entry(n.clone()).or_default().push(n.clone()); } } }
    let mut z = zip::ZipWriter::new(File::create(&a[1]).unwrap());
    for (n, c) in &all {
        let mut p = Pool::default();
        let mut o: Vec<u8> = vec![];
        let w = |o: &mut Vec<u8>, v: u16| o.extend(v.to_be_bytes());
        w(&mut o, ((c.access & 0x7611) | if c.access & 0x200 == 0 { 0x20 } else { 0 }) as u16);
        let (me, sup) = (p.class(n), if c.sup.is_empty() { 0 } else { p.class(&c.sup) });
        w(&mut o, me); w(&mut o, sup); w(&mut o, c.ifs.len() as u16);
        for i in &c.ifs { let i = p.class(i); w(&mut o, i); }
        w(&mut o, c.fields.len() as u16);
        for (name, ty, acc, v, g) in &c.fields {
            w(&mut o, *acc as u16); let (x, y) = (p.utf(name), p.utf(ty)); w(&mut o, x); w(&mut o, y);
            w(&mut o, v.is_some() as u16 + g.is_some() as u16);
            if let Some(g) = g { sign(&mut p, &mut o, g); }
            match v { None => {} Some(v) => { let u = p.utf("ConstantValue"); w(&mut o, u); o.extend(2u32.to_be_bytes()); let i = match v { Const::Int(x) => p.int(*x), Const::Long(x) => p.long(*x), Const::Str(x) => p.string(x) }; w(&mut o, i); } }
        }
        w(&mut o, c.methods.len() as u16);
        for (name, sig, acc, g, th) in &c.methods {
            // без кода: javac считает метод нативным, у интерфейсов default остаётся default
            let native = acc & 0x400 == 0 && c.access & 0x200 == 0;
            w(&mut o, (*acc & 0xfeff | if native { 0x100 } else { 0 }) as u16); let (x, y) = (p.utf(name), p.utf(sig)); w(&mut o, x); w(&mut o, y); w(&mut o, g.is_some() as u16 + !th.is_empty() as u16); if let Some(g) = g { sign(&mut p, &mut o, g); }
            if !th.is_empty() { let u = p.utf("Exceptions"); w(&mut o, u); o.extend((2 + 2 * th.len() as u32).to_be_bytes()); w(&mut o, th.len() as u16); for x in th { let i = p.class(x); w(&mut o, i); } }
        }
        w(&mut o, inner.contains_key(n) as u16 + c.gen.is_some() as u16);
        if let Some(g) = &c.gen { sign(&mut p, &mut o, g); }
        match inner.get(n) {
            None => {}
            Some(l) => {
                let u = p.utf("InnerClasses"); w(&mut o, u); o.extend((2 + 8 * l.len() as u32).to_be_bytes()); w(&mut o, l.len() as u16);
                for x in l {
                    let i = x.rfind('$').unwrap();
                    let ic = &all[x];
                    let stat = !ic.fields.iter().any(|f| f.0.starts_with("this$"));
                    let v = [p.class(x), p.class(&x[..i]), p.utf(&x[i + 1..]), ((ic.access & 0x7611) | 1 | if stat { 8 } else { 0 }) as u16];
                    for q in v { w(&mut o, q); }
                }
            }
        }
        z.start_file(format!("{n}.class"), zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored)).unwrap();
        z.write_all(&[0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 52]).unwrap();
        z.write_all(&(p.n + 1).to_be_bytes()).unwrap(); z.write_all(&p.b).unwrap(); z.write_all(&o).unwrap();
    }
    z.finish().unwrap();
    println!("{} классов", all.len());
}
