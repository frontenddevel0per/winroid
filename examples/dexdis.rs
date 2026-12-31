//! `dexdis <jar> L…; [имя метода]` — команды методов класса.
use winroid::{dex::Dex, insn};
use std::{fs::File, io::Read};

fn s(b: &[u8]) -> String { String::from_utf8_lossy(b).into_owned() }
const N: [&str; 256] = { let mut n = ["?"; 256]; let mut i = 0; let l = [
"nop","move","move/from16","move/16","move-wide","move-wide/from16","move-wide/16","move-object","move-object/from16","move-object/16","move-result","move-result-wide","move-result-object","move-exception","return-void","return","return-wide","return-object","const/4","const/16","const","const/high16","const-wide/16","const-wide/32","const-wide","const-wide/high16","const-string","const-string/jumbo","const-class","monitor-enter","monitor-exit","check-cast","instance-of","array-length","new-instance","new-array","filled-new-array","filled-new-array/range","fill-array-data","throw","goto","goto/16","goto/32","packed-switch","sparse-switch","cmpl-float","cmpg-float","cmpl-double","cmpg-double","cmp-long","if-eq","if-ne","if-lt","if-ge","if-gt","if-le","if-eqz","if-nez","if-ltz","if-gez","if-gtz","if-lez","?","?","?","?","?","?","aget","aget-wide","aget-object","aget-boolean","aget-byte","aget-char","aget-short","aput","aput-wide","aput-object","aput-boolean","aput-byte","aput-char","aput-short","iget","iget-wide","iget-object","iget-boolean","iget-byte","iget-char","iget-short","iput","iput-wide","iput-object","iput-boolean","iput-byte","iput-char","iput-short","sget","sget-wide","sget-object","sget-boolean","sget-byte","sget-char","sget-short","sput","sput-wide","sput-object","sput-boolean","sput-byte","sput-char","sput-short","invoke-virtual","invoke-super","invoke-direct","invoke-static","invoke-interface","?","invoke-virtual/range","invoke-super/range","invoke-direct/range","invoke-static/range","invoke-interface/range","?","?","neg-int","not-int","neg-long","not-long","neg-float","neg-double","int-to-long","int-to-float","int-to-double","long-to-int","long-to-float","long-to-double","float-to-int","float-to-long","float-to-double","double-to-int","double-to-long","double-to-float","int-to-byte","int-to-char","int-to-short","add-int","sub-int","mul-int","div-int","rem-int","and-int","or-int","xor-int","shl-int","shr-int","ushr-int","add-long","sub-long","mul-long","div-long","rem-long","and-long","or-long","xor-long","shl-long","shr-long","ushr-long","add-float","sub-float","mul-float","div-float","rem-float","add-double","sub-double","mul-double","div-double","rem-double","add-int/2","sub-int/2","mul-int/2","div-int/2","rem-int/2","and-int/2","or-int/2","xor-int/2","shl-int/2","shr-int/2","ushr-int/2","add-long/2","sub-long/2","mul-long/2","div-long/2","rem-long/2","and-long/2","or-long/2","xor-long/2","shl-long/2","shr-long/2","ushr-long/2","add-float/2","sub-float/2","mul-float/2","div-float/2","rem-float/2","add-double/2","sub-double/2","mul-double/2","div-double/2","rem-double/2","add-int/lit16","rsub-int","mul-int/lit16","div-int/lit16","rem-int/lit16","and-int/lit16","or-int/lit16","xor-int/lit16","add-int/lit8","rsub-int/lit8","mul-int/lit8","div-int/lit8","rem-int/lit8","and-int/lit8","or-int/lit8","xor-int/lit8","shl-int/lit8","shr-int/lit8","ushr-int/lit8"];
    while i < l.len() { n[i] = l[i]; i += 1; } n[250] = "invoke-polymorphic"; n[251] = "invoke-polymorphic/range"; n[252] = "invoke-custom"; n[253] = "invoke-custom/range"; n[254] = "const-method-handle"; n[255] = "const-method-type"; n };

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut z = zip::ZipArchive::new(File::open(&a[1]).unwrap()).unwrap();
    let names: Vec<String> = z.file_names().filter(|n| n.ends_with(".dex")).map(String::from).collect();
    for n in names {
        let mut b = vec![];
        z.by_name(&n).unwrap().read_to_end(&mut b).unwrap();
        let d = Dex::new(&b).unwrap();
        let ty = |i: u32| s(d.type_name(i).unwrap());
        let me = |i: u32| { let m = d.method(i).unwrap(); let (_, r, p) = d.proto(m.kind as u32).unwrap(); format!("{}->{}({}){}", ty(m.class as u32), s(d.string(m.name).unwrap().0), p.iter().map(|&x| ty(x as u32)).collect::<String>(), ty(r)) };
        let fi = |i: u32| { let m = d.field(i).unwrap(); format!("{}->{}:{}", ty(m.class as u32), s(d.string(m.name).unwrap().0), ty(m.kind as u32)) };
        for i in 0..d.class_count() {
            let c = d.class(i).unwrap();
            if ty(c.class) != a[2] { continue; }
            let cd = d.class_data(&c).unwrap();
            for m in cd.direct.iter().chain(&cd.virtuals) {
                let name = me(m.id);
                if let Some(f) = a.get(3) { if !name.split_once("->").unwrap().1.starts_with(f.as_str()) { continue; } }
                println!("{name} {:#x}", m.access);
                if m.code_off == 0 { continue; }
                let k = d.code(m.code_off).unwrap();
                println!("  .registers {} in {}", k.registers, k.ins);
                let v = &k.insns[..];
                let mut at = 0;
                while at < v.len() {
                    let w = insn::width(v, at).unwrap();
                    let x = v[at];
                    let op = (x & 255) as usize;
                    if op == 0 && w > 1 { println!("  {at:04x} данные {:x?}", &v[at..(at + w).min(at + 40)]); at += w; continue; }
                    let (aa, a4, b4) = (x >> 8, x >> 8 & 15, x >> 12);
                    let g = |i: usize| v[at + i];
                    let t = match op {
                        0x00 | 0x0e => String::new(),
                        0x01 | 0x04 | 0x07 | 0x21 | 0x7b..=0x8f | 0xb0..=0xcf => format!("v{a4}, v{b4}"),
                        0x02 | 0x05 | 0x08 => format!("v{aa}, v{}", g(1)),
                        0x0a..=0x11 | 0x1d | 0x1e | 0x27 => format!("v{aa}"),
                        0x12 => format!("v{a4}, {}", x as i16 >> 12),
                        0x13 | 0x16 => format!("v{aa}, {}", g(1) as i16), 0x15 | 0x19 => format!("v{aa}, {:#x}0000", g(1)),
                        0x14 | 0x17 => format!("v{aa}, {:#x}", g(1) as u32 | (g(2) as u32) << 16), 0x18 => format!("v{aa}, {:#x}", (0..4).fold(0u64, |s, i| s | (g(1 + i) as u64) << (16 * i))),
                        0x1a => format!("v{aa}, {:?}", s(d.string(g(1) as u32).unwrap().0)), 0x1b => format!("v{aa}, {:?}", s(d.string(g(1) as u32 | (g(2) as u32) << 16).unwrap().0)),
                        0x1c | 0x1f | 0x22 => format!("v{aa}, {}", ty(g(1) as u32)), 0x20 | 0x23 => format!("v{a4}, v{b4}, {}", ty(g(1) as u32)),
                        0x26 | 0x2b | 0x2c => format!("v{aa}, ->{:04x}", (at as i64 + (g(1) as u32 | (g(2) as u32) << 16) as i32 as i64)),
                        0x28 => format!("->{:04x}", at as i64 + (x as i16 >> 8) as i64), 0x29 => format!("->{:04x}", at as i64 + g(1) as i16 as i64),
                        0x2d..=0x31 | 0x44..=0x51 | 0x90..=0xaf => format!("v{aa}, v{}, v{}", g(1) & 255, g(1) >> 8),
                        0x32..=0x37 => format!("v{a4}, v{b4}, ->{:04x}", at as i64 + g(1) as i16 as i64), 0x38..=0x3d => format!("v{aa}, ->{:04x}", at as i64 + g(1) as i16 as i64),
                        0x52..=0x5f => format!("v{a4}, v{b4}, {}", fi(g(1) as u32)), 0x60..=0x6d => format!("v{aa}, {}", fi(g(1) as u32)),
                        0x6e..=0x72 | 0xfa => { let r = [g(2) & 15, g(2) >> 4 & 15, g(2) >> 8 & 15, g(2) >> 12, a4]; format!("{:?} {}", &r[..b4 as usize], me(g(1) as u32)) }
                        0x24 => { let r = [g(2) & 15, g(2) >> 4 & 15, g(2) >> 8 & 15, g(2) >> 12, a4]; format!("{:?} {}", &r[..b4 as usize], ty(g(1) as u32)) }
                        0x74..=0x78 | 0xfb => format!("{{v{}..{}}} {}", g(2), aa, me(g(1) as u32)), 0x25 => format!("{{v{}..{}}} {}", g(2), aa, ty(g(1) as u32)),
                        0xd0..=0xd7 => format!("v{a4}, v{b4}, {}", g(1) as i16), 0xd8..=0xe2 => format!("v{aa}, v{}, {}", g(1) & 255, g(1) as i16 >> 8),
                        _ => format!("{:x?}", &v[at..at + w]),
                    };
                    println!("  {at:04x} {} {t}", N[op]);
                    at += w;
                }
            }
        }
    }
}
