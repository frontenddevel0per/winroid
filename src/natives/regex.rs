//! java.util.regex → свой движок (`crate::regex`).
use super::*;
use crate::regex::{Matcher, Regex, TooDeep};
use std::sync::Arc;

struct M { r: Arc<Regex>, m: Matcher }
fn m(p: i64) -> &'static mut M { unsafe { &mut *(p as *mut M) } }
extern "C" fn free_pattern(p: usize) { unsafe { drop(Arc::from_raw(p as *const Regex)) } }
extern "C" fn free_matcher(p: usize) { unsafe { drop(Box::from_raw(p as *mut M)) } }

/// Итог попытки → массив границ групп.
fn done(t: &mut Thread, x: &M, r: Result<bool, TooDeep>, out: Ref) -> R<u64> {
    match r {
        Ok(true) => { let o = array_mut::<i32>(out); for (o, v) in o.iter_mut().zip(&x.m.groups) { *o = *v; } Ok(1) }
        Ok(false) => Ok(0),
        Err(TooDeep) => Err(t.throw("Ljava/lang/StackOverflowError;", "regex")),
    }
}

pub static TABLE: &[(&str, Native)] = &[
    ("Lcom/android/icu/util/regex/PatternNative;->compileImpl(Ljava/lang/String;I)J", |t, a| {
        if a.r(0) == 0 { return Err(t.npe("pattern == null")); }
        match Regex::new(&chars(a.r(0)), a.i(1)) {
            Ok(r) => Ok(Arc::into_raw(Arc::new(r)) as u64),
            Err(e) => { let d = t.string(e.msg)?; let o = new_with(t, "Ljava/util/regex/PatternSyntaxException;", "(Ljava/lang/String;Ljava/lang/String;I)V", &[d, a.r(0), e.at as u32])?; Err(t.throw_ref(o)) }
        }
    }),
    ("Lcom/android/icu/util/regex/PatternNative;->getMatchedGroupIndexImpl(JLjava/lang/String;)I", |_, a| { let r = unsafe { &*(a.j(0) as *const Regex) }; let n = text(a.r(2)); Ok(r.names.iter().find(|x| x.0 == n).map_or(-1i64, |x| x.1 as i64) as u64) }),
    ("Lcom/android/icu/util/regex/PatternNative;->getNativeFinalizer()J", |_, _| Ok(free_pattern as usize as u64)),
    ("Lcom/android/icu/util/regex/PatternNative;->openMatcherImpl(J)J", |_, a| {
        let r = unsafe { Arc::increment_strong_count(a.j(0) as *const Regex); Arc::from_raw(a.j(0) as *const Regex) };
        Ok(Box::into_raw(Box::new(M { r, m: Matcher::new(vec![]) })) as u64)
    }),
    ("Lcom/android/icu/util/regex/MatcherNative;->getNativeFinalizer()J", |_, _| Ok(free_matcher as usize as u64)),
    ("Lcom/android/icu/util/regex/MatcherNative;->setInputImpl(JLjava/lang/String;II)V", |_, a| { m(a.j(0)).m.reset(chars(a.r(2)), a.u(3), a.u(4)); Ok(0) }),
    ("Lcom/android/icu/util/regex/MatcherNative;->findImpl(JI[I)Z", |t, a| { let x = m(a.j(0)); let r = x.m.find_from(&x.r.clone(), a.u(2)); done(t, x, r, a.r(3)) }),
    ("Lcom/android/icu/util/regex/MatcherNative;->findNextImpl(J[I)Z", |t, a| { let x = m(a.j(0)); let r = x.m.find_next(&x.r.clone()); done(t, x, r, a.r(2)) }),
    ("Lcom/android/icu/util/regex/MatcherNative;->lookingAtImpl(J[I)Z", |t, a| { let x = m(a.j(0)); let r = x.m.looking_at(&x.r.clone()); done(t, x, r, a.r(2)) }),
    ("Lcom/android/icu/util/regex/MatcherNative;->matchesImpl(J[I)Z", |t, a| { let x = m(a.j(0)); let r = x.m.matches(&x.r.clone()); done(t, x, r, a.r(2)) }),
    ("Lcom/android/icu/util/regex/MatcherNative;->groupCountImpl(J)I", |_, a| Ok(m(a.j(0)).r.groups as u64)),
    ("Lcom/android/icu/util/regex/MatcherNative;->hitEndImpl(J)Z", |_, a| Ok(m(a.j(0)).m.hit_end as u64)),
    ("Lcom/android/icu/util/regex/MatcherNative;->requireEndImpl(J)Z", |_, a| Ok(m(a.j(0)).m.require_end as u64)),
    ("Lcom/android/icu/util/regex/MatcherNative;->useAnchoringBoundsImpl(JZ)V", |_, a| { m(a.j(0)).m.anchoring = a.b(2); Ok(0) }),
    ("Lcom/android/icu/util/regex/MatcherNative;->useTransparentBoundsImpl(JZ)V", |_, a| { m(a.j(0)).m.transparent = a.b(2); Ok(0) }),
];
