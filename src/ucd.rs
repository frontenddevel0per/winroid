//! Свойства символов Юникода из файла данных ICU — та же версия, что видит Android.
use std::sync::OnceLock;

/// Таблица ICU «символ → 16 бит» (UTrie2).
#[derive(Clone, Copy)]
struct Trie { t: &'static [u16], index: usize, high: u32, len: usize }
impl Trie {
    fn new(b: &'static [u8]) -> Trie {
        let g = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
        assert_eq!(&b[..4], b"2irT");
        let (index, data) = (g(6) as usize, (g(8) as usize) << 2);
        let t = unsafe { std::slice::from_raw_parts(b[16..].as_ptr() as *const u16, index + data) };
        Trie { t, index, high: (g(14) as u32) << 11, len: index + data }
    }
    #[inline]
    fn get(&self, c: u32) -> u16 {
        let t = self.t;
        let i = if c < 0xd800 || (c > 0xdbff && c <= 0xffff) { t[(c >> 5) as usize] as usize }
            else if c <= 0xffff { t[(c >> 5) as usize + 0x140] as usize }
            else if c >= self.high || c > 0x10ffff { return t[self.len - 4]; }
            else { t[t[0x820 + (c >> 11) as usize] as usize + (c >> 5 & 63) as usize] as usize };
        let _ = self.index;
        t[(i << 2) + (c & 31) as usize]
    }
}

pub struct Ucd { props: Trie, more: Trie, vec: &'static [u32], cols: usize, ext: &'static [u16], bidi: Trie, case: Trie }

static DATA: OnceLock<&'static [u8]> = OnceLock::new();
/// Файл из архива данных ICU.
pub fn icu_file(name: &str) -> Option<&'static [u8]> {
    let b = *DATA.get_or_init(|| {
        let p = crate::posix::host("/apex/com.android.i18n/etc/icu/icudt66l.dat");
        std::fs::File::open(p).and_then(|f| crate::os::map_file(&f)).unwrap_or(&[])
    });
    let u = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap()) as usize;
    if b.len() < 200 { return None; }
    let h = u16::from_le_bytes([b[0], b[1]]) as usize;
    let n = u(h);
    let want = format!("icudt66l/{name}\0");
    let at = |i: usize| (h + u(h + 4 + i * 8), h + u(h + 8 + i * 8));
    let (mut lo, mut hi) = (0, n);
    while lo < hi {
        let m = (lo + hi) / 2;
        let (s, d) = at(m);
        let k = &b[s..(s + want.len()).min(b.len())];
        match k.cmp(want.as_bytes()) { std::cmp::Ordering::Less => lo = m + 1, std::cmp::Ordering::Greater => hi = m, _ => return Some(&b[d..]) }
    }
    None
}

pub fn get() -> &'static Ucd {
    static U: OnceLock<Ucd> = OnceLock::new();
    U.get_or_init(|| {
        let body = |n: &str| { let b = icu_file(n).unwrap_or_else(|| panic!("нет данных ICU: {n}")); &b[u16::from_le_bytes([b[0], b[1]]) as usize..] };
        let p = body("uprops.icu");
        let ix = |b: &'static [u8], i: usize| u32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap()) as usize;
        let (a, v, e) = (ix(p, 3), ix(p, 4), ix(p, 6));
        let bd = body("ubidi.icu");
        let cs = body("ucase.icu");
        Ucd {
            props: Trie::new(&p[64..]), more: Trie::new(&p[a * 4..]), cols: ix(p, 5),
            vec: unsafe { std::slice::from_raw_parts(p[v * 4..].as_ptr() as *const u32, e - v) },
            ext: unsafe { std::slice::from_raw_parts(p[e * 4..].as_ptr() as *const u16, (ix(p, 7) - e) * 2) },
            bidi: Trie::new(&bd[ix(bd, 0) * 4..]), case: Trie::new(&cs[ix(cs, 0) * 4..]),
        }
    })
}

