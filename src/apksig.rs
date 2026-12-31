//! Подпись APK (схемы v2 и v3): тот ли это файл, который подписал издатель. На телефоне это делает Android при установке;
//! у нас установки нет, поэтому проверяем сами — перед каждым запуском и до того, как разобран хоть один файл из архива.
//! Устройство: <https://source.android.com/docs/security/features/apksigning/v2>, …/v3.
use boring_sys as b;

type E<T> = Result<T, String>;
fn bad(s: &str) -> String { format!("подпись APK: {s}") }
struct In<'a>(&'a [u8]);
impl<'a> In<'a> {
    fn take(&mut self, n: usize) -> E<&'a [u8]> { let r = self.0.get(..n).ok_or_else(|| bad("оборвана"))?; self.0 = &self.0[n..]; Ok(r) }
    fn u32(&mut self) -> E<u32> { Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap())) }
    /// Кусок с длиной впереди.
    fn part(&mut self) -> E<In<'a>> { let n = self.u32()? as usize; Ok(In(self.take(n)?)) }
    fn all(mut self) -> E<Vec<In<'a>>> { let mut r = vec![]; while !self.0.is_empty() { r.push(self.part()?) } Ok(r) }
}
fn u32_at(b: &[u8], o: usize) -> E<u32> { Ok(u32::from_le_bytes(b.get(o..o + 4).ok_or_else(|| bad("оборвана"))?.try_into().unwrap())) }
fn u64_at(b: &[u8], o: usize) -> E<u64> { Ok(u64::from_le_bytes(b.get(o..o + 8).ok_or_else(|| bad("оборвана"))?.try_into().unwrap())) }

#[derive(Clone, Copy, PartialEq)] enum Hash { S256, S512 }
fn hash(h: Hash, parts: &[&[u8]]) -> Vec<u8> {
    unsafe {
        match h {
            Hash::S256 => { let mut c = std::mem::zeroed(); let mut o = vec![0; 32]; b::SHA256_Init(&mut c); for p in parts { b::SHA256_Update(&mut c, p.as_ptr() as _, p.len()); } b::SHA256_Final(o.as_mut_ptr(), &mut c); o }
            Hash::S512 => { let mut c = std::mem::zeroed(); let mut o = vec![0; 64]; b::SHA512_Init(&mut c); for p in parts { b::SHA512_Update(&mut c, p.as_ptr() as _, p.len()); } b::SHA512_Final(o.as_mut_ptr(), &mut c); o }
        }
    }
}
/// Известные виды подписи: (отпечаток, RSA-PSS). Прочие (0x0421 — для fs-verity) идут рядом с обычными, их пропускаем.
fn kind(id: u32) -> Option<(Hash, bool)> { Some(match id { 0x0101 => (Hash::S256, true), 0x0102 => (Hash::S512, true), 0x0103 | 0x0201 => (Hash::S256, false), 0x0104 | 0x0202 => (Hash::S512, false), _ => return None }) }
/// `key` — открытый ключ в виде SubjectPublicKeyInfo.
fn signed(id: u32, key: &[u8], data: &[u8], sig: &[u8]) -> bool {
    let Some((h, pss)) = kind(id) else { return false };
    unsafe {
        let mut p = key.as_ptr(); let k = b::d2i_PUBKEY(std::ptr::null_mut(), &mut p, key.len() as _); if k.is_null() { return false }
        let ec = id >= 0x0200; let fits = b::EVP_PKEY_id(k) == if ec { b::EVP_PKEY_EC } else { b::EVP_PKEY_RSA } as i32;
        let c = b::EVP_MD_CTX_new(); let mut x = std::ptr::null_mut(); let md = if h == Hash::S256 { b::EVP_sha256() } else { b::EVP_sha512() };
        let ok = fits && b::EVP_DigestVerifyInit(c, &mut x, md, std::ptr::null_mut(), k) == 1 && (!pss || b::EVP_PKEY_CTX_set_rsa_padding(x, b::RSA_PKCS1_PSS_PADDING as _) == 1 && b::EVP_PKEY_CTX_set_rsa_pss_saltlen(x, if h == Hash::S256 { 32 } else { 64 }) == 1)
            && b::EVP_DigestVerify(c, sig.as_ptr(), sig.len(), data.as_ptr(), data.len()) == 1;
        b::EVP_MD_CTX_free(c); b::EVP_PKEY_free(k); b::ERR_clear_error(); ok
    }
}
/// Ключ внутри сертификата — для сверки с тем, которым проверяли.
fn key_of(cert: &[u8]) -> Option<Vec<u8>> {
    unsafe {
        let mut p = cert.as_ptr(); let x = b::d2i_X509(std::ptr::null_mut(), &mut p, cert.len() as _); if x.is_null() { b::ERR_clear_error(); return None }
        let k = b::X509_get_pubkey(x); b::X509_free(x); if k.is_null() { return None } let n = b::i2d_PUBKEY(k, std::ptr::null_mut()); let mut o = vec![0; n.max(0) as usize]; let mut q = o.as_mut_ptr(); if n > 0 { b::i2d_PUBKEY(k, &mut q); } b::EVP_PKEY_free(k); (n > 0).then_some(o)
    }
}
/// Отпечаток содержимого: куски по мегабайту, у каждого свой, потом общий. Куски считаем на всех ядрах.
fn content(h: Hash, parts: [&[u8]; 3]) -> Vec<u8> {
    let chunks: Vec<&[u8]> = parts.iter().flat_map(|p| p.chunks(1 << 20)).collect(); let n = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8); let per = chunks.len().div_ceil(n).max(1);
    let all: Vec<Vec<u8>> = std::thread::scope(|s| chunks.chunks(per).map(|c| s.spawn(move || c.iter().flat_map(|x| hash(h, &[&[0xa5], &(x.len() as u32).to_le_bytes(), x])).collect::<Vec<u8>>())).collect::<Vec<_>>().into_iter().map(|t| t.join().unwrap()).collect());
    let mut v: Vec<&[u8]> = vec![&[0x5a]]; let k = (chunks.len() as u32).to_le_bytes(); v.push(&k); v.extend(all.iter().map(|x| &x[..])); hash(h, &v)
}

