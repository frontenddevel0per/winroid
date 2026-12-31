//! Подпись настоящего APK — если он есть на этой машине: `WR_APK=файл WR_CERT=sha256 сертификата cargo test --test apksig`.
use winroid::apksig::check;

#[test]
fn real_apk() {
    let (Ok(f), Ok(cert)) = (std::env::var("WR_APK"), std::env::var("WR_CERT")) else { return };
    let mut b = std::fs::read(f).unwrap(); check(&b, &cert).unwrap();
    assert!(check(&b, &"0".repeat(64)).is_err(), "чужой сертификат");
    // изменённый байт в любом месте файла — уже другой файл
    for i in [100, b.len() / 3, b.len() / 2, b.len() - 30] { b[i] ^= 1; assert!(check(&b, &cert).is_err(), "изменён байт {i}"); b[i] ^= 1 }
    b.push(0); assert!(check(&b, &cert).is_err()); b.pop();
    for k in [0, 10, 22, 1000, b.len() / 2, b.len() - 1] { assert!(check(&b[..k], &cert).is_err()) }
}