// категории ICU
pub const LU: u32 = 1; pub const LL: u32 = 2; pub const LT: u32 = 3; pub const LM: u32 = 4; pub const LO: u32 = 5;
pub const MN: u32 = 6; pub const ME: u32 = 7; pub const MC: u32 = 8; pub const ND: u32 = 9; pub const NL: u32 = 10; pub const NO: u32 = 11;
pub const ZS: u32 = 12; pub const ZL: u32 = 13; pub const ZP: u32 = 14; pub const CC: u32 = 15; pub const CF: u32 = 16; pub const PC: u32 = 22;
// двоичные свойства (бит второго столбца)
pub const WHITE: u32 = 0; pub const HEX: u32 = 6; pub const ALPHA: u32 = 8; pub const IDEO: u32 = 9; pub const GR_EXT: u32 = 13; pub const ID_START: u32 = 24; pub const ID_CONT: u32 = 25; pub const DEF_IGN: u32 = 19;

impl Ucd {
    pub fn category(&self, c: u32) -> u32 { (self.props.get(c) & 31) as u32 }
    fn vector(&self, c: u32, col: usize) -> u32 { self.vec[self.more.get(c) as usize + col.min(self.cols - 1)] }
    pub fn binary(&self, c: u32, bit: u32) -> bool { self.vector(c, 1) >> bit & 1 != 0 }
    pub fn block(&self, c: u32) -> u32 { (self.vector(c, 0) & 0x1ff00) >> 8 }
    pub fn age(&self, c: u32) -> u32 { self.vector(c, 0) >> 24 }
    pub fn script(&self, c: u32) -> u32 {
        let w = self.vector(c, 0) & 0x00f0_00ff;
        let n = (w & 0x30_0000) >> 12 | w & 255;
        if w < 0x40_0000 { n } else if w < 0x80_0000 { 0 } else if w < 0xc0_0000 { 1 } else { self.ext[n as usize] as u32 }
    }
    pub fn bidi_class(&self, c: u32) -> u32 { (self.bidi.get(c) & 31) as u32 }
    pub fn mirrored(&self, c: u32) -> bool { self.bidi.get(c) >> 12 & 1 != 0 }
    /// 1 — строчная, 2 — прописная, 3 — заглавная форма (свойства Lowercase/Uppercase).
    pub fn case_type(&self, c: u32) -> u32 { (self.case.get(c) & 3) as u32 }
    fn delta(&self, c: u32) -> Option<i32> { let v = self.case.get(c); if v & 8 != 0 { None } else { Some((v as i16 >> 7) as i32) } }

    /// (тип и значение) числа: None — не число, Some(-2) — дробь или слишком большое.
    pub fn numeric(&self, c: u32) -> Option<i32> {
        let n = (self.props.get(c) >> 6) as i32;
        Some(match n {
            0 => return None,
            1..=10 => n - 1,
            11..=20 => n - 11,
            21..=0xaf => n - 21,
            0xb0..=0x1df => -2,
            0x1e0..=0x2ff => { let (m, e) = ((n >> 5) - 14, (n & 31) + 2); let v = m as i64 * 10i64.checked_pow(e as u32).unwrap_or(i64::MAX / 100); if v > i32::MAX as i64 { i32::MIN } else { v as i32 } }
            0x300..=0x323 => { let v = ((n >> 2) - 0xbf) * [60, 3600, 216000, 12960000][(n & 3) as usize]; v }
            _ => -2,
        })
    }
    pub fn digit(&self, c: u32) -> i32 { let n = (self.props.get(c) >> 6) as i32; if (1..=10).contains(&n) { n - 1 } else { -1 } }
    pub fn defined(&self, c: u32) -> bool { self.category(c) != 0 }

