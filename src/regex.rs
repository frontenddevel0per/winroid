//! Регулярные выражения java.util.regex с правилами ICU (их видят приложения Android).
//! Разбор → программа → перебор с возвратом. Стек перебора свой, поэтому глубина не роняет процесс.
use crate::ucd::{self, *};

pub const UNIX_LINES: i32 = 1;
pub const ICASE: i32 = 2;
pub const COMMENTS: i32 = 4;
pub const MULTILINE: i32 = 8;
pub const LITERAL: i32 = 16;
pub const DOTALL: i32 = 32;

#[derive(Clone, Debug)]
pub enum Set {
    Range(u32, u32),
    Digit, Word, Space, HSpace, VSpace,
    Cat(u32), // маска категорий
    Bin(u32), Lower, Upper, Script(u32), Java(u8),
    Not(Box<Set>), And(Vec<Set>), Or(Vec<Set>),
    /// Без учёта регистра.
    Fold(Box<Set>),
    Never,
}
impl Set {
    fn has(&self, c: u32) -> bool {
        let u = ucd::get;
        match self {
            Set::Range(a, b) => *a <= c && c <= *b,
            Set::Digit => if c < 128 { (48..58).contains(&c) } else { u().category(c) == ND },
            Set::Word => word(c),
            Set::Space => if c < 128 { matches!(c, 9..=13 | 32) } else { u().binary(c, WHITE) },
            Set::HSpace => c == 9 || u().category(c) == ZS,
            Set::VSpace => matches!(c, 10..=13 | 0x85 | 0x2028 | 0x2029),
            Set::Cat(m) => m >> u().category(c) & 1 != 0,
            Set::Bin(b) => u().binary(c, *b),
            Set::Lower => u().case_type(c) == 1,
            Set::Upper => u().case_type(c) == 2,
            Set::Script(s) => u().script(c) == *s,
            Set::Java(k) => java_prop(*k, c),
            Set::Not(s) => !s.has(c),
            Set::And(v) => v.iter().all(|s| s.has(c)),
            Set::Or(v) => v.iter().any(|s| s.has(c)),
            Set::Fold(s) => { if s.has(c) { return true; } let u = u(); let f = u.fold(c); s.has(f) || s.has(u.upper(c)) || s.has(u.title(c)) || match f { 0x73 => s.has(0x17f), 0x6b => s.has(0x212a), 0xe5 => s.has(0x212b), 0x3c3 => s.has(0x3c2), _ => false } }
            Set::Never => false,
        }
    }
}
fn word(c: u32) -> bool {
    if c < 128 { return (c as u8).is_ascii_alphanumeric() || c == 95; }
    let u = ucd::get();
    let g = u.category(c);
    u.binary(c, ALPHA) || matches!(g, MN | ME | MC | ND | PC) || c == 0x200c || c == 0x200d
}
fn java_prop(k: u8, c: u32) -> bool {
    let u = ucd::get();
    let g = u.category(c);
    match k {
        0 => g == LL, 1 => g == LU, 2 => g == LT, 3 => g == ND, 4 => (1..=5).contains(&g), 5 => (1..=5).contains(&g) || g == ND,
        6 => crate::natives::icu::java_whitespace(c), 7 => matches!(g, ZS | ZL | ZP), 8 => u.mirrored(c), 9 => u.defined(c), 10 => c < 0x20 || (0x7f..0xa0).contains(&c),
        11 => u.binary(c, ID_START) || g == 25 || g == PC, 12 => u.binary(c, ID_CONT) || g == 25 || g == PC || ignorable(c),
        13 => u.binary(c, ID_START), 14 => u.binary(c, ID_CONT) || ignorable(c), 15 => ignorable(c), _ => u.binary(c, ALPHA),
    }
}
pub fn ignorable(c: u32) -> bool { c <= 8 || (0xe..=0x1b).contains(&c) || (0x7f..=0x9f).contains(&c) || ucd::get().category(c) == CF }

/// Набор символов с быстрым ответом для первых 256.
pub struct Class { low: [u64; 4], set: Set }
impl Class {
    fn new(set: Set) -> Class { let mut low = [0; 4]; for c in 0..256u32 { if set.has(c) { low[(c >> 6) as usize] |= 1 << (c & 63); } } Class { low, set } }
    #[inline]
    fn has(&self, c: u32) -> bool { if c < 256 { self.low[(c >> 6) as usize] >> (c & 63) & 1 != 0 } else { self.set.has(c) } }
}

enum Node {
    Empty,
    Lit(u32, bool),
    Set(usize),
    /// Любой символ: 0 — кроме концов строк, 1 — любой, 2 — кроме \n.
    Any(u8),
    Cat(Vec<Node>), Alt(Vec<Node>),
    Group(usize, Box<Node>),
    /// (что, мин, макс, 0 — жадно, 1 — лениво, 2 — без возврата)
    Rep(Box<Node>, u32, u32, u8),
    Assert(Op),
    Back(usize, bool),
    Atomic(Box<Node>),
    Ahead(Box<Node>, bool), Behind(Box<Node>, bool),
    LineBreak, Cluster,
}
#[derive(Clone, Copy, PartialEq, Debug)]
enum Op {
    Lit(u32), LitFold(u32), Set(usize), Any(u8), Cluster,
    /// Предпочесть первый путь.
    Split(usize, usize), Jump(usize),
    Save(usize),
    Bol, BolMulti, BolUnix, Eol, EolMulti, EolUnix, EolMultiUnix, End, Begin, Word(bool), Continue,
    Back(usize, bool),
    /// Повтор одиночного символа: следующая команда — что повторять.
    One(u32, u32, u8),
    Zero(usize), MarkPos(usize),
    /// Конец прохода повтора: (счётчик, начало, мин, макс, вид) и адрес тела.
    Loop { n: usize, at: usize, min: u32, max: u32, kind: u8, body: usize },
    Mark(usize), Cut(usize), CutBack(usize), Fail,
    NotAhead(usize, usize), CutFail(usize),
    Behind { slot: usize, min: u32, max: u32, neg: bool, next: usize }, BehindEnd(usize), 
    Match,
}

pub struct Regex { ops: Vec<Op>, sets: Vec<Class>, pub groups: usize, slots: usize, pub names: Vec<(String, usize)>, first: Option<Class>, anchored: bool }
#[derive(Debug)]
pub struct Bad { pub msg: &'static str, pub at: i32 }
type P<T> = Result<T, Bad>;

struct Parser<'a> { s: &'a [u32], at: usize, flags: i32, groups: usize, names: Vec<(String, usize)>, sets: Vec<Class>, depth: usize }
const INF: u32 = u32::MAX;

