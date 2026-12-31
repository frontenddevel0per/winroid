//! Чтение DEX (версии 035–039) прямо из байтов файла: ничего не копируем, таблицы не строим.
//! Файл — чужие данные: любое смещение проверяется, битый файл даёт `Bad`, а не панику.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bad(pub &'static str);
type R<T> = Result<T, Bad>;

pub const NO_INDEX: u32 = u32::MAX;

#[derive(Clone, Copy)]
struct Table {
    len: u32,
    off: u32,
}

#[derive(Clone, Copy)]
pub struct Dex<'a> {
    b: &'a [u8],
    pub version: u16,
    strings: Table,
    types: Table,
    protos: Table,
    fields: Table,
    methods: Table,
    classes: Table,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemberId {
    pub class: u16,
    /// Тип поля или прототип метода.
    pub kind: u16,
    pub name: u32,
}

#[derive(Debug, Clone, Copy)]
pub struct ClassDef {
    pub class: u32,
    pub access: u32,
    /// `NO_INDEX` — только у `java.lang.Object`.
    pub superclass: u32,
    pub interfaces_off: u32,
    pub source: u32,
    pub annotations_off: u32,
    pub data_off: u32,
    pub static_values_off: u32,
}

#[derive(Debug, Clone, Copy)]
pub struct Field {
    pub id: u32,
    pub access: u32,
}

#[derive(Debug, Clone, Copy)]
pub struct Method {
    pub id: u32,
    pub access: u32,
    /// 0 — abstract или native.
    pub code_off: u32,
}

#[derive(Debug, Default)]
pub struct ClassData {
    pub static_fields: Vec<Field>,
    pub instance_fields: Vec<Field>,
    pub direct: Vec<Method>,
    pub virtuals: Vec<Method>,
}

#[derive(Debug)]
pub struct Try {
    pub start: u32,
    pub count: u16,
    /// (тип исключения, адрес обработчика)
    pub catches: Vec<(u32, u32)>,
    pub catch_all: Option<u32>,
}

#[derive(Debug)]
pub struct Code {
    pub registers: u16,
    pub ins: u16,
    pub outs: u16,
    pub insns: Vec<u16>,
    pub tries: Vec<Try>,
}

#[derive(Debug, Clone, Copy)]
pub struct CodeHead {
    pub registers: u16,
    pub ins: u16,
    pub tries: u16,
    pub debug_off: u32,
    pub insns: *const u16,
    pub len: u32,
}

pub struct Cur<'a> {
    pub b: &'a [u8],
    pub at: usize,
}

impl Cur<'_> {
    pub fn u8(&mut self) -> R<u8> {
        let v = *self.b.get(self.at).ok_or(Bad("конец файла"))?;
        self.at += 1;
        Ok(v)
    }
    pub fn uleb(&mut self) -> R<u32> {
        let mut v = 0u32;
        for i in 0..5 {
            let x = self.u8()?;
            if i == 4 && x > 0x0f {
                break;
            }
            v |= ((x & 0x7f) as u32) << (7 * i);
            if x < 0x80 {
                return Ok(v);
            }
        }
        Err(Bad("uleb128 длиннее 32 бит"))
    }
    pub fn sleb(&mut self) -> R<i32> {
        let mut v = 0i64;
        for i in 0..5 {
            let x = self.u8()?;
            v |= ((x & 0x7f) as i64) << (7 * i);
            if x < 0x80 {
                let sh = 64 - 7 * (i + 1);
                return i32::try_from(v << sh >> sh).map_err(|_| Bad("sleb128 длиннее 32 бит"));
            }
        }
        Err(Bad("sleb128 длиннее 32 бит"))
    }
}

