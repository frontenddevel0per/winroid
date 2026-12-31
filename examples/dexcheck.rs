//! `cargo run --release --example dexcheck -- <apk>…` — обойти все DEX в APK и напечатать итоги.
use std::{fs::File, io::Read, time::Instant};

fn main() {
    let mut failed = false;
    for path in std::env::args().skip(1) {
        let mut z = zip::ZipArchive::new(File::open(&path).expect("открыть")).expect("zip");
        let names: Vec<String> = z.file_names().filter(|n| n.starts_with("classes") && n.ends_with(".dex")).map(String::from).collect();
        for n in names {
            let mut b = vec![];
            z.by_name(&n).unwrap().read_to_end(&mut b).unwrap();
            let t = Instant::now();
            let r = winroid::check::walk(&b);
            failed |= r.is_err();
            println!("{n} {} МБ {:?} {r:?}", b.len() >> 20, t.elapsed());
        }
    }
    std::process::exit(failed as i32);
}