impl Parser<'_> {
    fn bad<T>(&self, msg: &'static str) -> P<T> { Err(Bad { msg, at: self.at as i32 }) }
    /// Ошибка, замеченная на символе, который ICU к этому моменту уже прочитал.
    fn bad_next<T>(&self, msg: &'static str) -> P<T> { Err(Bad { msg, at: (self.at + 1).min(self.s.len()) as i32 }) }
    fn has(&self, f: i32) -> bool { self.flags & f != 0 }
    fn peek(&self) -> Option<u32> { self.s.get(self.at).copied() }
    fn eat(&mut self, c: char) -> bool { if self.peek() == Some(c as u32) { self.at += 1; true } else { false } }
    fn looking(&self, p: &str) -> bool { p.chars().enumerate().all(|(i, c)| self.s.get(self.at + i) == Some(&(c as u32))) }
    fn skip_comments(&mut self) {
        if !self.has(COMMENTS) { return; }
        while let Some(c) = self.peek() {
            if c == 35 { while let Some(c) = self.peek() { self.at += 1; if matches!(c, 10 | 13 | 0x85 | 0x2028 | 0x2029) { break; } } }
            else if matches!(c, 9..=13 | 32 | 0x85 | 0x200e | 0x200f | 0x2028 | 0x2029) { self.at += 1; } else { break; }
        }
    }
    fn alt(&mut self) -> P<Node> {
        self.depth += 1;
        if self.depth > 500 { return self.bad("Regular expression too deeply nested"); }
        let mut v = vec![self.cat()?];
        while self.eat('|') { v.push(self.cat()?); }
        self.depth -= 1;
        Ok(if v.len() == 1 { v.pop().unwrap() } else { Node::Alt(v) })
    }
    fn cat(&mut self) -> P<Node> {
        let mut v = vec![];
        loop {
            self.skip_comments();
            match self.peek() { None => break, Some(c) if c == '|' as u32 || c == ')' as u32 => break, _ => {} }
            let n = self.atom(&mut v)?;
            let Some(n) = n else { continue };
            if self.has(ICASE) {
                if matches!(n, Node::Lit(0x73, true)) && matches!(self.peek(), Some(0x73 | 0x53)) && !matches!(self.s.get(self.at + 1), Some(42 | 43 | 63 | 123)) { self.at += 1; v.push(Self::sharp_s()); continue; }
                if matches!(n, Node::Lit(0xdf | 0x1e9e, _)) { let n = self.quant(Self::sharp_s())?; v.push(n); continue; }
            }
            let n = self.quant(n)?;
            v.push(n);
        }
        Ok(match v.len() { 0 => Node::Empty, 1 => v.pop().unwrap(), _ => Node::Cat(v) })
    }
    /// Без учёта регистра `ss` и `ß` — одно и то же (полная свёртка Unicode).
    fn sharp_s() -> Node {
        let s = || Node::Lit(0x73, true);
        Node::Alt(vec![Node::Cat(vec![s(), s()]), Node::Lit(0xdf, false), Node::Lit(0x1e9e, false)])
    }
    fn quant(&mut self, mut n: Node) -> P<Node> {
        loop {
            self.skip_comments();
            let (min, max) = match self.peek().and_then(char::from_u32) {
                Some('*') => { self.at += 1; (0, INF) } Some('+') => { self.at += 1; (1, INF) } Some('?') => { self.at += 1; (0, 1) }
                Some('{') => {
                    self.at += 1;
                    let Some(a) = self.number()? else { return self.bad_next("Error in {min,max} interval") };
                    let b = if self.eat(',') { self.number()?.unwrap_or(INF) } else { a };
                    if !self.eat('}') { return self.bad_next("Error in {min,max} interval"); }
                    if b < a { return self.bad("In {min,max}, max is less than min"); }
                    (a, b)
                }
                _ => return Ok(n),
            };
            let kind = if self.eat('?') { 1 } else if self.eat('+') { 2 } else { 0 };
            n = Node::Rep(Box::new(n), min, max, kind);
            // `a{2}{3}` — повтор повтора, `a**` — ошибка
            if !matches!(self.peek(), Some(123)) && matches!(self.peek().and_then(char::from_u32), Some('*' | '+' | '?')) { return self.bad_next("Syntax error in regexp pattern"); }
        }
    }
    fn number(&mut self) -> P<Option<u32>> {
        let mut v: Option<u32> = None;
        while let Some(c @ 48..=57) = self.peek() { self.at += 1; v = Some(match v.unwrap_or(0).checked_mul(10).and_then(|x| x.checked_add(c - 48)) { Some(x) if x <= i32::MAX as u32 => x, _ => return self.bad("Decimal number is too large") }); }
        Ok(v)
    }
    fn set(&mut self, s: Set) -> Node { let s = if self.has(ICASE) && !matches!(s, Set::Digit | Set::Word | Set::Space) { Set::Fold(Box::new(s)) } else { s }; self.sets.push(Class::new(s)); Node::Set(self.sets.len() - 1) }
    fn lit(&self, c: u32) -> Node { if self.has(ICASE) { let u = ucd::get(); let f = u.fold(c); let cased = u.upper(c) != c || u.lower(c) != c || f != c; Node::Lit(if cased { f } else { c }, cased) } else { Node::Lit(c, false) } }

    fn atom(&mut self, out: &mut Vec<Node>) -> P<Option<Node>> {
        let c = self.s[self.at];
        self.at += 1;
        let unix = self.has(UNIX_LINES);
        Ok(Some(match char::from_u32(c).unwrap_or('\u{fffd}') {
            '.' => Node::Any(if self.has(DOTALL) { 1 } else if unix { 2 } else { 0 }),
            '^' => Node::Assert(match (self.has(MULTILINE), unix) { (false, _) => Op::Bol, (true, false) => Op::BolMulti, _ => Op::BolUnix }),
            '$' => Node::Assert(match (self.has(MULTILINE), unix) { (false, false) => Op::Eol, (false, true) => Op::EolUnix, (true, false) => Op::EolMulti, _ => Op::EolMultiUnix }),
            '[' => { let s = self.class()?; self.set(s) }
            '(' => return self.group(),
            '*' | '+' | '?' => return self.bad("Syntax error in regexp pattern"),
            '{' => return self.bad("Syntax error in regexp pattern"),
            '\\' => return self.escape(out),
            _ => self.lit(c),
        }))
    }
    fn group(&mut self) -> P<Option<Node>> {
        let save = self.flags;
        if !self.eat('?') {
            self.groups += 1;
            let g = self.groups;
            let n = self.alt()?;
            self.close(save)?;
            return Ok(Some(Node::Group(g, Box::new(n))));
        }
        let node = if self.eat(':') { self.alt()? }
            else if self.eat('>') { Node::Atomic(Box::new(self.alt()?)) }
            else if self.eat('=') { Node::Ahead(Box::new(self.alt()?), false) }
            else if self.eat('!') { Node::Ahead(Box::new(self.alt()?), true) }
            else if self.looking("<=") { self.at += 2; Node::Behind(Box::new(self.alt()?), false) }
            else if self.looking("<!") { self.at += 2; Node::Behind(Box::new(self.alt()?), true) }
            else if self.eat('#') { while let Some(c) = self.peek() { self.at += 1; if c == 41 { return Ok(None); } } return self.bad("Incorrectly nested parentheses in regexp pattern"); }
            else if self.eat('<') {
                let (mut n, mut closed) = (String::new(), false);
                while let Some(c) = self.peek().and_then(char::from_u32) { self.at += 1; if c == '>' { closed = true; break; } if n.is_empty() && !c.is_ascii_alphabetic() { return self.bad("Syntax error in regexp pattern"); } if !c.is_ascii_alphanumeric() { return self.bad("U_REGEX_INVALID_CAPTURE_GROUP_NAME"); } n.push(c); }
                if n.is_empty() || !closed { return self.bad("U_REGEX_INVALID_CAPTURE_GROUP_NAME"); }
                if self.names.iter().any(|x| x.0 == n) { return self.bad("U_REGEX_INVALID_CAPTURE_GROUP_NAME"); }
                self.groups += 1;
                let g = self.groups;
                self.names.push((n, g));
                Node::Group(g, Box::new(self.alt()?))
            } else {
                let mut on = true;
                loop {
                    let Some(c) = self.peek().and_then(char::from_u32) else { return self.bad("Incorrectly nested parentheses in regexp pattern") };
                    self.at += 1;
                    let f = match c {
                        '-' => { on = false; continue; }
                        'i' => ICASE, 'd' => UNIX_LINES, 'm' => MULTILINE, 's' => DOTALL, 'x' => COMMENTS, 'u' | 'w' | 'U' => 0,
                        ')' => return Ok(None), // до конца группы
                        ':' => break,
                        _ => return self.bad("Syntax error in regexp pattern"),
                    };
                    if on { self.flags |= f } else { self.flags &= !f }
                }
                self.alt()?
            };
        self.close(save)?;
        if let Node::Behind(x, _) = &node { if width(x).1 == INF { self.at -= 1; return self.bad("Look-behind pattern matches must have a bounded maximum length"); } }
        Ok(Some(node))
    }
    fn close(&mut self, save: i32) -> P<()> { if !self.eat(')') { return self.bad("Incorrectly nested parentheses in regexp pattern"); } self.flags = save; Ok(()) }

    fn escape(&mut self, out: &mut Vec<Node>) -> P<Option<Node>> {
        let Some(c) = self.peek() else { return self.bad("Unrecognized backslash escape sequence in pattern") };
        let ch = char::from_u32(c).unwrap_or('\u{fffd}');
        if ch == 'Q' {
            self.at += 1;
            let mut last = None;
            while self.at < self.s.len() && !self.looking("\\E") { if let Some(n) = last.take() { out.push(n); } last = Some(self.lit(self.s[self.at])); self.at += 1; }
            if self.at < self.s.len() { self.at += 2; }
            return Ok(last);
        }
        let n = match ch {
            'E' => { self.at += 1; return Ok(None); }
            'A' => Node::Assert(Op::Begin), 'Z' => Node::Assert(if self.has(UNIX_LINES) { Op::EolUnix } else { Op::Eol }), 'z' => Node::Assert(Op::End), 'b' => Node::Assert(Op::Word(true)), 'B' => Node::Assert(Op::Word(false)), 'G' => Node::Assert(Op::Continue),
            'R' => Node::LineBreak, 'X' => Node::Cluster,
            '1'..='9' => {
                self.at += 1;
                let mut g = (c - 48) as usize;
                // больше цифр — только если такая группа уже есть
                while let Some(d @ 48..=57) = self.peek() { let n = g * 10 + (d - 48) as usize; if n > self.total() { break; } g = n; self.at += 1; }
                if g > self.total() { return self.bad("Back-reference to a non-existent capture group").map_err(|e: Bad| Bad { at: self.s.len() as i32, ..e }); }
                return Ok(Some(Node::Back(g, self.has(ICASE))));
            }
            'k' => {
                self.at += 1;
                if !self.eat('<') { return self.bad("Unrecognized backslash escape sequence in pattern"); }
                let mut n = String::new();
                while let Some(c) = self.peek().and_then(char::from_u32) { self.at += 1; if c == '>' { break; } n.push(c); }
                let Some(g) = self.names.iter().find(|x| x.0 == n) else { return self.bad("U_REGEX_INVALID_CAPTURE_GROUP_NAME") };
                return Ok(Some(Node::Back(g.1, self.has(ICASE))));
            }
            _ => { if let Some(s) = self.class_escape()? { return Ok(Some(self.set(s))); } let c = self.char_escape()?; return Ok(Some(self.lit(c))); }
        };
        self.at += 1;
        Ok(Some(n))
    }
    /// Сколько групп во всём выражении.
    fn total(&self) -> usize {
        let (mut n, mut i, mut q) = (0, 0, 0);
        while i < self.s.len() {
            match char::from_u32(self.s[i]) { Some('\\') => i += 1, Some('[') => q += 1, Some(']') if q > 0 => q -= 1, Some('(') if q == 0 => { if self.s.get(i + 1) != Some(&63) || (self.s.get(i + 2) == Some(&60) && !matches!(self.s.get(i + 3), Some(&61 | &33))) { n += 1; } } _ => {} }
            i += 1;
        }
        n
    }
    /// \d, \w, \p{…} — общие для набора и для самого выражения. Стоим на букве после «\».
    fn class_escape(&mut self) -> P<Option<Set>> {
        let c = char::from_u32(self.s[self.at]).unwrap_or('\u{fffd}');
        let not = |s| Set::Not(Box::new(s));
        let s = match c {
            'd' => Set::Digit, 'D' => not(Set::Digit), 'w' => Set::Word, 'W' => not(Set::Word), 's' => Set::Space, 'S' => not(Set::Space), 'h' => Set::HSpace, 'H' => not(Set::HSpace), 'v' => Set::VSpace, 'V' => not(Set::VSpace),
            'p' | 'P' => {
                self.at += 1;
                let mut n = String::new();
                if self.eat('{') { loop { let Some(c) = self.peek().and_then(char::from_u32) else { return self.bad("Incorrect Unicode property") }; self.at += 1; if c == '}' { break; } n.push(c); } }
                else { match self.peek().and_then(char::from_u32) { Some(c) => { n.push(c); self.at += 1; } None => return self.bad("Incorrect Unicode property") } }
                let (neg, n) = match n.strip_prefix('^') { Some(x) => (true, x.to_string()), None => (false, n) };
                let Some(s) = property(&n) else { return self.bad("Incorrect Unicode property") };
                return Ok(Some(if (c == 'P') != neg { not(s) } else { s }));
            }
            _ => return Ok(None),
        };
        self.at += 1;
        Ok(Some(s))
    }
    fn char_escape(&mut self) -> P<u32> {
        let c = self.s[self.at];
        self.at += 1;
        Ok(match char::from_u32(c).unwrap_or('\u{fffd}') {
            't' => 9, 'n' => 10, 'r' => 13, 'f' => 12, 'a' => 7, 'e' => 27,
            '0' => { let mut v = 0; let mut n = 0; while let Some(d @ 48..=55) = self.peek() { if n == 3 || v * 8 + d - 48 > 255 { break; } v = v * 8 + d - 48; n += 1; self.at += 1; } if n == 0 { return self.bad("Unrecognized backslash escape sequence in pattern"); } v }
            'c' => { let Some(c) = self.peek() else { return self.bad("Unrecognized backslash escape sequence in pattern") }; self.at += 1; c & 31 }
            'x' => if self.eat('{') { let mut v = 0; let mut n = 0; while let Some(d) = self.peek().and_then(char::from_u32).and_then(|c| c.to_digit(16)) { v = v * 16 + d; n += 1; self.at += 1; if v > 0x10ffff { return self.bad("Unrecognized backslash escape sequence in pattern"); } } if n == 0 || !self.eat('}') { return self.bad("Unrecognized backslash escape sequence in pattern"); } v } else { self.hex(2)? },
            'u' => { let v = self.hex(4)?; if (0xd800..0xdc00).contains(&v) && self.looking("\\u") { let p = self.at; self.at += 2; let w = self.hex(4)?; if (0xdc00..0xe000).contains(&w) { return Ok(0x10000 + ((v - 0xd800) << 10) + w - 0xdc00); } self.at = p; } v }
            'U' => self.hex(8)?,
            c if c.is_ascii_alphanumeric() => { return self.bad("Unrecognized backslash escape sequence in pattern"); }
            _ => c,
        })
    }
    fn hex(&mut self, n: usize) -> P<u32> { let mut v = 0u32; for _ in 0..n { let Some(d) = self.peek().and_then(char::from_u32).and_then(|c| c.to_digit(16)) else { return self.bad("Unrecognized backslash escape sequence in pattern") }; v = v << 4 | d; self.at += 1; } Ok(v) }

    /// После «[».
    fn class(&mut self) -> P<Set> {
        self.depth += 1;
        if self.depth > 500 { return self.bad("Regular expression too deeply nested"); }
        let neg = self.eat('^');
        let mut and: Vec<Set> = vec![];
        let mut cur: Vec<Set> = vec![];
        let mut minus: Option<Vec<Set>> = None; // `--`: накопленное до вычитания
        let mut first = true;
        loop {
            self.skip_class_space();
            let Some(c) = self.peek() else { return self.bad("Missing closing bracket in character class") };
            let ch = char::from_u32(c).unwrap_or('\u{fffd}');
            if ch == ']' && !first { self.at += 1; break; }
            if ch == ']' { self.at += 1; if self.peek().is_none() { return self.bad("Missing closing bracket in character class"); } cur.push(Set::Range(c, c)); first = false; continue; }
            first = false;
            if self.looking("&&") { self.at += 2; and.push(Set::Or(std::mem::take(&mut cur))); continue; }
            if self.looking("--") && !cur.is_empty() { self.at += 2; if let Some(m) = minus.take() { cur = vec![Set::And(vec![Set::Or(m), Set::Not(Box::new(Set::Or(std::mem::take(&mut cur))))])]; } minus = Some(std::mem::take(&mut cur)); continue; }
            if self.looking("[:") { if let Some(s) = self.posix()? { cur.push(s); continue; } }
            if ch == '[' { self.at += 1; let s = self.class()?; cur.push(s); continue; }
            let lo = if ch == '\\' {
                self.at += 1;
                if self.peek().is_none() { return self.bad("Missing closing bracket in character class"); }
                if self.eat('Q') { while self.at < self.s.len() && !self.looking("\\E") { let c = self.s[self.at]; cur.push(Set::Range(c, c)); self.at += 1; } self.at = (self.at + 2).min(self.s.len()); continue; }
                if self.eat('E') { continue; }
                if let Some(s) = self.class_escape()? { cur.push(s); continue; }
                if self.eat('b') { 8 } else { self.char_escape()? }
            } else { self.at += 1; c };
            // диапазон
            let dash = self.at;
            if self.eat('-') {
                self.skip_class_space();
                match self.peek().and_then(char::from_u32) {
                    Some(']') | None | Some('[') => { self.at = dash; }
                    Some('-') => { self.at = dash; }
                    Some('\\') => {
                        self.at += 1;
                        if self.peek().is_some() && matches!(char::from_u32(self.s[self.at]), Some('d' | 'D' | 'w' | 'W' | 's' | 'S' | 'p' | 'P' | 'h' | 'H' | 'v' | 'V')) { self.class_escape()?; return self.bad("Syntax error in regexp pattern"); }
                        let hi = self.char_escape()?;
                        if hi < lo { return self.bad("In a character range [x-y], x is greater than y"); }
                        cur.push(Set::Range(lo, hi));
                        continue;
                    }
                    Some(_) => { let hi = self.s[self.at]; self.at += 1; if hi < lo { return self.bad("In a character range [x-y], x is greater than y"); } cur.push(Set::Range(lo, hi)); continue; }
                }
                cur.push(Set::Range(lo, lo));
                if self.looking("-]") { self.at += 1; cur.push(Set::Range(45, 45)); } else if self.looking("-[") { self.at += 1; cur.push(Set::Range(45, 45)); }
                continue;
            }
            cur.push(Set::Range(lo, lo));
        }
        self.depth -= 1;
        if let Some(m) = minus { cur = vec![Set::And(vec![Set::Or(m), Set::Not(Box::new(Set::Or(cur)))])]; }
        let s = if and.is_empty() { Set::Or(cur) } else { if !cur.is_empty() { and.push(Set::Or(cur)); } Set::And(and) };
        // отрицание — после приведения регистра: [^a] без учёта регистра не должно находить «A»
        Ok(if neg { Set::Not(Box::new(if self.has(ICASE) { Set::Fold(Box::new(s)) } else { s })) } else { s })
    }
    fn skip_class_space(&mut self) { if self.has(COMMENTS) { while matches!(self.peek(), Some(9..=13 | 32)) { self.at += 1; } } }
    fn posix(&mut self) -> P<Option<Set>> {
        let start = self.at;
        self.at += 2;
        let neg = self.eat('^');
        let mut n = String::new();
        while let Some(c) = self.peek().and_then(char::from_u32) { if !c.is_ascii_alphanumeric() && c != '_' && c != ' ' { break; } n.push(c); self.at += 1; }
        if !self.looking(":]") { self.at = start; return Ok(None); }
        self.at += 2;
        let Some(s) = property(&n) else { return self.bad("Incorrect Unicode property") };
        Ok(Some(if neg { Set::Not(Box::new(s)) } else { s }))
    }
}
fn property(n: &str) -> Option<Set> {
    if let Some(j) = n.strip_prefix("java") {
        let i = ["LowerCase", "UpperCase", "TitleCase", "Digit", "Letter", "LetterOrDigit", "Whitespace", "SpaceChar", "Mirrored", "Defined", "ISOControl", "JavaIdentifierStart", "JavaIdentifierPart", "UnicodeIdentifierStart", "UnicodeIdentifierPart", "IdentifierIgnorable", "Alphabetic"].iter().position(|x| *x == j)?;
        return Some(Set::Java(i as u8));
    }
    let k: String = n.chars().filter(|c| !matches!(c, ' ' | '_' | '-')).collect::<String>().to_ascii_lowercase();
    let (key, val) = match k.split_once(['=', ':']) { Some((a, b)) => (a.to_string(), b.to_string()), None => (String::new(), k) };
    let cat = |v: &str| -> Option<u32> {
        Some(match v {
            "cn" | "unassigned" => 1, "lu" | "uppercaseletter" => 2, "ll" | "lowercaseletter" => 4, "lt" | "titlecaseletter" => 8, "lm" | "modifierletter" => 16, "lo" | "otherletter" => 32, "mn" | "nonspacingmark" => 1 << 6, "me" | "enclosingmark" => 1 << 7, "mc" | "spacingmark" => 1 << 8,
            "nd" | "decimalnumber" => 1 << 9, "nl" | "letternumber" => 1 << 10, "no" | "othernumber" => 1 << 11, "zs" | "spaceseparator" => 1 << 12, "zl" | "lineseparator" => 1 << 13, "zp" | "paragraphseparator" => 1 << 14, "cc" | "control" => 1 << 15, "cf" | "format" => 1 << 16, "co" | "privateuse" => 1 << 17, "cs" | "surrogate" => 1 << 18,
            "pd" | "dashpunctuation" => 1 << 19, "ps" | "openpunctuation" => 1 << 20, "pe" | "closepunctuation" => 1 << 21, "pc" | "connectorpunctuation" => 1 << 22, "po" | "otherpunctuation" => 1 << 23, "sm" | "mathsymbol" => 1 << 24, "sc" | "currencysymbol" => 1 << 25, "sk" | "modifiersymbol" => 1 << 26, "so" | "othersymbol" => 1 << 27, "pi" | "initialpunctuation" => 1 << 28, "pf" | "finalpunctuation" => 1 << 29,
            "lc" | "casedletter" => 0xe, "l" | "letter" => 0x3e, "m" | "mark" => 0x1c0, "n" | "number" => 0xe00, "z" | "separator" => 0x7000, "c" | "other" => 1 | 0x78000, "p" | "punctuation" => 0x3f8 << 16 & 0x00f8_0000 | 3 << 28, "s" | "symbol" => 0xf << 24,
            _ => return None,
        })
    };
    let script = |v: &str| SCRIPTS.iter().find(|x| x.0 == v).map(|x| Set::Script(x.1));
    let block = |v: &str| BLOCKS.iter().find(|x| x.0 == v).map(|x| Set::Range(x.1, x.2));
    match key.as_str() {
        "gc" | "generalcategory" => return cat(&val).map(Set::Cat),
        "sc" | "script" | "scx" | "scriptextensions" => return script(&val),
        "blk" | "block" => return block(&val),
        "" => {}
        _ => return None,
    }
    Some(match val.as_str() {
        "alpha" | "alphabetic" | "isalphabetic" => Set::Bin(ALPHA), "digit" | "isdigit" => Set::Digit, "alnum" => Set::Or(vec![Set::Bin(ALPHA), Set::Digit]),
        "lower" | "lowercase" | "islowercase" => Set::Lower, "upper" | "uppercase" | "isuppercase" => Set::Upper, "ascii" => Set::Range(0, 127), "any" | "all" => Set::Range(0, 0x10ffff), "assigned" => Set::Not(Box::new(Set::Cat(1))),
        "punct" | "ispunctuation" => Set::Cat(cat("p")?), "space" | "whitespace" | "iswhitespace" => Set::Space, "blank" => Set::HSpace, "cntrl" | "iscontrol" => Set::Cat(1 << 15),
        "graph" => Set::Not(Box::new(Set::Or(vec![Set::Space, Set::Cat(1 | 1 << 15 | 1 << 18)]))), "print" => Set::And(vec![Set::Or(vec![Set::HSpace, Set::Not(Box::new(Set::Or(vec![Set::Space, Set::Cat(1 | 1 << 15 | 1 << 18)])))]), Set::Not(Box::new(Set::Cat(1 << 15)))]),
        "xdigit" | "hexdigit" | "ishexdigit" => Set::Or(vec![Set::Digit, Set::Bin(HEX)]), "ahex" | "asciihexdigit" => Set::Or(vec![Set::Range(48, 57), Set::Range(65, 70), Set::Range(97, 102)]),
        "word" => Set::Word, "ideographic" | "isideographic" => Set::Bin(IDEO), "idstart" => Set::Bin(ID_START), "idcontinue" => Set::Bin(ID_CONT), "defaultignorablecodepoint" => Set::Bin(DEF_IGN), "l1" => Set::Range(0, 255),
        "emoji" => Set::Or(vec![Set::Range(0x23, 0x23), Set::Range(0x2a, 0x2a), Set::Range(48, 57), Set::Range(0xa9, 0xa9), Set::Range(0xae, 0xae), Set::Range(0x203c, 0x203c), Set::Range(0x2049, 0x2049), Set::Range(0x2122, 0x2122), Set::Range(0x2139, 0x2139), Set::Range(0x2194, 0x21aa), Set::Range(0x231a, 0x23ff), Set::Range(0x25aa, 0x25fe), Set::Range(0x2600, 0x27bf), Set::Range(0x2934, 0x2935), Set::Range(0x2b05, 0x2b55), Set::Range(0x3030, 0x303d), Set::Range(0x3297, 0x3299), Set::Range(0x1f000, 0x1faff)]),
        v => match cat(v) {
            Some(m) => Set::Cat(m),
            None => match script(v) {
                Some(s) => s,
                None => if let Some(x) = v.strip_prefix("in") { block(x)? } else if let Some(x) = v.strip_prefix("is") { match cat(x) { Some(m) => Set::Cat(m), None => script(x).or_else(|| property(x))? } } else { block(v)? },
            },
        },
    })
}

// ---- сборка программы ----

struct Gen { ops: Vec<Op>, slots: usize }
impl Gen {
    fn slot(&mut self) -> usize { self.slots += 1; self.slots - 1 }
    fn put(&mut self, o: Op) -> usize { self.ops.push(o); self.ops.len() - 1 }
    fn single(&self, n: &Node) -> Option<Op> { Some(match n { Node::Lit(c, false) => Op::Lit(*c), Node::Lit(c, true) => Op::LitFold(*c), Node::Set(s) => Op::Set(*s), Node::Any(k) => Op::Any(*k), _ => return None }) }
    fn node(&mut self, n: &Node) -> P<()> {
        if self.ops.len() > 2_000_000 { return Err(Bad { msg: "Regular expression too complex", at: -1 }); }
        if let Some(o) = self.single(n) { self.put(o); return Ok(()); }
        match n {
            Node::Empty => {}
            Node::Cat(v) => for x in v { self.node(x)?; },
            Node::Alt(v) => {
                let mut ends = vec![];
                for (i, x) in v.iter().enumerate() {
                    if i + 1 < v.len() {
                        let s = self.put(Op::Fail);
                        self.node(x)?;
                        ends.push(self.put(Op::Fail));
                        self.ops[s] = Op::Split(s + 1, self.ops.len());
                    } else { self.node(x)?; }
                }
                let e = self.ops.len();
                for i in ends { self.ops[i] = Op::Jump(e); }
            }
            Node::Group(g, x) => { self.put(Op::Save(g * 2)); self.node(x)?; self.put(Op::Save(g * 2 + 1)); }
            Node::Assert(o) => { self.put(*o); }
            Node::Back(g, f) => { self.put(Op::Back(*g, *f)); }
            Node::Cluster => { self.put(Op::Cluster); }
            Node::LineBreak => {
                // \r\n целиком или любой конец строки
                let s = self.put(Op::Fail);
                self.put(Op::Lit(13)); self.put(Op::Lit(10));
                let j = self.put(Op::Fail);
                self.ops[s] = Op::Split(s + 1, self.ops.len());
                self.put(Op::Any(3));
                self.ops[j] = Op::Jump(self.ops.len());
            }
            Node::Atomic(x) => { let s = self.slot(); self.put(Op::Mark(s)); self.node(x)?; self.put(Op::Cut(s)); }
            Node::Ahead(x, false) => { let (s, p) = (self.slot(), self.slot()); self.put(Op::MarkPos(p)); self.put(Op::Mark(s)); self.node(x)?; self.put(Op::Cut(s)); self.put(Op::CutBack(p)); }
            Node::Ahead(x, true) => { let s = self.slot(); let i = self.put(Op::Fail); self.node(x)?; self.put(Op::CutFail(s)); self.ops[i] = Op::NotAhead(s, self.ops.len()); }
            Node::Behind(x, neg) => {
                let (min, max) = width(x);
                if max == INF { return Err(Bad { msg: "Look-behind pattern matches must have a bounded maximum length", at: -1 }); }
                let s = self.slot(); let p = self.slot(); let _ = self.slot();
                debug_assert_eq!(p, s + 1);
                let i = self.put(Op::Fail);
                self.node(x)?;
                self.put(Op::BehindEnd(s));
                if *neg { self.put(Op::CutFail(s)); } else { self.put(Op::Cut(s)); }
                self.ops[i] = Op::Behind { slot: s, min, max, neg: *neg, next: self.ops.len() };
            }
            Node::Rep(x, min, max, kind) => {
                if let Some(o) = self.single(x) { self.put(Op::One(*min, *max, *kind)); self.put(o); return Ok(()); }
                if *kind == 2 { let s = self.slot(); self.put(Op::Mark(s)); self.rep(x, *min, *max, 0)?; self.put(Op::Cut(s)); return Ok(()); }
                self.rep(x, *min, *max, *kind)?;
            }
            _ => unreachable!(),
        }
        Ok(())
    }
    fn rep(&mut self, x: &Node, min: u32, max: u32, kind: u8) -> P<()> {
        if max == 0 { return Ok(()); }
        if (min, max) == (0, 1) {
            let s = self.put(Op::Fail);
            self.node(x)?;
            let e = self.ops.len();
            self.ops[s] = if kind == 1 { Op::Split(e, s + 1) } else { Op::Split(s + 1, e) };
            return Ok(());
        }
        let (n, at) = (self.slot(), self.slot());
        self.put(Op::Zero(n));
        let j = self.put(Op::Fail);
        let body = self.put(Op::MarkPos(at));
        self.node(x)?;
        let l = self.put(Op::Loop { n, at, min, max, kind, body });
        // вход: проверка нужна и до первого прохода
        self.ops[j] = if min == 0 { if kind == 1 { Op::Split(l + 1, body) } else { Op::Split(body, l + 1) } } else { Op::Jump(body) };
        Ok(())
    }
}
/// Длина совпадения в единицах UTF-16.
fn width(n: &Node) -> (u32, u32) {
    match n {
        Node::Lit(c, f) => { let w = if *c > 0xffff { 2 } else { 1 }; (w, if *f { w.max(1) } else { w }) }
        Node::Set(_) | Node::Any(_) => (1, 2),
        Node::Cat(v) => v.iter().map(width).fold((0, 0), |a, b| (a.0 + b.0, a.1.saturating_add(b.1))),
        Node::Alt(v) => v.iter().map(width).fold((INF, 0), |a, b| (a.0.min(b.0), a.1.max(b.1))),
        Node::Group(_, x) | Node::Atomic(x) => width(x),
        Node::Rep(x, a, b, _) => { let w = width(x); (w.0.saturating_mul(*a), if *b == INF { if w.1 == 0 { 0 } else { INF } } else { w.1.saturating_mul(*b) }) }
        Node::Back(..) | Node::Cluster => (0, INF),
        Node::LineBreak => (1, 2),
        _ => (0, 0),
    }
}
/// С каких символов может начаться совпадение. None — с любых.
fn first(n: &Node, sets: &[Class]) -> (Option<Vec<Set>>, bool) {
    // второе значение: узел может не взять ни одного символа
    match n {
        Node::Lit(c, false) => (Some(vec![Set::Range(*c, *c)]), false),
        Node::Lit(c, true) => (Some(vec![Set::Fold(Box::new(Set::Range(*c, *c)))]), false),
        Node::Set(i) => (Some(vec![sets[*i].set.clone()]), false),
        Node::Any(_) | Node::Back(..) | Node::Cluster => (None, true),
        Node::LineBreak => (Some(vec![Set::VSpace]), false),
        Node::Empty | Node::Assert(_) | Node::Ahead(..) | Node::Behind(..) => (Some(vec![]), true),
        Node::Group(_, x) | Node::Atomic(x) => first(x, sets),
        Node::Rep(x, min, _, _) => { let (s, e) = first(x, sets); (s, e || *min == 0) }
        Node::Alt(v) => { let mut a = vec![]; let mut e = false; for x in v { let (s, z) = first(x, sets); match s { Some(s) => a.extend(s), None => return (None, true) } e |= z; } (Some(a), e) }
        Node::Cat(v) => { let mut a = vec![]; for x in v { let (s, z) = first(x, sets); match s { Some(s) => a.extend(s), None => return (None, true) } if !z { return (Some(a), false); } } (Some(a), true) }
    }
}
fn begins(n: &Node) -> bool { match n { Node::Assert(Op::Bol | Op::Begin) => true, Node::Cat(v) => v.first().is_some_and(begins), Node::Group(_, x) => begins(x), Node::Alt(v) => v.iter().all(begins), _ => false } }

pub fn code_points(s: &[u16]) -> Vec<u32> {
    let mut v = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() { let (c, n) = cp(s, i, s.len()); v.push(c); i += n; }
    v
}
impl Regex {
    pub fn new(src: &[u16], flags: i32) -> P<Regex> {
        let s = code_points(src);
        let mut p = Parser { s: &s, at: 0, flags, groups: 0, names: vec![], sets: vec![], depth: 0 };
        let n = if flags & LITERAL != 0 { Node::Cat(s.iter().map(|&c| p.lit(c)).collect()) } else {
            let r = p.alt().and_then(|n| if p.at < s.len() { p.bad_next("Incorrectly nested parentheses in regexp pattern") } else { Ok(n) });
            // позиция ошибки — в единицах UTF-16
            r.map_err(|mut e| { if e.at >= 0 { e.at = s[..(e.at as usize).min(s.len())].iter().map(|&c| if c > 0xffff { 2 } else { 1 }).sum(); } e })?
        };
        let mut g = Gen { ops: vec![], slots: (p.groups + 1) * 2 };
        g.node(&n).map_err(|e| Bad { at: src.len() as i32, ..e })?;
        g.put(Op::Match);
        let first = match first(&n, &p.sets) { (Some(v), false) => Some(Class::new(Set::Or(v))), _ => None };
        Ok(Regex { ops: g.ops, sets: p.sets, groups: p.groups, slots: g.slots, names: p.names, first, anchored: begins(&n) })
    }
}

#[inline(always)]
fn cp(s: &[u16], i: usize, end: usize) -> (u32, usize) {
    let c = s[i] as u32;
    if c & 0xfc00 == 0xd800 && i + 1 < end { let d = s[i + 1] as u32; if d & 0xfc00 == 0xdc00 { return (0x10000 + ((c - 0xd800) << 10) + d - 0xdc00, 2); } }
    (c, 1)
}
fn cp_before(s: &[u16], i: usize, start: usize) -> (u32, usize) {
    let c = s[i - 1] as u32;
    if c & 0xfc00 == 0xdc00 && i >= start + 2 { let h = s[i - 2] as u32; if h & 0xfc00 == 0xd800 { return (0x10000 + ((h - 0xd800) << 10) + c - 0xdc00, 2); } }
    (c, 1)
}

#[derive(Clone, Copy)]
enum Back {
    Try { pc: u32, at: u32 },
    Slot { i: u32, old: i32 },
    /// Жадный повтор: можно отступать от `at` до `min`.
    Shrink { pc: u32, min: u32, at: u32 },
    /// Ленивый повтор: взять ещё один символ.
    Grow { pc: u32, at: u32, left: u32 },
    Behind { pc: u32, len: u32 },
}

pub struct Matcher {
    pub text: Vec<u16>, pub start: usize, pub end: usize,
    pub anchoring: bool, pub transparent: bool,
    /// Группы последнего совпадения.
    pub groups: Vec<i32>, pub found: bool,
    pub hit_end: bool, pub require_end: bool,
    slots: Vec<i32>, stack: Vec<Back>, last_end: i64,
}
/// Перебор слишком глубокий: ICU здесь тоже бросает StackOverflowError.
pub struct TooDeep;
const LIMIT: usize = 16_000_000;

impl Matcher {
    pub fn new(text: Vec<u16>) -> Matcher { let end = text.len(); Matcher { text, start: 0, end, anchoring: true, transparent: false, groups: vec![], found: false, hit_end: false, require_end: false, slots: vec![], stack: vec![], last_end: -1 } }
    pub fn reset(&mut self, text: Vec<u16>, start: usize, end: usize) { self.text = text; self.start = start; self.end = end; self.found = false; self.last_end = -1; self.hit_end = false; self.require_end = false; }

    /// Искать с места `from`.
    pub fn find_from(&mut self, r: &Regex, from: usize) -> Result<bool, TooDeep> {
        // ICU не сбрасывает признаки, когда выражение привязано к началу, а начало уже позади
        if r.anchored && from > self.start { self.found = false; return Ok(false); }
        self.hit_end = false; self.require_end = false; self.found = false;
        let mut at = from;
        loop {
            if at > self.end { self.hit_end = true; return Ok(false); }
            if r.anchored && at > self.start { return Ok(false); }
            if let Some(f) = &r.first {
                while at < self.end { let (c, n) = cp(&self.text, at, self.end); if f.has(c) { break; } at += n; }
                if at >= self.end { self.hit_end = true; return Ok(false); }
            }
            if self.run(r, at, false)? { return Ok(true); }
            if r.anchored { return Ok(false); }
            if at >= self.end { self.hit_end = true; return Ok(false); }
            at += cp(&self.text, at, self.end).1;
        }
    }
    pub fn find_next(&mut self, r: &Regex) -> Result<bool, TooDeep> {
        let from = if self.last_end < 0 { self.start } else if self.found_empty() { let e = self.last_end as usize; if e >= self.end { self.hit_end = true; self.found = false; return Ok(false); } e + cp(&self.text, e, self.end).1 } else { self.last_end as usize };
        self.find_from(r, from)
    }
    fn found_empty(&self) -> bool { self.found && self.groups[0] == self.groups[1] }
    pub fn looking_at(&mut self, r: &Regex) -> Result<bool, TooDeep> { self.hit_end = false; self.require_end = false; self.run(r, self.start, false) }
    pub fn matches(&mut self, r: &Regex) -> Result<bool, TooDeep> { self.hit_end = false; self.require_end = false; self.run(r, self.start, true) }

    fn run(&mut self, r: &Regex, from: usize, full: bool) -> Result<bool, TooDeep> {
        self.found = false;
        let ng = (r.groups + 1) * 2;
        self.slots.clear();
        self.slots.resize(r.slots, -1);
        self.stack.clear();
        let text: &[u16] = unsafe { std::slice::from_raw_parts(self.text.as_ptr(), self.text.len()) };
        let (start, end) = (self.start, self.end);
        // границы, до которых видно якорям и просмотрам
        let (lo, hi) = if self.transparent { (0, text.len()) } else { (start, end) };
        let (astart, aend) = if self.anchoring { (start, end) } else { (0, text.len()) };
        let ops = &r.ops[..];
        let stack = &mut self.stack;
        let slots = &mut self.slots;
        let (mut pc, mut at) = (0usize, from);
        let limit = end;
        macro_rules! set { ($i:expr, $v:expr) => { { let i = $i; stack.push(Back::Slot { i: i as u32, old: slots[i] }); slots[i] = $v as i32; } }; }
        'main: loop {
            let ok = 'step: {
                match ops[pc] {
                    o @ (Op::Lit(_) | Op::LitFold(_) | Op::Set(_) | Op::Any(_)) => {
                        if at >= limit { self.hit_end = true; break 'step false; }
                        let (c, n) = cp(text, at, limit);
                        if !one(o, c, &r.sets) { break 'step false; }
                        at += n; pc += 1; true
                    }
                    Op::One(min, max, kind) => {
                        let what = ops[pc + 1];
                        let next = pc + 2;
                        let mut n = 0;
                        let want = if kind == 1 { min } else { max };
                        let mut min_at = if min == 0 { at } else { usize::MAX };
                        while n < want {
                            if at >= limit { self.hit_end = true; break; }
                            let (c, k) = cp(text, at, limit);
                            if !one(what, c, &r.sets) { break; }
                            at += k; n += 1;
                            if n == min { min_at = at; }
                        }
                        if n < min { break 'step false; }
                        match kind {
                            0 if at > min_at => stack.push(Back::Shrink { pc: next as u32, min: min_at as u32, at: at as u32 }),
                            1 if max > n => stack.push(Back::Grow { pc: next as u32, at: at as u32, left: max - n }),
                            _ => {}
                        }
                        pc = next; true
                    }
                    Op::Split(a, b) => { stack.push(Back::Try { pc: b as u32, at: at as u32 }); pc = a; true }
                    Op::Jump(a) => { pc = a; true }
                    Op::Save(i) => { set!(i, at); pc += 1; true }
                    Op::Zero(i) => { set!(i, 0); pc += 1; true }
                    Op::MarkPos(i) => { set!(i, at); pc += 1; true }
                    Op::Loop { n, at: a, min, max, kind, body } => {
                        let count = slots[n] as u32 + 1;
                        // пустой проход: дальше повторять незачем
                        if slots[a] == at as i32 && count >= min { pc += 1; break 'step true; }
                        set!(n, count);
                        if count < min { pc = body; }
                        else if count >= max { pc += 1; }
                        else if kind == 1 { stack.push(Back::Try { pc: body as u32, at: at as u32 }); pc += 1; }
                        else { stack.push(Back::Try { pc: pc as u32 + 1, at: at as u32 }); pc = body; }
                        true
                    }
                    Op::Begin | Op::Bol => { pc += 1; at == astart }
                    Op::BolMulti => { pc += 1; at == astart || (at > lo && at < aend && line_end(text[at - 1] as u32) && !(text[at - 1] == 13 && at < text.len() && text[at] == 10)) }
                    Op::BolUnix => { pc += 1; at == astart || (at > lo && at < aend && text[at - 1] == 10) }
                    Op::Eol => {
                        pc += 1;
                        if at >= aend { self.hit_end = true; self.require_end = true; break 'step true; }
                        let c = text[at] as u32;
                        let last = line_end(c) && (at + 1 == aend && !(c == 10 && at > lo && text[at - 1] == 13) || (c == 13 && at + 2 == aend && text[at + 1] == 10));
                        if last { self.hit_end = true; self.require_end = true; }
                        last
                    }
                    Op::EolUnix => { pc += 1; if at >= aend || (text[at] == 10 && at + 1 == aend) { self.hit_end = true; self.require_end = true; true } else { false } }
                    Op::EolMulti => { pc += 1; if at >= aend { self.hit_end = true; self.require_end = true; true } else { line_end(text[at] as u32) && !(text[at] == 10 && at > lo && text[at - 1] == 13) } }
                    Op::EolMultiUnix => { pc += 1; if at >= aend { self.hit_end = true; self.require_end = true; true } else { text[at] == 10 } }
                    Op::End => { pc += 1; if at >= aend { self.hit_end = true; self.require_end = true; true } else { false } }
                    Op::Word(want) => {
                        pc += 1;
                        let cur = if at >= hi { self.hit_end = true; self.require_end = true; false } else {
                            let c = cp(text, at, hi).0;
                            let u = ucd::get();
                            if c >= 128 && (u.binary(c, GR_EXT) || u.category(c) == CF) { break 'step !want; }
                            word(c)
                        };
                        let mut p = at;
                        let mut prev = false;
                        while p > lo { let (c, n) = cp_before(text, p, lo); let u = ucd::get(); if c >= 128 && (u.binary(c, GR_EXT) || u.category(c) == CF) { p -= n; continue; } prev = word(c); break; }
                        (cur != prev) == want
                    }
                    Op::Continue => { pc += 1; at as i64 == if self.last_end < 0 { start as i64 } else { self.last_end } }
                    Op::Back(g, fold) => {
                        pc += 1;
                        let (a, b) = (slots[g * 2], slots[g * 2 + 1]);
                        if a < 0 || b < 0 { break 'step false; }
                        let (mut a, b) = (a as usize, b as usize);
                        while a < b {
                            if at >= limit { self.hit_end = true; break 'step false; }
                            if !fold { if text[a] != text[at] { break 'step false; } a += 1; at += 1; }
                            else { let ((x, n), (y, m)) = (cp(text, a, b), cp(text, at, limit)); let u = ucd::get(); if x != y && u.fold(x) != u.fold(y) { break 'step false; } a += n; at += m; }
                        }
                        true
                    }
                    Op::Cluster => {
                        if at >= limit { self.hit_end = true; break 'step false; }
                        at = cluster(text, at, limit);
                        if at >= limit { self.hit_end = true; }
                        pc += 1; true
                    }
                    Op::Mark(s) => { let h = stack.len(); set!(s, h); pc += 1; true }
                    Op::Cut(s) => { let h = slots[s] as usize; cut(stack, h); pc += 1; true }
                    Op::CutBack(p) => { at = slots[p] as usize; pc += 1; true }
                    Op::NotAhead(s, next) => { stack.push(Back::Try { pc: next as u32, at: at as u32 }); let h = stack.len() - 1; set!(s, h); pc += 1; true }
                    // тело отрицательного просмотра подошло: откатиться и провалить
                    Op::CutFail(s) => { let h = slots[s] as usize; while stack.len() > h { if let Some(Back::Slot { i, old }) = stack.pop() { slots[i as usize] = old; } } false }
                    Op::Behind { slot, min, max, neg, next } => {
                        if neg { stack.push(Back::Try { pc: next as u32, at: at as u32 }); let h = stack.len() - 1; set!(slot, h); } else { let h = stack.len(); set!(slot, h); }
                        set!(slot + 1, at);
                        set!(slot + 2, max);
                        match behind(at, 0, min, max) { Some(p) => { stack.push(Back::Behind { pc: pc as u32, len: min + 1 }); at = p; pc += 1; true } None => false }
                    }
                    Op::BehindEnd(s) => { pc += 1; at as i32 == slots[s + 1] }
                    Op::Fail => false,
                    Op::Match => {
                        if full && at != end { break 'step false; }
                        slots[0] = from as i32; slots[1] = at as i32;
                        self.groups.clear();
                        for g in 0..ng / 2 { let (a, b) = (slots[g * 2], slots[g * 2 + 1]); if a < 0 || b < 0 { self.groups.extend([-1, -1]); } else { self.groups.extend([a, b]); } }
                        self.found = true;
                        self.last_end = at as i64;
                        return Ok(true);
                    }
                }
            };
            if ok { if stack.len() > LIMIT { return Err(TooDeep); } continue; }
            loop {
                match stack.pop() {
                    None => return Ok(false),
                    Some(Back::Slot { i, old }) => slots[i as usize] = old,
                    Some(Back::Try { pc: p, at: a }) => { pc = p as usize; at = a as usize; continue 'main; }
                    Some(Back::Shrink { pc: p, min, at: a }) => {
                        let mut a = a as usize;
                        // следующий символ известен — сразу к месту, где он есть
                        if let Op::Lit(c) = ops[p as usize] { if c < 0xd800 {
                            loop { a -= cp_before(text, a, min as usize).1; if text[a] as u32 == c { break; } if a <= min as usize { break; } }
                            if text[a] as u32 != c { continue; }
                        } else { a -= cp_before(text, a, min as usize).1; } } else { a -= cp_before(text, a, min as usize).1; }
                        if a > min as usize { stack.push(Back::Shrink { pc: p, min, at: a as u32 }); }
                        pc = p as usize; at = a;
                        continue 'main;
                    }
                    Some(Back::Grow { pc: p, at: a, left }) => {
                        let a = a as usize;
                        if a >= limit { self.hit_end = true; continue; }
                        let (c, n) = cp(text, a, limit);
                        if !one(ops[p as usize - 1], c, &r.sets) { continue; }
                        at = a + n;
                        if left > 1 { stack.push(Back::Grow { pc: p, at: at as u32, left: if left == INF { INF } else { left - 1 } }); }
                        pc = p as usize;
                        continue 'main;
                    }
                    Some(Back::Behind { pc: p, len }) => {
                        let Op::Behind { slot, max, .. } = ops[p as usize] else { unreachable!() };
                        let Some(x) = behind(slots[slot + 1] as usize, 0, len, max) else { continue };
                        stack.push(Back::Behind { pc: p, len: len + 1 });
                        at = x; pc = p as usize + 1;
                        continue 'main;
                    }
                }
            }
        }
    }
}
fn behind(at: usize, lo: usize, len: u32, max: u32) -> Option<usize> { if len > max || at < lo + len as usize { None } else { Some(at - len as usize) } }
/// Забыть пути перебора выше `h`, но помнить, как вернуть группы.
fn cut(stack: &mut Vec<Back>, h: usize) { let mut w = h; for i in h..stack.len() { if matches!(stack[i], Back::Slot { .. }) { stack[w] = stack[i]; w += 1; } } stack.truncate(w); }
fn line_end(c: u32) -> bool { matches!(c, 10..=13 | 0x85 | 0x2028 | 0x2029) }
#[inline(always)]
fn one(o: Op, c: u32, sets: &[Class]) -> bool {
    match o {
        Op::Lit(x) => x == c,
        Op::LitFold(x) => x == c || ucd::get().fold(c) == x,
        Op::Set(i) => sets[i].has(c),
        Op::Any(1) => true, Op::Any(0) => !line_end(c), Op::Any(2) => c != 10, Op::Any(_) => line_end(c),
        _ => false,
    }
}
/// Конец «видимого символа» (упрощённо: основа и всё, что к ней цепляется).
pub fn cluster(s: &[u16], at: usize, end: usize) -> usize {
    let (c, n) = cp(s, at, end);
    let mut i = at + n;
    if c == 13 && i < end && s[i] == 10 { return i + 1; }
    if matches!(c, 10 | 13) || ucd::get().category(c) == CC { return i; }
    let flag = |c: u32| (0x1f1e6..=0x1f1ff).contains(&c);
    if flag(c) && i < end { let (d, m) = cp(s, i, end); if flag(d) { i += m; } }
    while i < end {
        let (d, m) = cp(s, i, end);
        let u = ucd::get();
        if d == 0x200d { i += m; if i < end { let (e, k) = cp(s, i, end); if e > 0x2000 { i += k; } } continue; }
        if u.binary(d, GR_EXT) || u.category(d) == MC || (0x1f3fb..=0x1f3ff).contains(&d) { i += m; } else { break; }
    }
    i
}
