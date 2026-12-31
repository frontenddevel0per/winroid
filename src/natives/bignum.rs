//! Длинная арифметика для java.math.BigInteger.
use super::*;
use num_bigint::{BigInt, BigUint, Sign};
use num_integer::Integer;
use num_traits::{One, Signed, ToPrimitive, Zero};

fn n(p: i64) -> &'static mut BigInt { unsafe { &mut *(p as *mut BigInt) } }
extern "C" fn free(p: usize) { unsafe { drop(Box::from_raw(p as *mut BigInt)) } }
fn math(t: &mut Thread, m: &str) -> Exc { t.throw("Ljava/lang/ArithmeticException;", m) }

fn random_below(limit: &BigUint) -> BigUint {
    let bytes = limit.bits().div_ceil(8) as usize;
    let mut b = vec![0u8; bytes];
    loop {
        crate::posix::random(&mut b);
        let extra = bytes as u64 * 8 - limit.bits();
        if let Some(x) = b.last_mut() { *x = (*x as u32 & (0xffu32 >> extra)) as u8; }
        let v = BigUint::from_bytes_le(&b);
        if &v < limit { return v; }
    }
}
fn small_primes() -> &'static [u32] {
    static P: OnceLock<Vec<u32>> = OnceLock::new();
    P.get_or_init(|| (2..4000u32).filter(|n| (2..*n).take_while(|d| d * d <= *n).all(|d| n % d != 0)).collect())
}
pub fn is_prime(v: &BigUint, rounds: usize) -> bool {
    let two = BigUint::from(2u8);
    if v < &two { return false; }
    for &p in small_primes() { let r = (v % p).to_u32().unwrap(); if r == 0 { return v == &BigUint::from(p); } }
    let m = v - 1u8;
    let s = m.trailing_zeros().unwrap();
    let d = &m >> s;
    'next: for i in 0..rounds {
        let a = if i == 0 { two.clone() } else { random_below(&(v - 3u8)) + 2u8 };
        let mut x = a.modpow(&d, v);
        if x.is_one() || x == m { continue; }
        for _ in 1..s { x = &x * &x % v; if x == m { continue 'next; } }
        return false;
    }
    true
}
fn rounds(bits: u64) -> usize { if bits < 100 { 40 } else if bits < 256 { 27 } else if bits < 512 { 15 } else if bits < 1024 { 8 } else { 5 } }
pub fn gen_prime(bits: u64, safe: bool) -> BigUint {
    loop {
        let mut v = random_below(&(BigUint::one() << bits));
        // старшие два бита стоят, чтобы произведение двух простых имело полную длину
        v.set_bit(bits - 1, true);
        if bits > 2 { v.set_bit(bits - 2, true); }
        if bits > 2 { v.set_bit(0, true); }
        if is_prime(&v, rounds(bits)) && (!safe || is_prime(&(&v >> 1u8), rounds(bits))) { return v; }
    }
}

pub static TABLE: &[(&str, Native)] = &[
    ("Ljava/math/NativeBN;->BN_new()J", |_, _| Ok(Box::into_raw(Box::new(BigInt::zero())) as u64)),
    ("Ljava/math/NativeBN;->BN_free(J)V", |_, a| { free(a.j(0) as usize); Ok(0) }),
    ("Ljava/math/NativeBN;->getNativeFinalizer()J", |_, _| Ok(free as usize as u64)),
    ("Ljava/math/NativeBN;->BN_cmp(JJ)I", |_, a| Ok(n(a.j(0)).cmp(&n(a.j(2))) as i64 as u64)),
    ("Ljava/math/NativeBN;->BN_copy(JJ)V", |_, a| { *n(a.j(0)) = n(a.j(2)).clone(); Ok(0) }),
    ("Ljava/math/NativeBN;->putLongInt(JJ)V", |_, a| { *n(a.j(0)) = a.j(2).into(); Ok(0) }),
    ("Ljava/math/NativeBN;->putULongInt(JJZ)V", |_, a| { let v = BigInt::from(a.j(2) as u64); *n(a.j(0)) = if a.b(4) { -v } else { v }; Ok(0) }),
    ("Ljava/math/NativeBN;->BN_dec2bn(JLjava/lang/String;)I", |t, a| { let s = text(a.r(2)); match s.parse::<BigInt>() { Ok(v) => { *n(a.j(0)) = v; Ok(s.len() as u64) } Err(_) => Err(math(t, "BN_dec2bn")) } }),
    ("Ljava/math/NativeBN;->BN_hex2bn(JLjava/lang/String;)I", |t, a| { let s = text(a.r(2)); match BigInt::parse_bytes(s.as_bytes(), 16) { Some(v) => { *n(a.j(0)) = v; Ok(s.len() as u64) } None => Err(math(t, "BN_hex2bn")) } }),
    ("Ljava/math/NativeBN;->BN_bin2bn([BIZJ)V", |_, a| { let v = BigInt::from_bytes_be(Sign::Plus, &array::<u8>(a.r(0))[..a.u(1)]); *n(a.j(3)) = if a.b(2) { -v } else { v }; Ok(0) }),
    ("Ljava/math/NativeBN;->twosComp2bn([BIJ)V", |_, a| { *n(a.j(2)) = BigInt::from_signed_bytes_be(&array::<u8>(a.r(0))[..a.u(1)]); Ok(0) }),
    ("Ljava/math/NativeBN;->litEndInts2bn([IIZJ)V", |_, a| { let v = BigInt::from_slice(Sign::Plus, &array::<u32>(a.r(0))[..a.u(1)]); *n(a.j(3)) = if a.b(2) { -v } else { v }; Ok(0) }),
    ("Ljava/math/NativeBN;->longInt(J)J", |_, a| { let v = n(a.j(0)); let m = v.magnitude().iter_u64_digits().next().unwrap_or(0); Ok(if v.is_negative() { m.wrapping_neg() } else { m }) }),
    ("Ljava/math/NativeBN;->BN_bn2dec(J)Ljava/lang/String;", |t, a| Ok(t.string(&n(a.j(0)).to_string())? as u64)),
    // OpenSSL печатает целое число байт заглавными
    ("Ljava/math/NativeBN;->BN_bn2hex(J)Ljava/lang/String;", |t, a| { let v = n(a.j(0)); let mut s = v.magnitude().to_str_radix(16).to_uppercase(); if s.len() % 2 == 1 { s.insert(0, '0'); } if v.is_negative() { s.insert(0, '-'); } Ok(t.string(&s)? as u64) }),
    ("Ljava/math/NativeBN;->BN_bn2bin(J)[B", |t, a| { let v = n(a.j(0)); let b = if v.is_zero() { vec![] } else { v.magnitude().to_bytes_be() }; Ok(t.new_bytes(&b)? as u64) }),
    ("Ljava/math/NativeBN;->bn2litEndInts(J)[I", |t, a| {
        let v = n(a.j(0)).magnitude().to_u32_digits();
        let o = t.array_of("I", v.len())?;
        array_mut::<u32>(o).copy_from_slice(&v);
        Ok(o as u64)
    }),
    ("Ljava/math/NativeBN;->sign(J)I", |_, a| Ok(match n(a.j(0)).sign() { Sign::Minus => -1i64, Sign::NoSign => 0, Sign::Plus => 1 } as u64)),
    ("Ljava/math/NativeBN;->BN_set_negative(JI)V", |_, a| { let v = n(a.j(0)); let m = v.abs(); *v = if a.i(2) != 0 { -m } else { m }; Ok(0) }),
    ("Ljava/math/NativeBN;->bitLength(J)I", |_, a| { let v = n(a.j(0)); let b = v.magnitude().bits(); Ok(if v.is_negative() && v.magnitude().trailing_zeros() == Some(b - 1) { b - 1 } else { b }) }),
    ("Ljava/math/NativeBN;->BN_is_bit_set(JI)Z", |_, a| Ok(n(a.j(0)).magnitude().bit(a.i(2) as u64) as u64)),
    ("Ljava/math/NativeBN;->BN_shift(JJI)V", |_, a| { let (v, s) = (n(a.j(2)), a.i(4)); let m = v.magnitude(); let m = if s >= 0 { m << s as u32 } else { m >> (-s) as u32 }; *n(a.j(0)) = BigInt::from_biguint(if v.is_negative() { Sign::Minus } else { Sign::Plus }, m); Ok(0) }),
    ("Ljava/math/NativeBN;->BN_add_word(JI)V", |_, a| { *n(a.j(0)) += a.r(2); Ok(0) }),
    ("Ljava/math/NativeBN;->BN_mul_word(JI)V", |_, a| { *n(a.j(0)) *= a.r(2); Ok(0) }),
    ("Ljava/math/NativeBN;->BN_mod_word(JI)I", |t, a| { if a.r(2) == 0 { return Err(math(t, "BigInteger division by zero")); } Ok((n(a.j(0)).magnitude() % a.r(2)).to_u32().unwrap() as u64) }),
    ("Ljava/math/NativeBN;->BN_add(JJJ)V", |_, a| { *n(a.j(0)) = &*n(a.j(2)) + &*n(a.j(4)); Ok(0) }),
    ("Ljava/math/NativeBN;->BN_sub(JJJ)V", |_, a| { *n(a.j(0)) = &*n(a.j(2)) - &*n(a.j(4)); Ok(0) }),
    ("Ljava/math/NativeBN;->BN_mul(JJJ)V", |_, a| { *n(a.j(0)) = &*n(a.j(2)) * &*n(a.j(4)); Ok(0) }),
    ("Ljava/math/NativeBN;->BN_gcd(JJJ)V", |_, a| { *n(a.j(0)) = n(a.j(2)).gcd(n(a.j(4))); Ok(0) }),
    ("Ljava/math/NativeBN;->BN_exp(JJJ)V", |t, a| { let Some(e) = n(a.j(4)).to_u32() else { return Err(math(t, "exponent")) }; *n(a.j(0)) = n(a.j(2)).pow(e); Ok(0) }),
    ("Ljava/math/NativeBN;->BN_div(JJJJ)V", |t, a| {
        let (x, y) = (n(a.j(4)).clone(), n(a.j(6)).clone());
        if y.is_zero() { return Err(math(t, "BigInteger division by zero")); }
        let (q, r) = num_integer::Integer::div_rem(&x, &y);
        if a.j(0) != 0 { *n(a.j(0)) = q; }
        if a.j(2) != 0 { *n(a.j(2)) = r; }
        Ok(0)
    }),
    ("Ljava/math/NativeBN;->BN_nnmod(JJJ)V", |t, a| { let m = n(a.j(4)).abs(); if m.is_zero() { return Err(math(t, "BigInteger division by zero")); } *n(a.j(0)) = n(a.j(2)).mod_floor(&m); Ok(0) }),
    ("Ljava/math/NativeBN;->BN_mod_exp(JJJJ)V", |t, a| { let m = n(a.j(6)).abs(); if m.is_zero() { return Err(math(t, "BigInteger division by zero")); } *n(a.j(0)) = n(a.j(2)).modpow(&n(a.j(4)).abs(), &m); Ok(0) }),
    ("Ljava/math/NativeBN;->BN_mod_inverse(JJJ)V", |t, a| { match n(a.j(2)).modinv(&n(a.j(4)).abs()) { Some(v) => { *n(a.j(0)) = v; Ok(0) } None => Err(math(t, "BigInteger not invertible")) } }),
    ("Ljava/math/NativeBN;->BN_primality_test(JIZ)Z", |t, a| { let v = n(a.j(0)); let k = if a.i(2) > 0 { a.u(2) } else { rounds(v.bits()) }; Ok(t.safe(|| !v.is_negative() && is_prime(v.magnitude(), k)) as u64) }),
    ("Ljava/math/NativeBN;->BN_generate_prime_ex(JIZJJ)V", |t, a| { let (bits, safe) = (a.i(2) as u64, a.b(3)); if bits < 2 { return Err(math(t, "bits too small")); } let v = t.safe(|| gen_prime(bits, safe)); *n(a.j(0)) = v.into(); Ok(0) }),
];