    pub fn upper(&self, c: u32) -> u32 {
        if c < 128 { return if (97..123).contains(&c) { c - 32 } else { c }; }
        match self.delta(c) { Some(d) => if self.case_type(c) == 1 { (c as i32 + d) as u32 } else { c }, None => simple(c, 0) }
    }
    pub fn lower(&self, c: u32) -> u32 {
        if c < 128 { return if (65..91).contains(&c) { c + 32 } else { c }; }
        match self.delta(c) { Some(d) => if self.case_type(c) >= 2 { (c as i32 + d) as u32 } else { c }, None => simple(c, 1) }
    }
    pub fn title(&self, c: u32) -> u32 {
        match c { 0x1c4..=0x1c6 => 0x1c5, 0x1c7..=0x1c9 => 0x1c8, 0x1ca..=0x1cc => 0x1cb, 0x1f1..=0x1f3 => 0x1f2, 0x10d0..=0x10fa | 0x10fd..=0x10ff => c, _ => self.upper(c) }
    }
    /// Приведение для сравнения без учёта регистра.
    pub fn fold(&self, c: u32) -> u32 {
        if c < 128 { return if (65..91).contains(&c) { c + 32 } else { c }; }
        match c { 0x130 | 0x131 => c, 0x13a0..=0x13f5 => c, 0xab70..=0xabbf => c - 0xab70 + 0x13a0, _ => self.lower(self.upper(c)) }
    }
}
/// Простое преобразование регистра для символов-исключений таблицы ICU.
fn simple(c: u32, low: usize) -> u32 {
    let Some(ch) = char::from_u32(c) else { return c };
    if low == 1 {
        if c == 0x130 { return 0x69; }
        let mut i = ch.to_lowercase();
        return if i.len() == 1 { i.next().unwrap() as u32 } else { c };
    }
    match c { 0x1f80..=0x1f87 | 0x1f90..=0x1f97 | 0x1fa0..=0x1fa7 => return c + 8, 0x1fb3 | 0x1fc3 | 0x1ff3 => return c + 9, _ => {} }
    let mut i = ch.to_uppercase();
    if i.len() == 1 { i.next().unwrap() as u32 } else { c }
}