impl<'a> Dex<'a> {
    pub fn new(b: &'a [u8]) -> R<Self> {
        if b.len() < 0x70 || &b[..4] != b"dex\n" || b[7] != 0 {
            return Err(Bad("не DEX"));
        }
        let version = std::str::from_utf8(&b[4..7]).ok().and_then(|s| s.parse().ok()).ok_or(Bad("версия"))?;
        if !(35..=39).contains(&version) {
            return Err(Bad("неизвестная версия DEX"));
        }
        let mut d = Dex { b, version, strings: Table { len: 0, off: 0 }, types: Table { len: 0, off: 0 }, protos: Table { len: 0, off: 0 },
            fields: Table { len: 0, off: 0 }, methods: Table { len: 0, off: 0 }, classes: Table { len: 0, off: 0 } };
        if d.u32(40)? != 0x1234_5678 {
            return Err(Bad("порядок байтов"));
        }
        d.strings = d.table(56, 4)?;
        d.types = d.table(64, 4)?;
        d.protos = d.table(72, 12)?;
        d.fields = d.table(80, 8)?;
        d.methods = d.table(88, 8)?;
        d.classes = d.table(96, 32)?;
        Ok(d)
    }

    fn table(&self, at: usize, size: u64) -> R<Table> {
        let t = Table { len: self.u32(at)?, off: self.u32(at + 4)? };
        if t.off as u64 + t.len as u64 * size > self.b.len() as u64 {
            return Err(Bad("таблица за концом файла"));
        }
        Ok(t)
    }
    fn u16(&self, at: usize) -> R<u16> {
        let s = at.checked_add(2).and_then(|e| self.b.get(at..e)).ok_or(Bad("конец файла"))?;
        Ok(u16::from_le_bytes([s[0], s[1]]))
    }
    fn u32(&self, at: usize) -> R<u32> {
        let s = at.checked_add(4).and_then(|e| self.b.get(at..e)).ok_or(Bad("конец файла"))?;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }
    fn row(t: Table, i: u32, size: usize) -> R<usize> {
        if i < t.len { Ok(t.off as usize + i as usize * size) } else { Err(Bad("номер вне таблицы")) }
    }

    pub fn string_count(&self) -> u32 { self.strings.len }
    pub fn type_count(&self) -> u32 { self.types.len }
    pub fn proto_count(&self) -> u32 { self.protos.len }
    pub fn field_count(&self) -> u32 { self.fields.len }
    pub fn method_count(&self) -> u32 { self.methods.len }
    pub fn class_count(&self) -> u32 { self.classes.len }

