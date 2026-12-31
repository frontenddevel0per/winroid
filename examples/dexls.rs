//! `dexls <jar> [L…; | native]` — поля и методы класса; `native` — все нативные методы.
use winroid::dex::Dex;
use std::{fs::File, io::Read};

fn s(b: &[u8]) -> String { String::from_utf8_lossy(b).into_owned() }

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut z = zip::ZipArchive::new(File::open(&a[1]).unwrap()).unwrap();
    let names: Vec<String> = z.file_names().filter(|n| n.ends_with(".dex")).map(String::from).collect();
    for n in names {
        let mut b = vec![];
        z.by_name(&n).unwrap().read_to_end(&mut b).unwrap();
        let d = Dex::new(&b).unwrap();
        for i in 0..d.class_count() {
            let c = d.class(i).unwrap();
            let name = s(d.type_name(c.class).unwrap());
            let native = a[2] == "native";
            if !native && name != a[2] { continue; }
            let cd = d.class_data(&c).unwrap();
            if !native {
                let sup = if c.superclass == u32::MAX { String::new() } else { s(d.type_name(c.superclass).unwrap()) };
                println!("{name} extends {sup} access {:#x}", c.access);
                for (k, l) in [("static", &cd.static_fields), ("field", &cd.instance_fields)] {
                    for f in l { let m = d.field(f.id).unwrap(); println!("  {k} {} {} {:#x}", s(d.type_name(m.kind as u32).unwrap()), s(d.string(m.name).unwrap().0), f.access); }
                }
            }
            for m in cd.direct.iter().chain(&cd.virtuals) {
                if native && m.access & 0x100 == 0 { continue; }
                let id = d.method(m.id).unwrap();
                let (_, r, p) = d.proto(id.kind as u32).unwrap();
                let p: String = p.iter().map(|&x| s(d.type_name(x as u32).unwrap())).collect();
                println!("{}{}({p}){} {:#x}", if native { format!("{name}->") } else { "  ".into() }, s(d.string(id.name).unwrap().0), s(d.type_name(r).unwrap()), m.access);
            }
        }
    }
}