/// Проверить APK. `cert` — SHA-256 сертификата, которым он обязан быть подписан (hex).
pub fn check(apk: &[u8], cert: &str) -> E<()> {
    // конец архива ищем так же, как `zip.rs`: проверяем ровно то, что потом прочтём
    let from = apk.len().saturating_sub(65557); let end = apk.len().checked_sub(21).and_then(|e| (from..e).rev().find(|&i| apk[i..].starts_with(b"PK\x05\x06"))).ok_or_else(|| bad("не архив"))?;
    let cd = u32_at(apk, end + 16)? as usize; if cd.checked_add(u32_at(apk, end + 12)? as usize) != Some(end) || cd < 32 || &apk[cd - 16..cd] != b"APK Sig Block 42" { return Err(bad("нет")) }
    let size = u64_at(apk, cd - 24)? as usize; let start = cd.checked_sub(size).and_then(|x| x.checked_sub(8)).ok_or_else(|| bad("оборвана"))?; if u64_at(apk, start)? as usize != size { return Err(bad("оборвана")) }
    let (mut v2, mut v3) = (None, None); let mut p = In(&apk[start + 8..cd - 24]);
    while !p.0.is_empty() {
        let n = u64_at(p.0, 0)? as usize; p.take(8)?; let mut x = In(p.take(n)?); let to = match x.u32()? { 0x7109871a => &mut v2, 0xf05368c0 => &mut v3, 0x1b93ad61 => return Err(bad("v3.1 не поддержана")), _ => continue };
        if to.replace(x.0).is_some() { return Err(bad("блок повторяется")) }
    }
    let third = v3.is_some(); let mut signers = In(v3.or(v2).ok_or_else(|| bad("нет"))?).part()?.all()?; if signers.len() != 1 { return Err(bad("подписантов не один")) }
    let mut s = signers.remove(0); let data = s.part()?.0; if third { s.take(8)?; } let sigs = s.part()?.all()?; let key = s.part()?.0;
    let mut ids = vec![]; let mut good = 0;
    for mut x in sigs { let id = x.u32()?; ids.push(id); if kind(id).is_none() { continue } if !signed(id, key, data, x.part()?.0) { return Err(bad("не сходится")) } good += 1 }
    if good == 0 { return Err(bad("неизвестный вид")) }
    // подпись верна — теперь подписанному можно верить
    let mut d = In(data); let digests = d.part()?.all()?; let certs = d.part()?.all()?; if third { d.take(8)?; } let attrs = d.part()?.all()?;
    let first = certs.first().ok_or_else(|| bad("нет сертификата"))?.0; let have: String = hash(Hash::S256, &[first]).iter().map(|b| format!("{b:02x}")).collect();
    if !have.eq_ignore_ascii_case(cert) { return Err(bad("подписан не тем, кем должен")) } if key_of(first).as_deref() != Some(key) { return Err(bad("чужой ключ")) }
    // v2 помнит, что рядом была v3: без неё файл подменили на старый способ
    if !third { for mut a in attrs { if a.u32()? == 0xbeeff00d { return Err(bad("v3 удалена")) } } }
    let mut tail = apk[end..].to_vec(); tail[16..20].copy_from_slice(&(start as u32).to_le_bytes());
    let (mut seen, mut done) = (vec![], vec![]);
    for mut x in digests { let id = x.u32()?; seen.push(id); let Some((h, _)) = kind(id) else { continue }; let want = x.part()?.0; let have = match done.iter().find(|y: &&(Hash, Vec<u8>)| y.0 == h) { Some(y) => y.1.clone(), None => { let c = content(h, [&apk[..start], &apk[cd..end], &tail]); done.push((h, c.clone())); c } }; if want != have { return Err(bad("файл изменён")) } }
    if seen != ids || done.is_empty() { return Err(bad("списки не совпадают")) } Ok(())
}
