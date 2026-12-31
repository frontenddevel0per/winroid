use winroid::{check::walk, dex::{Bad, Dex}, insn::width};

/// Java-часть самого движка — DEX, который всегда под рукой.
fn helper() -> Vec<u8> { std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/support/support.dex")).unwrap() }

#[test]
fn walks_our_helper() {
    let b = helper();
    let t = walk(&b).unwrap();
    assert!(t.classes > 0 && t.methods > t.classes && t.insns > t.methods);
    let d = Dex::new(&b).unwrap();
    let names: Vec<_> = (0..d.class_count()).map(|i| String::from_utf8_lossy(d.type_name(d.class(i).unwrap().class).unwrap()).into_owned()).collect();
    assert!(names.iter().any(|n| n == "Ldroid/App;"), "{names:?}");
}

#[test]
fn rejects_other_files() {
    assert_eq!(Dex::new(b"").err(), Some(Bad("не DEX")));
    let mut b = helper();
    b[4..7].copy_from_slice(b"099");
    assert_eq!(Dex::new(&b).err(), Some(Bad("неизвестная версия DEX")));
}

#[test]
fn damaged_file_never_panics() {
    let b = helper();
    for n in (0..b.len()).step_by(97) { let _ = walk(&b[..n]); }
    let mut x = 0x2545_f491u32; // детерминированный шум
    let mut rnd = || { x ^= x << 13; x ^= x >> 17; x ^= x << 5; x };
    for _ in 0..3000 {
        let mut c = b.clone();
        for _ in 0..1 + rnd() % 4 { let at = rnd() as usize % c.len(); c[at] = rnd() as u8; }
        let _ = walk(&c);
    }
}

#[test]
fn widths_of_payloads() {
    assert_eq!(width(&[0x0100, 2, 0, 0, 0, 0, 0, 0], 0), Some(8)); // packed-switch на 2
    assert_eq!(width(&[0x0200, 1, 0, 0, 0, 0], 0), Some(6)); // sparse-switch на 1
    assert_eq!(width(&[0x0300, 1, 3, 0, 0, 0], 0), Some(6)); // 3 байта
    assert_eq!(width(&[0x0018, 0, 0], 0), None); // const-wide обрезан
    assert_eq!(width(&[0x003e], 0), None); // нет такого опкода
}