/// Коды письменностей ICU.
pub const SCRIPTS: &[(&str, u32)] = &[
    ("common", 0), ("zyyy", 0), ("inherited", 1), ("zinh", 1), ("arabic", 2), ("arab", 2), ("armenian", 3), ("armn", 3), ("bengali", 4), ("beng", 4), ("bopomofo", 5), ("cherokee", 6), ("coptic", 7), ("cyrillic", 8), ("cyrl", 8), ("deseret", 9),
    ("devanagari", 10), ("deva", 10), ("ethiopic", 11), ("ethi", 11), ("georgian", 12), ("geor", 12), ("gothic", 13), ("greek", 14), ("grek", 14), ("gujarati", 15), ("gujr", 15), ("gurmukhi", 16), ("guru", 16), ("han", 17), ("hani", 17), ("hangul", 18), ("hang", 18),
    ("hebrew", 19), ("hebr", 19), ("hiragana", 20), ("hira", 20), ("kannada", 21), ("knda", 21), ("katakana", 22), ("kana", 22), ("khmer", 23), ("khmr", 23), ("lao", 24), ("laoo", 24), ("latin", 25), ("latn", 25), ("malayalam", 26), ("mlym", 26), ("mongolian", 27), ("mong", 27),
    ("myanmar", 28), ("mymr", 28), ("ogham", 29), ("olditalic", 30), ("oriya", 31), ("orya", 31), ("runic", 32), ("sinhala", 33), ("sinh", 33), ("syriac", 34), ("syrc", 34), ("tamil", 35), ("taml", 35), ("telugu", 36), ("telu", 36), ("thaana", 37), ("thaa", 37), ("thai", 38), ("tibetan", 39), ("tibt", 39),
];
pub fn script_code(iso: &str) -> Option<u32> { let s = iso.to_ascii_lowercase(); SCRIPTS.iter().find(|x| x.0 == s).map(|x| x.1) }
/// Блоки, названия которых встречаются в регулярных выражениях.
pub const BLOCKS: &[(&str, u32, u32)] = &[
    ("basiclatin", 0, 0x7f), ("ascii", 0, 0x7f), ("latin1supplement", 0x80, 0xff), ("latinextendeda", 0x100, 0x17f), ("latinextendedb", 0x180, 0x24f), ("ipaextensions", 0x250, 0x2af), ("spacingmodifierletters", 0x2b0, 0x2ff),
    ("combiningdiacriticalmarks", 0x300, 0x36f), ("greek", 0x370, 0x3ff), ("greekandcoptic", 0x370, 0x3ff), ("cyrillic", 0x400, 0x4ff), ("cyrillicsupplement", 0x500, 0x52f), ("cyrillicsupplementary", 0x500, 0x52f), ("armenian", 0x530, 0x58f), ("hebrew", 0x590, 0x5ff), ("arabic", 0x600, 0x6ff), ("syriac", 0x700, 0x74f), ("arabicsupplement", 0x750, 0x77f), ("thaana", 0x780, 0x7bf),
    ("devanagari", 0x900, 0x97f), ("bengali", 0x980, 0x9ff), ("thai", 0xe00, 0xe7f), ("lao", 0xe80, 0xeff), ("tibetan", 0xf00, 0xfff), ("georgian", 0x10a0, 0x10ff), ("hanguljamo", 0x1100, 0x11ff), ("latinextendedadditional", 0x1e00, 0x1eff), ("greekextended", 0x1f00, 0x1fff),
    ("generalpunctuation", 0x2000, 0x206f), ("superscriptsandsubscripts", 0x2070, 0x209f), ("currencysymbols", 0x20a0, 0x20cf), ("combiningdiacriticalmarksforsymbols", 0x20d0, 0x20ff), ("combiningmarksforsymbols", 0x20d0, 0x20ff), ("letterlikesymbols", 0x2100, 0x214f), ("numberforms", 0x2150, 0x218f), ("arrows", 0x2190, 0x21ff), ("mathematicaloperators", 0x2200, 0x22ff), ("miscellaneoustechnical", 0x2300, 0x23ff),
    ("boxdrawing", 0x2500, 0x257f), ("blockelements", 0x2580, 0x259f), ("geometricshapes", 0x25a0, 0x25ff), ("miscellaneoussymbols", 0x2600, 0x26ff), ("dingbats", 0x2700, 0x27bf), ("cjksymbolsandpunctuation", 0x3000, 0x303f), ("hiragana", 0x3040, 0x309f), ("katakana", 0x30a0, 0x30ff), ("bopomofo", 0x3100, 0x312f), ("cjkunifiedideographsextensiona", 0x3400, 0x4dbf), ("cjkunifiedideographs", 0x4e00, 0x9fff), ("hangulsyllables", 0xac00, 0xd7af),
    ("privateusearea", 0xe000, 0xf8ff), ("cjkcompatibilityideographs", 0xf900, 0xfaff), ("alphabeticpresentationforms", 0xfb00, 0xfb4f), ("arabicpresentationformsa", 0xfb50, 0xfdff), ("variationselectors", 0xfe00, 0xfe0f), ("arabicpresentationformsb", 0xfe70, 0xfeff), ("halfwidthandfullwidthforms", 0xff00, 0xffef), ("specials", 0xfff0, 0xffff),
    ("highsurrogates", 0xd800, 0xdb7f), ("lowsurrogates", 0xdc00, 0xdfff), ("emoticons", 0x1f600, 0x1f64f), ("miscellaneoussymbolsandpictographs", 0x1f300, 0x1f5ff), ("transportandmapsymbols", 0x1f680, 0x1f6ff),
];