    /// Байты строки в MUTF-8 без завершающего нуля и её длина в единицах UTF-16.
    pub fn string(&self, i: u32) -> R<(&'a [u8], u32)> {
        let mut c = Cur { b: self.b, at: self.u32(Self::row(self.strings, i, 4)?)? as usize };
        let n = c.uleb()?;
        let s = &self.b[c.at..];
        let end = s.iter().position(|&x| x == 0).ok_or(Bad("строка без конца"))?;
        Ok((&s[..end], n))
    }
    /// Строка так, как её видит Java. Одиночные суррогаты сохраняются.
    pub fn utf16(&self, i: u32) -> R<Vec<u16>> {
        let (s, n) = self.string(i)?;
        let mut o = Vec::with_capacity((n as usize).min(s.len()));
        let mut p = s.iter().map(|&x| x as u16);
        while let Some(a) = p.next() {
            let mut next = || p.next().filter(|x| x & 0xc0 == 0x80).map(|x| x & 0x3f).ok_or(Bad("MUTF-8"));
            o.push(match a {
                0..=0x7f => a,
                0xc0..=0xdf => (a & 0x1f) << 6 | next()?,
                0xe0..=0xef => (a & 0x0f) << 12 | next()? << 6 | next()?,
                _ => return Err(Bad("MUTF-8")),
            });
        }
        if o.len() != n as usize { return Err(Bad("длина строки")); }
        Ok(o)
    }
    /// Дескриптор типа, например `Ljava/lang/String;`.
    pub fn type_name(&self, i: u32) -> R<&'a [u8]> {
        Ok(self.string(self.u32(Self::row(self.types, i, 4)?)?)?.0)
    }
    pub fn type_list(&self, off: u32) -> R<Vec<u16>> {
        if off == 0 { return Ok(vec![]); }
        let (off, n) = (off as usize, self.u32(off as usize)? as usize);
        if n > self.b.len() / 2 { return Err(Bad("длина списка типов")); }
        (0..n).map(|k| self.u16(off + 4 + k * 2)).collect()
    }
    /// Краткая запись, тип результата, типы параметров.
    pub fn proto(&self, i: u32) -> R<(u32, u32, Vec<u16>)> {
        let at = Self::row(self.protos, i, 12)?;
        Ok((self.u32(at)?, self.u32(at + 4)?, self.type_list(self.u32(at + 8)?)?))
    }
    fn member(&self, t: Table, i: u32) -> R<MemberId> {
        let at = Self::row(t, i, 8)?;
        Ok(MemberId { class: self.u16(at)?, kind: self.u16(at + 2)?, name: self.u32(at + 4)? })
    }
    pub fn field(&self, i: u32) -> R<MemberId> { self.member(self.fields, i) }
    pub fn method(&self, i: u32) -> R<MemberId> { self.member(self.methods, i) }

    pub fn class(&self, i: u32) -> R<ClassDef> {
        let at = Self::row(self.classes, i, 32)?;
        let g = |k: usize| self.u32(at + k * 4);
        Ok(ClassDef { class: g(0)?, access: g(1)?, superclass: g(2)?, interfaces_off: g(3)?, source: g(4)?, annotations_off: g(5)?, data_off: g(6)?, static_values_off: g(7)? })
    }

    pub fn class_data(&self, c: &ClassDef) -> R<ClassData> {
        if c.data_off == 0 { return Ok(ClassData::default()); }
        let mut p = Cur { b: self.b, at: c.data_off as usize };
        let n = [p.uleb()?, p.uleb()?, p.uleb()?, p.uleb()?];
        // номера идут приращениями и строго растут внутри каждого списка
        fn next(p: &mut Cur, id: &mut Option<u32>, max: u32) -> R<u32> {
            let d = p.uleb()?;
            let v = match *id {
                None => d,
                Some(_) if d == 0 => return Err(Bad("повтор в классе")),
                Some(x) => x.checked_add(d).ok_or(Bad("номер вне таблицы"))?,
            };
            if v >= max { return Err(Bad("номер вне таблицы")); }
            *id = Some(v);
            Ok(v)
        }
        let fields = |p: &mut Cur, n: u32| -> R<Vec<Field>> {
            let mut id = None;
            (0..n).map(|_| Ok(Field { id: next(p, &mut id, self.fields.len)?, access: p.uleb()? })).collect()
        };
        let (static_fields, instance_fields) = (fields(&mut p, n[0])?, fields(&mut p, n[1])?);
        let methods = |p: &mut Cur, n: u32| -> R<Vec<Method>> {
            let mut id = None;
            (0..n).map(|_| Ok(Method { id: next(p, &mut id, self.methods.len)?, access: p.uleb()?, code_off: p.uleb()? })).collect()
        };
        Ok(ClassData { static_fields, instance_fields, direct: methods(&mut p, n[2])?, virtuals: methods(&mut p, n[3])? })
    }

    /// Заголовок кода без разбора инструкций и обработчиков.
    pub fn code_head(&self, off: u32) -> R<CodeHead> {
        let o = off as usize;
        let len = self.u32(o + 12)?;
        if o % 4 != 0 || o as u64 + 16 + len as u64 * 2 > self.b.len() as u64 || len == 0 { return Err(Bad("код за концом файла")); }
        Ok(CodeHead { registers: self.u16(o)?, ins: self.u16(o + 2)?, tries: self.u16(o + 6)?, debug_off: self.u32(o + 8)?, insns: self.b[o + 16..].as_ptr() as *const u16, len })
    }
    /// Строка исходника для места `pc` (в словах); -1 — не известна.
    pub fn line(&self, debug_off: u32, pc: u32) -> i32 {
        if debug_off == 0 { return -1; }
        let mut p = Cur { b: self.b, at: debug_off as usize };
        let mut go = || -> R<i32> {
            let mut line = p.uleb()? as i32;
            for _ in 0..p.uleb()? { p.uleb()?; }
            let (mut at, mut best) = (0u32, -1);
            loop {
                match p.u8()? {
                    0 => return Ok(best),
                    1 => at = at.wrapping_add(p.uleb()?),
                    2 => line = line.wrapping_add(p.sleb()?),
                    3 => { for _ in 0..3 { p.uleb()?; } }
                    4 => { for _ in 0..4 { p.uleb()?; } }
                    5 | 6 => { p.uleb()?; }
                    7 | 8 => {}
                    9 => { p.uleb()?; }
                    x => {
                        let x = x as u32 - 10;
                        at = at.wrapping_add(x / 15);
                        line = line.wrapping_add((x % 15) as i32 - 4);
                        if at > pc { return Ok(best); }
                        best = line;
                    }
                }
            }
        };
        go().unwrap_or(-1)
    }
    pub fn bytes(&self) -> &'a [u8] { self.b }
    /// Запись карты файла: сколько элементов этого вида и где они.
    fn section(&self, kind: u16) -> R<Table> {
        let at = self.u32(52)? as usize;
        for i in 0..self.u32(at)? as usize {
            let e = at + 4 + i * 12;
            if self.u16(e)? == kind { return Ok(Table { len: self.u32(e + 4)?, off: self.u32(e + 8)? }); }
        }
        Err(Bad("нет такого раздела"))
    }
    /// Вид и номер поля или метода, на который указывает константа MethodHandle.
    pub fn method_handle(&self, i: u32) -> R<(u16, u32)> {
        let e = Self::row(self.section(8)?, i, 8)?;
        Ok((self.u16(e)?, self.u16(e + 4)? as u32))
    }
    /// Смещение массива значений точки вызова invoke-custom.
    pub fn call_site(&self, i: u32) -> R<u32> { self.u32(Self::row(self.section(7)?, i, 4)?) }

    pub fn code(&self, off: u32) -> R<Code> {
        let o = off as usize;
        let (registers, ins, outs, tries) = (self.u16(o)?, self.u16(o + 2)?, self.u16(o + 4)?, self.u16(o + 6)? as usize);
        let n = self.u32(o + 12)? as usize;
        if ins > registers { return Err(Bad("аргументов больше, чем регистров")); }
        let at = o + 16;
        let raw = n.checked_mul(2).and_then(|l| at.checked_add(l)).and_then(|e| self.b.get(at..e)).ok_or(Bad("код за концом файла"))?;
        let insns = raw.chunks_exact(2).map(|x| u16::from_le_bytes([x[0], x[1]])).collect();
        let mut out = Vec::with_capacity(tries);
        let first = at + n * 2 + if n % 2 == 1 { 2 } else { 0 };
        let handlers = first + tries * 8;
        for k in 0..tries {
            let t = first + k * 8;
            let (start, count) = (self.u32(t)?, self.u16(t + 4)?);
            if start as u64 + count as u64 > n as u64 { return Err(Bad("try за концом кода")); }
            let mut p = Cur { b: self.b, at: handlers + self.u16(t + 6)? as usize };
            let size = p.sleb()?;
            let addr = |p: &mut Cur| p.uleb().and_then(|a| if (a as usize) < n { Ok(a) } else { Err(Bad("обработчик за концом кода")) });
            let mut catches = vec![];
            for _ in 0..size.unsigned_abs() {
                let ty = p.uleb()?;
                if ty >= self.types.len { return Err(Bad("номер вне таблицы")); }
                catches.push((ty, addr(&mut p)?));
            }
            let catch_all = if size <= 0 { Some(addr(&mut p)?) } else { None };
            out.push(Try { start, count, catches, catch_all });
        }
        Ok(Code { registers, ins, outs, insns, tries: out })
    }
}
