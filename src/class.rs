//! Классы: поиск, загрузка, раскладка полей, таблицы методов.
//!
//! Структуры классов живут вечно (`&'static`): Android классы не выгружает. На приложение целиком таблиц нет —
//! класс получает память, только когда понадобился; кэши номеров DEX занимают лишь тронутые страницы.
use crate::{
    dex::{ClassDef, Dex, NO_INDEX},
    heap::{self, Ref},
    os,
    thread::{Exc, Thread, R},
    zip,
};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicPtr, AtomicU32, AtomicU64, AtomicU8, Ordering::*},
        Mutex, OnceLock, RwLock,
    },
};

pub const ACC_PUBLIC: u32 = 1;
pub const ACC_PRIVATE: u32 = 2;
pub const ACC_PROTECTED: u32 = 4;
pub const ACC_STATIC: u32 = 8;
pub const ACC_FINAL: u32 = 0x10;
pub const ACC_SYNCHRONIZED: u32 = 0x20;
pub const ACC_VOLATILE: u32 = 0x40;
pub const ACC_VARARGS: u32 = 0x80;
pub const ACC_NATIVE: u32 = 0x100;
pub const ACC_INTERFACE: u32 = 0x200;
pub const ACC_ABSTRACT: u32 = 0x400;
pub const ACC_CONSTRUCTOR: u32 = 0x10000;
pub const ACC_PROXY: u32 = 0x40000;

// ---- имена ----

/// Номер имени или сигнатуры: одинаковые строки из разных DEX — один номер.
pub type Sym = u32;
struct Syms { ids: HashMap<&'static [u8], Sym>, names: Vec<&'static [u8]> }
static SYMS: RwLock<Option<Syms>> = RwLock::new(None);

/// `s` живёт вечно (лежит в отображённом DEX).
pub fn sym_static(s: &'static [u8]) -> Sym {
    if let Some(&i) = SYMS.read().unwrap().as_ref().and_then(|x| x.ids.get(s)) { return i; }
    let mut g = SYMS.write().unwrap();
    let x = g.get_or_insert_with(|| Syms { ids: HashMap::new(), names: vec![b""] });
    if let Some(&i) = x.ids.get(s) { return i; }
    let i = x.names.len() as Sym;
    x.names.push(s);
    x.ids.insert(s, i);
    i
}
pub fn sym(s: &[u8]) -> Sym {
    if let Some(&i) = SYMS.read().unwrap().as_ref().and_then(|x| x.ids.get(s)) { return i; }
    sym_static(Box::leak(s.to_vec().into_boxed_slice()))
}
pub fn sym_name(i: Sym) -> &'static [u8] { SYMS.read().unwrap().as_ref().unwrap().names[i as usize] }

// ---- файлы DEX ----

pub struct DexFile {
    pub dex: Dex<'static>,
    pub path: String,
    /// Загрузчик классов этого файла; 0 — системный.
    pub loader: AtomicU32,
    /// Номер типа → номер класса (+1), 0 — класса здесь нет.
    defs: OnceLock<Vec<u32>>,
    pub types: &'static [AtomicPtr<Class>],
    pub methods: &'static [AtomicPtr<Method>],
    pub fields: &'static [AtomicPtr<Field>],
    pub strings: &'static [AtomicU32],
    sigs: &'static [AtomicU32],
}

impl DexFile {
    pub fn new(bytes: &'static [u8], path: &str) -> Result<&'static DexFile, String> {
        let d = Dex::new(bytes).map_err(|e| format!("{path}: {}", e.0))?;
        Ok(Box::leak(Box::new(DexFile {
            dex: d,
            path: path.into(),
            loader: AtomicU32::new(0),
            defs: OnceLock::new(),
            types: os::zeroed(d.type_count() as usize),
            methods: os::zeroed(d.method_count() as usize),
            fields: os::zeroed(d.field_count() as usize),
            strings: os::zeroed(d.string_count() as usize),
            sigs: os::zeroed(d.proto_count() as usize),
        })))
    }
    /// Все DEX из jar/apk. Пустой список — в архиве их нет.
    pub fn open(path: &str) -> Result<Vec<&'static DexFile>, String> {
        let z = zip::Zip::open(path)?;
        let mut out = vec![];
        for i in 1.. {
            let name = if i == 1 { "classes.dex".to_string() } else { format!("classes{i}.dex") };
            let Some(e) = z.find(&name) else { break };
            out.push(DexFile::new(z.data(&e)?, &format!("{path}!{name}"))?);
        }
        Ok(out)
    }
    pub fn find_type(&self, desc: &[u8]) -> Option<u32> {
        // типы в файле упорядочены по строкам
        let (mut a, mut b) = (0, self.dex.type_count());
        while a < b {
            let m = (a + b) / 2;
            match self.dex.type_name(m).ok()?.cmp(desc) {
                std::cmp::Ordering::Equal => return Some(m),
                std::cmp::Ordering::Less => a = m + 1,
                std::cmp::Ordering::Greater => b = m,
            }
        }
        None
    }
    pub fn find_def(&self, desc: &[u8]) -> Option<(u32, ClassDef)> {
        let ty = self.find_type(desc)?;
        let defs = self.defs.get_or_init(|| {
            let mut v = vec![0; self.dex.type_count() as usize];
            for i in 0..self.dex.class_count() {
                if let Ok(c) = self.dex.class(i) { if let Some(x) = v.get_mut(c.class as usize) { *x = i + 1; } }
            }
            v
        });
        let i = defs[ty as usize].checked_sub(1)?;
        Some((i, self.dex.class(i).ok()?))
    }
    /// Сигнатура прототипа как в Java: `(ILjava/lang/String;)V`.
    pub fn sig(&self, proto: u32) -> Sym {
        let c = &self.sigs[proto as usize];
        let v = c.load(Relaxed);
        if v != 0 { return v; }
        let mut s = vec![b'('];
        if let Ok((_, r, p)) = self.dex.proto(proto) {
            for x in p { s.extend(self.dex.type_name(x as u32).unwrap_or(b"?")); }
            s.push(b')');
            s.extend(self.dex.type_name(r).unwrap_or(b"?"));
        }
        let v = sym(&s);
        c.store(v, Relaxed);
        v
    }
}

// ---- классы ----

pub struct Field {
    pub class: *const Class,
    pub name: Sym,
    pub desc: &'static [u8],
    pub access: u32,
    /// Смещение в объекте; у статических — в объекте `Class`.
    pub offset: AtomicU32,
    pub id: u32,
}
impl Field {
    pub fn class(&self) -> &'static Class { unsafe { &*self.class } }
    #[inline(always)]
    pub fn off(&self) -> usize { self.offset.load(Relaxed) as usize }
    pub fn is_static(&self) -> bool { self.access & ACC_STATIC != 0 }
    pub fn is_ref(&self) -> bool { matches!(self.desc[0], b'L' | b'[') }
    #[inline(always)]
    pub fn volatile(&self) -> bool { self.access & ACC_VOLATILE != 0 }
}

pub struct Method {
    pub class: *const Class,
    pub name: Sym,
    pub sig: Sym,
    /// Типы результата и параметров по букве: `VIL`.
    pub shorty: &'static [u8],
    pub access: u32,
    pub id: u32,
    pub vindex: u32,
    pub code_off: u32,
    pub registers: u16,
    /// Слов в аргументах, вместе с this.
    pub ins: u16,
    pub tries: u16,
    pub insns: *const u16,
    pub insns_len: u32,
    pub native: AtomicPtr<()>,
    /// Объект java.lang.reflect для прокси-методов: чей это метод.
    pub proxy_of: AtomicPtr<Method>,
    /// Готовый код (`jit.rs`): сам код, куда звать из готового кода, счётчики вызовов и обращений к ещё не найденному.
    pub jit: AtomicPtr<crate::jit::Code>,
    pub fast: AtomicU64,
    pub hot: AtomicU32,
    pub late: AtomicU32,
}
unsafe impl Sync for Method {}
unsafe impl Send for Method {}
unsafe impl Sync for Field {}
unsafe impl Send for Field {}

impl Method {
    pub fn class(&self) -> &'static Class { unsafe { &*self.class } }
    pub fn is_static(&self) -> bool { self.access & ACC_STATIC != 0 }
    pub fn is_native(&self) -> bool { self.access & ACC_NATIVE != 0 }
    pub fn is_abstract(&self) -> bool { self.access & ACC_ABSTRACT != 0 }
    pub fn name_str(&self) -> String { String::from_utf8_lossy(sym_name(self.name)).into_owned() }
    /// `Ljava/lang/String;->length()I`
    pub fn full(&self) -> String { format!("{}->{}{}", self.class().name(), self.name_str(), String::from_utf8_lossy(sym_name(self.sig))) }
    pub fn is_ctor(&self) -> bool { self.access & ACC_CONSTRUCTOR != 0 && !self.is_static() }
}

pub const LOADED: u8 = 0;
pub const INITING: u8 = 1;
pub const READY: u8 = 2;
pub const FAILED: u8 = 3;

/// Чем особенный класс для сборщика и движка.
pub const K_PLAIN: u8 = 0;
pub const K_CLASS: u8 = 1;
pub const K_REFERENCE: u8 = 2;
pub const K_SOFT: u8 = 3;
pub const K_WEAK: u8 = 4;
pub const K_FINALIZER: u8 = 5;
pub const K_PHANTOM: u8 = 6;

pub struct Class {
    pub desc: &'static [u8],
    pub dex: Option<&'static DexFile>,
    pub def: Option<ClassDef>,
    pub def_index: u32,
    pub access: u32,
    pub sup: Option<&'static Class>,
    /// Прямые интерфейсы.
    pub interfaces: Vec<&'static Class>,
    /// Все интерфейсы, включая унаследованные.
    pub iftable: Vec<&'static Class>,
    pub loader: AtomicU32,
    /// Элемент массива.
    pub elem: Option<&'static Class>,
    /// Буква примитивного типа, 0 — не примитив.
    pub prim: u8,
    /// Массив: log2 размера элемента.
    pub shift: u8,
    pub kind: u8,
    pub finalizable: bool,
    pub size: u32,
    pub fields: Vec<Field>,
    pub methods: Vec<Method>,
    pub vtable: Vec<&'static Method>,
    /// Смещения ссылок в объекте (со всеми предками).
    pub refs: Vec<u32>,
    /// Смещения статических ссылок в объекте `Class`.
    pub static_refs: Mutex<Vec<u32>>,
    pub mirror: AtomicU32,
    pub status: AtomicU8,
    pub init_thread: AtomicU32,
    array: AtomicPtr<Class>,
}
unsafe impl Sync for Class {}
unsafe impl Send for Class {}
impl std::fmt::Debug for Class { fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str(&self.name()) } }

impl Class {
    fn blank(desc: &'static [u8]) -> Class {
        Class {
            desc, dex: None, def: None, def_index: NO_INDEX, access: ACC_PUBLIC | ACC_FINAL, sup: None, interfaces: vec![], iftable: vec![], loader: AtomicU32::new(0), elem: None, prim: 0, shift: 0,
            kind: K_PLAIN, finalizable: false, size: 8, fields: vec![], methods: vec![], vtable: vec![], refs: vec![], static_refs: Mutex::new(vec![]), mirror: AtomicU32::new(0),
            status: AtomicU8::new(LOADED), init_thread: AtomicU32::new(0), array: AtomicPtr::new(std::ptr::null_mut()),
        }
    }
    pub fn name(&self) -> String { String::from_utf8_lossy(self.desc).into_owned() }
    /// `java.lang.String`, `[I`, `int`
    pub fn type_name(&self) -> String { type_name(self.desc) }
    pub fn java_name(&self) -> String { java_name(self.desc) }
    #[inline(always)]
    pub fn mirror(&self) -> Ref { self.mirror.load(Relaxed) }
    #[inline(always)]
    pub fn is_interface(&self) -> bool { self.access & ACC_INTERFACE != 0 }
    pub fn is_array(&self) -> bool { self.elem.is_some() }
    pub fn loader(&self) -> Ref { self.loader.load(Relaxed) }
    pub fn package(&self) -> &[u8] { &self.desc[..self.desc.iter().rposition(|&c| c == b'/').unwrap_or(0)] }

    pub fn is_subclass(&self, of: &Class) -> bool {
        let mut c = Some(self);
        while let Some(x) = c { if std::ptr::eq(x, of) { return true; } c = x.sup; }
        false
    }
    /// Можно ли присвоить `self` переменной типа `to`.
    pub fn assignable(&self, to: &Class) -> bool {
        if std::ptr::eq(self, to) { return true; }
        if self.prim != 0 || to.prim != 0 { return false; }
        if to.is_interface() { return self.iftable.iter().any(|&i| std::ptr::eq(i, to)); }
        if let (Some(a), Some(b)) = (self.elem, to.elem) { return a.assignable(b); }
        self.is_subclass(to)
    }
    /// Метод, объявленный именно здесь.
    pub fn own_method(&self, name: Sym, sig: Sym) -> Option<&Method> { self.methods.iter().find(|m| m.name == name && m.sig == sig) }
    pub fn find_method(&'static self, name: Sym, sig: Sym) -> Option<&'static Method> {
        let mut c = Some(self);
        while let Some(x) = c {
            if let Some(m) = x.own_method(name, sig) { return Some(m); }
            c = x.sup;
        }
        self.default_method(name, sig)
    }
    /// Метод из интерфейсов: самый конкретный с телом, иначе любой абстрактный.
    pub fn default_method(&'static self, name: Sym, sig: Sym) -> Option<&'static Method> {
        let all = self.iftable.iter().filter_map(|i| i.own_method(name, sig)).filter(|m| m.access & (ACC_PRIVATE | ACC_STATIC) == 0);
        let mut best: Option<&'static Method> = None;
        for m in all {
            let m: &'static Method = unsafe { &*(m as *const Method) };
            best = match best {
                None => Some(m),
                Some(b) if b.is_abstract() && !m.is_abstract() => Some(m),
                Some(b) if b.is_abstract() == m.is_abstract() && m.class().assignable(b.class()) => Some(m),
                b => b,
            };
        }
        best
    }
    pub fn method(&'static self, name: &str, sig: &str) -> &'static Method {
        self.find_method(sym(name.as_bytes()), sym(sig.as_bytes())).unwrap_or_else(|| panic!("нет {}->{name}{sig}", self.name()))
    }
    pub fn find_field(&'static self, name: Sym, desc: &[u8]) -> Option<&'static Field> {
        let mut c = Some(self);
        while let Some(x) = c {
            if let Some(f) = x.fields.iter().find(|f| f.name == name && f.desc == desc) { return Some(f); }
            for i in &x.interfaces { if let Some(f) = i.find_field(name, desc) { return Some(f); } }
            c = x.sup;
        }
        None
    }
    pub fn field(&'static self, name: &str, desc: &str) -> &'static Field {
        self.find_field(sym(name.as_bytes()), desc.as_bytes()).unwrap_or_else(|| panic!("нет поля {}.{name}", self.name()))
    }
    pub fn ready(&self) -> bool { self.status.load(Acquire) == READY }
}

/// Имя типа, как в исходнике Java: `int[]`.
pub fn type_name(desc: &[u8]) -> String { let n = desc.iter().take_while(|&&c| c == b'[').count(); java_name(&desc[n..]) + &"[]".repeat(n) }
pub fn java_name(desc: &[u8]) -> String {
    match desc {
        b"I" => "int".into(), b"J" => "long".into(), b"Z" => "boolean".into(), b"B" => "byte".into(), b"S" => "short".into(),
        b"C" => "char".into(), b"F" => "float".into(), b"D" => "double".into(), b"V" => "void".into(),
        [b'L', x @ .., b';'] => String::from_utf8_lossy(x).replace('/', "."),
        x => String::from_utf8_lossy(x).replace('/', "."),
    }
}

/// Размер элемента массива или поля: log2.
pub fn shift_of(d: u8) -> u8 { match d { b'Z' | b'B' => 0, b'S' | b'C' => 1, b'J' | b'D' => 3, _ => 2 } }

// ---- поиск ----

static BOOT: RwLock<Vec<&'static DexFile>> = RwLock::new(Vec::new());
/// (загрузчик, описание) → класс
static LOADED_CLASSES: RwLock<Option<HashMap<(Ref, &'static [u8]), &'static Class>>> = RwLock::new(None);
static DEFINE: Mutex<()> = Mutex::new(());

/// Классы, без которых движок не работает, и смещения полей, которые он читает сам.
pub struct Known {
    pub object: &'static Class,
    pub class: &'static Class,
    pub string: &'static Class,
    pub throwable: &'static Class,
    pub reference: &'static Class,
    pub thread: &'static Class,
    pub loader: &'static Class,
    pub c_native: usize,
    pub c_name: usize,
}
static KNOWN: OnceLock<Known> = OnceLock::new();
#[inline(always)]
pub fn known() -> &'static Known { KNOWN.get().unwrap() }

pub fn add_boot(files: Vec<&'static DexFile>) { BOOT.write().unwrap().extend(files); }
pub fn boot_files() -> Vec<&'static DexFile> { BOOT.read().unwrap().clone() }

/// Все классы (корни сборщика).
pub fn each_class(mut f: impl FnMut(&'static Class)) {
    let mut seen = std::collections::HashSet::new();
    if let Some(m) = LOADED_CLASSES.read().unwrap().as_ref() { for &c in m.values() { if seen.insert(c as *const Class) { f(c); } } }
}

/// Класс объекта.
#[inline(always)]
pub fn class_of(o: Ref) -> &'static Class {
    unsafe { &*heap::get::<*const Class>(heap::get::<Ref>(o, 0), KNOWN.get().unwrap_unchecked().c_native) }
}
/// Класс, который описывает объект `java.lang.Class`.
#[inline(always)]
pub fn of_mirror(m: Ref) -> &'static Class { unsafe { &*heap::get::<*const Class>(m, known().c_native) } }

pub fn loaded(loader: Ref, desc: &[u8]) -> Option<&'static Class> {
    // время жизни ключа только для поиска
    let k: &'static [u8] = unsafe { std::mem::transmute(desc) };
    LOADED_CLASSES.read().unwrap().as_ref().and_then(|m| m.get(&(loader, k)).copied())
}
fn remember(loader: Ref, c: &'static Class) {
    LOADED_CLASSES.write().unwrap().get_or_insert_with(HashMap::new).insert((loader, c.desc), c);
}

/// Класс из системных файлов, без исключений: `None` — такого нет.
pub fn find_boot(t: &mut Thread, desc: &[u8]) -> R<Option<&'static Class>> {
    if let Some(c) = loaded(0, desc) { return Ok(Some(c)); }
    if desc[0] == b'[' { return array_by_desc(t, 0, desc).map(Some); }
    if desc.len() == 1 { return Ok(None); }
    for f in boot_files() {
        if f.find_def(desc).is_some() { return define(t, f, desc, 0).map(Some); }
    }
    Ok(None)
}

/// Для ссылок из кода: нет класса — NoClassDefFoundError.
pub fn find_class(t: &mut Thread, loader: Ref, desc: &[u8]) -> R<&'static Class> {
    if let Some(c) = loaded(loader, desc) { return Ok(c); }
    find_raw(t, loader, desc).map_err(|e| {
        let x = t.exception;
        if class_of(x).desc != b"Ljava/lang/ClassNotFoundException;" { return e; }
        t.exception = 0;
        let e = t.throw("Ljava/lang/NoClassDefFoundError;", &format!("Failed resolution of: {}", String::from_utf8_lossy(desc)));
        let y = t.exception;
        if class_of(y).desc == b"Ljava/lang/NoClassDefFoundError;" { heap::put(y, known().throwable.field("cause", "Ljava/lang/Throwable;").off(), x); }
        e
    })
}

/// Обойти штатные загрузчики (`PathClassLoader` и подобные) самим, как ART: сначала родитель, потом свои файлы dex. Без этого
/// каждый класс приложения стоил бы пары исключений в `BootClassLoader`. `None` — не нашли или загрузчик не штатный: решает Java.
pub fn find_in_loaders(t: &mut Thread, loader: Ref, desc: &[u8]) -> R<Option<&'static Class>> {
    use crate::thread::{array, array_len};
    if loader == 0 { return find_boot(t, desc) }
    if let Some(c) = loaded(loader, desc) { return Ok(Some(c)) }
    let k = class_of(loader);
    if k.desc == b"Ljava/lang/BootClassLoader;" { return find_boot(t, desc) }
    if !matches!(k.desc, b"Ldalvik/system/PathClassLoader;" | b"Ldalvik/system/DexClassLoader;" | b"Ldalvik/system/InMemoryDexClassLoader;") { return Ok(None) }
    let base = k.sup.unwrap(); let shared: Ref = heap::get(loader, base.field("sharedLibraryLoaders", "[Ljava/lang/ClassLoader;").off());
    if shared != 0 && array_len(shared) != 0 { return Ok(None) }
    let parent: Ref = heap::get(loader, known().loader.field("parent", "Ljava/lang/ClassLoader;").off());
    let mut up = parent; // свой загрузчик среди предков — решать ему
    while up != 0 && class_of(up).desc != b"Ljava/lang/BootClassLoader;" { if !matches!(class_of(up).desc, b"Ldalvik/system/PathClassLoader;" | b"Ldalvik/system/DexClassLoader;" | b"Ldalvik/system/InMemoryDexClassLoader;") { return Ok(None) } up = heap::get(up, known().loader.field("parent", "Ljava/lang/ClassLoader;").off()); }
    if let Some(c) = find_in_loaders(t, parent, desc)? { return Ok(Some(c)) }
    let list: Ref = heap::get(loader, base.field("pathList", "Ldalvik/system/DexPathList;").off()); if list == 0 { return Ok(None) }
    let all: Ref = heap::get(list, class_of(list).field("dexElements", "[Ldalvik/system/DexPathList$Element;").off()); if all == 0 { return Ok(None) }
    for i in 0..array_len(all) {
        let e = array::<Ref>(all)[i]; let f: Ref = heap::get(e, class_of(e).field("dexFile", "Ldalvik/system/DexFile;").off()); if f == 0 { continue }
        let cookie: Ref = heap::get(f, class_of(f).field("mCookie", "Ljava/lang/Object;").off()); if cookie == 0 { continue }
        for k in 1..array_len(cookie) {
            let d = unsafe { &*(array::<u64>(cookie)[k] as *const DexFile) };
            if d.find_def(desc).is_some() { d.loader.store(loader, Release); let c = define(t, d, desc, loader)?; return Ok(Some(c)) }
        }
    }
    Ok(None)
}

/// Для `Class.forName`: исключение загрузчика остаётся как есть.
pub fn find_raw(t: &mut Thread, loader: Ref, desc: &[u8]) -> R<&'static Class> {
    if let Some(c) = loaded(loader, desc) { return Ok(c); }
    if desc[0] == b'[' { return array_by_desc(t, loader, desc); }
    if let Some(c) = find_boot(t, desc)? { return Ok(c); }
    if loader == 0 { return Err(t.throw("Ljava/lang/NoClassDefFoundError;", &format!("Class not found using the boot class loader; no stack trace available: {}", java_name(desc)))); }
    if let Some(c) = find_in_loaders(t, loader, desc)? { remember(loader, c); return Ok(c); }
    // дальше решает Java: ClassLoader.loadClass
    let name = t.string(&java_name(desc))?;
    let r = t.call_virtual(known().loader.method("loadClass", "(Ljava/lang/String;)Ljava/lang/Class;"), &[loader, name])? as Ref;
    if r == 0 { return Err(t.throw("Ljava/lang/NoClassDefFoundError;", &java_name(desc))); }
    let c = of_mirror(r);
    remember(loader, c);
    Ok(c)
}

fn array_by_desc(t: &mut Thread, loader: Ref, desc: &[u8]) -> R<&'static Class> {
    let e = &desc[1..];
    let c = if e.is_empty() { None } else if e.len() == 1 { loaded(0, e) } else { Some(find_class(t, loader, e)?) };
    match c {
        Some(e) if e.prim != b'V' => array_of(t, e),
        _ => Err(t.throw("Ljava/lang/NoClassDefFoundError;", &String::from_utf8_lossy(desc))),
    }
}

/// Класс массива с такими элементами.
pub fn array_of(t: &mut Thread, e: &'static Class) -> R<&'static Class> {
    let p = e.array.load(Acquire);
    if !p.is_null() { return Ok(unsafe { &*p }); }
    let _g = t.lock(&DEFINE);
    let p = e.array.load(Acquire);
    if !p.is_null() { return Ok(unsafe { &*p }); }
    let mut d = vec![b'['];
    d.extend(e.desc);
    let mut c = Class::blank(Box::leak(d.into_boxed_slice()));
    let obj = known().object;
    c.access = (e.access & (ACC_PUBLIC | ACC_PRIVATE | ACC_PROTECTED)) | ACC_FINAL | ACC_ABSTRACT;
    c.sup = Some(obj);
    c.elem = Some(e);
    c.shift = shift_of(e.desc[0]);
    c.vtable = obj.vtable.clone();
    c.iftable = [&b"Ljava/lang/Cloneable;"[..], b"Ljava/io/Serializable;"].iter().filter_map(|d| loaded(0, d)).collect();
    c.interfaces = c.iftable.clone();
    *c.status.get_mut() = READY;
    *c.loader.get_mut() = e.loader();
    let c: &'static Class = Box::leak(Box::new(c));
    make_mirror(t, c)?;
    remember(e.loader(), c);
    e.array.store(c as *const _ as *mut _, Release);
    Ok(c)
}

pub fn define(t: &mut Thread, f: &'static DexFile, desc: &[u8], loader: Ref) -> R<&'static Class> {
    let (index, def) = match f.find_def(desc) { Some(x) => x, None => return Err(t.throw("Ljava/lang/NoClassDefFoundError;", &java_name(desc))) };
    // предки — до замка: их загрузка может вызвать код Java
    let d = &f.dex;
    let sup = if def.superclass == NO_INDEX { None } else { Some(resolve_class(t, f, def.superclass)?) };
    let ifs = match d.type_list(def.interfaces_off) { Ok(x) => x, Err(e) => return Err(bad(t, f, e.0)) };
    let mut interfaces = vec![];
    for i in ifs { interfaces.push(resolve_class(t, f, i as u32)?); }
    if let Some(s) = sup {
        if s.is_interface() || (s.access & ACC_FINAL != 0) { return Err(t.throw("Ljava/lang/IncompatibleClassChangeError;", &format!("{} cannot extend {}", java_name(desc), s.java_name()))); }
    }
    let _g = t.lock(&DEFINE);
    if let Some(c) = loaded(loader, desc) { return Ok(c); }
    let c = match link(f, index, def, sup, interfaces, loader) { Ok(c) => c, Err(e) => return Err(bad(t, f, e)) };
    if KNOWN.get().is_some() { make_mirror(t, c)?; }
    remember(loader, c);
    Ok(c)
}

fn bad(t: &mut Thread, f: &DexFile, e: &str) -> Exc { t.throw("Ljava/lang/ClassFormatError;", &format!("{}: {e}", f.path)) }

fn link(f: &'static DexFile, index: u32, def: ClassDef, sup: Option<&'static Class>, interfaces: Vec<&'static Class>, loader: Ref) -> Result<&'static Class, &'static str> {
    let d = &f.dex;
    let data = d.class_data(&def).map_err(|e| e.0)?;
    let mut c = Box::new(Class::blank(d.type_name(def.class).map_err(|e| e.0)?));
    let me: *const Class = &*c;
    c.dex = Some(f);
    c.def = Some(def);
    c.def_index = index;
    c.access = def.access;
    c.sup = sup;
    *c.loader.get_mut() = loader;
    if let Some(s) = sup {
        c.kind = s.kind;
        c.finalizable = s.finalizable;
        c.size = s.size;
        c.refs = s.refs.clone();
        c.iftable = s.iftable.clone();
        if !c.is_interface() { c.vtable = s.vtable.clone(); }
    }
    match c.desc {
        b"Ljava/lang/Class;" => c.kind = K_CLASS,
        b"Ljava/lang/ref/Reference;" => c.kind = K_REFERENCE,
        b"Ljava/lang/ref/SoftReference;" => c.kind = K_SOFT,
        b"Ljava/lang/ref/WeakReference;" => c.kind = K_WEAK,
        b"Ljava/lang/ref/FinalizerReference;" => c.kind = K_FINALIZER,
        b"Ljava/lang/ref/PhantomReference;" => c.kind = K_PHANTOM,
        _ => {}
    }
    for &i in &interfaces {
        for &x in i.iftable.iter().chain([&i]) { if !c.iftable.iter().any(|y| std::ptr::eq(*y, x)) { c.iftable.push(x); } }
    }
    c.interfaces = interfaces;

    let field = |x: &crate::dex::Field| -> Result<Field, &'static str> {
        let id = d.field(x.id).map_err(|e| e.0)?;
        Ok(Field { class: me, name: sym_static(d.string(id.name).map_err(|e| e.0)?.0), desc: d.type_name(id.kind as u32).map_err(|e| e.0)?, access: x.access, offset: AtomicU32::new(0), id: x.id })
    };
    let mut fields: Vec<Field> = data.static_fields.iter().chain(&data.instance_fields).map(field).collect::<Result<_, _>>()?;
    // объекты: ссылки, затем поля по убыванию размера; дырки от выравнивания заполняются мелкими
    let mut order: Vec<usize> = (0..fields.len()).filter(|&i| !fields[i].is_static()).collect();
    if c.desc == b"Ljava/lang/Object;" { c.size = 0; }
    order.sort_by_key(|&i| (!fields[i].is_ref(), std::cmp::Reverse(shift_of(fields[i].desc[0]))));
    let mut gaps: Vec<(u32, u32)> = vec![];
    for i in order {
        let s = 1u32 << shift_of(fields[i].desc[0]);
        let o = if let Some(k) = gaps.iter().position(|&(a, b)| a.next_multiple_of(s) + s <= b) {
            let (a, b) = gaps.remove(k);
            let o = a.next_multiple_of(s);
            if o > a { gaps.push((a, o)); }
            if o + s < b { gaps.push((o + s, b)); }
            o
        } else {
            let o = c.size.next_multiple_of(s);
            if o > c.size { gaps.push((c.size, o)); }
            c.size = o + s;
            o
        };
        *fields[i].offset.get_mut() = o;
        if fields[i].is_ref() && o != 0 { c.refs.push(o); }
    }
    c.fields = fields;

    let mut methods = vec![];
    for m in data.direct.iter().chain(&data.virtuals) {
        let id = d.method(m.id).map_err(|e| e.0)?;
        let shorty = d.string(d.proto(id.kind as u32).map_err(|e| e.0)?.0).map_err(|e| e.0)?.0;
        let ins = shorty[1..].iter().map(|x| if matches!(x, b'J' | b'D') { 2 } else { 1 }).sum::<u16>() + (m.access & ACC_STATIC == 0) as u16;
        let (mut registers, mut tries, mut insns, mut len) = (ins, 0, std::ptr::null(), 0);
        if m.code_off != 0 {
            let h = d.code_head(m.code_off).map_err(|e| e.0)?;
            if h.ins != ins { return Err("аргументы метода"); }
            (registers, tries, insns, len) = (h.registers, h.tries, h.insns, h.len);
        }
        if loader == 0 && crate::natives::overrides(c.desc) {
            let full = format!("{}->{}{}", String::from_utf8_lossy(c.desc), String::from_utf8_lossy(d.string(id.name).map_err(|e| e.0)?.0), String::from_utf8_lossy(sym_name(f.sig(id.kind as u32))));
            // без кода метод уходит в нативный вызов
            if crate::natives::find(&full).is_some() { insns = std::ptr::null(); tries = 0; registers = ins; }
        }
        methods.push(Method {
            class: me, name: sym_static(d.string(id.name).map_err(|e| e.0)?.0), sig: f.sig(id.kind as u32), shorty, access: m.access, id: m.id, vindex: NO_INDEX, code_off: m.code_off,
            registers, ins, tries, insns, insns_len: len, native: AtomicPtr::new(std::ptr::null_mut()), proxy_of: AtomicPtr::new(std::ptr::null_mut()), jit: AtomicPtr::new(std::ptr::null_mut()), fast: AtomicU64::new(crate::jit::stub()), hot: AtomicU32::new(0), late: AtomicU32::new(0),
        });
    }
    c.methods = methods;
    let first_virtual = data.direct.len();
    link_vtable(&mut c, first_virtual);
    Ok(Box::leak(c))
}

fn link_vtable(c: &mut Class, first_virtual: usize) {
    let base = c.methods.as_mut_ptr();
    let fin = sym(b"finalize");
    if c.is_interface() { for (i, m) in c.methods[first_virtual..].iter_mut().enumerate() { m.vindex = i as u32; } return; }
    // имена предка → место; для маленьких классов дешевле перебор
    let inherited = c.vtable.len();
    let map: HashMap<(Sym, Sym), Vec<usize>> = if c.methods.len() - first_virtual > 8 {
        let mut h: HashMap<_, Vec<usize>> = HashMap::new();
        for (i, m) in c.vtable.iter().enumerate() { h.entry((m.name, m.sig)).or_default().push(i); }
        h
    } else { HashMap::new() };
    for k in first_virtual..c.methods.len() {
        // адреса методов дальше не меняются: Vec больше не растёт
        let m = unsafe { &mut *base.add(k) };
        let places: Vec<usize> = if map.is_empty() { (0..inherited).filter(|&i| c.vtable[i].name == m.name && c.vtable[i].sig == m.sig).collect() } else { map.get(&(m.name, m.sig)).cloned().unwrap_or_default() };
        for i in places {
            let o = c.vtable[i];
            // метод «для своего пакета» из чужого пакета не переопределяется
            if o.access & (ACC_PUBLIC | ACC_PROTECTED) == 0 && o.class().package() != &c.desc[..c.desc.iter().rposition(|&x| x == b'/').unwrap_or(0)] { continue; }
            m.vindex = i as u32;
            c.vtable[i] = unsafe { &*base.add(k) };
        }
        if m.vindex == NO_INDEX {
            m.vindex = c.vtable.len() as u32;
            c.vtable.push(unsafe { &*base.add(k) });
        }
        if m.name == fin && m.ins == 1 && c.sup.is_some() && m.shorty == b"V" { c.finalizable = m.insns_len > 1; }
    }
    c.vtable.shrink_to_fit();
}

/// Класс, собранный движком (java.lang.reflect.Proxy).
pub fn define_proxy(t: &mut Thread, desc: Vec<u8>, sup: &'static Class, interfaces: Vec<&'static Class>, loader: Ref, build: impl FnOnce(*const Class) -> (Vec<Field>, Vec<Method>)) -> R<&'static Class> {
    let _g = t.lock(&DEFINE);
    let mut c = Box::new(Class::blank(Box::leak(desc.into_boxed_slice())));
    let me: *const Class = &*c;
    c.access = ACC_PUBLIC | ACC_FINAL | ACC_PROXY;
    c.sup = Some(sup);
    c.size = sup.size;
    c.refs = sup.refs.clone();
    c.iftable = sup.iftable.clone();
    c.vtable = sup.vtable.clone();
    for &i in &interfaces { for &x in i.iftable.iter().chain([&i]) { if !c.iftable.iter().any(|y| std::ptr::eq(*y, x)) { c.iftable.push(x); } } }
    c.interfaces = interfaces;
    *c.loader.get_mut() = loader;
    let (f, m) = build(me);
    c.fields = f;
    c.methods = m;
    let direct = c.methods.iter().filter(|m| m.is_ctor()).count();
    link_vtable(&mut c, direct);
    let c = Box::leak(c);
    make_mirror(t, c)?;
    remember(loader, c);
    Ok(c)
}

/// Объект `java.lang.Class` вместе со статическими полями.
fn make_mirror(t: &mut Thread, c: &'static Class) -> R<()> {
    let k = known();
    let mut size = k.class.size;
    let mut refs = vec![];
    let mut st: Vec<&Field> = c.fields.iter().filter(|f| f.is_static()).collect();
    st.sort_by_key(|f| (!f.is_ref(), std::cmp::Reverse(shift_of(f.desc[0]))));
    for f in st {
        let s = 1u32 << shift_of(f.desc[0]);
        size = size.next_multiple_of(s);
        f.offset.store(size, Relaxed);
        if f.is_ref() { refs.push(size); }
        size += s;
    }
    let m = t.alloc_raw(size as usize)?;
    heap::put(m, 0, k.class.mirror());
    heap::put(m, k.c_native, c as *const Class);
    *c.static_refs.lock().unwrap() = refs;
    c.mirror.store(m, Release);
    let set = |n: &str, d: &str, v: u32| heap::put(m, k.class.field(n, d).off(), v);
    set("superClass", "Ljava/lang/Class;", if c.is_interface() { 0 } else { c.sup.map_or(0, |s| s.mirror()) });
    set("componentType", "Ljava/lang/Class;", c.elem.map_or(0, |s| s.mirror()));
    set("classLoader", "Ljava/lang/ClassLoader;", c.loader());
    set("accessFlags", "I", c.access);
    set("dexClassDefIndex", "I", c.def_index);
    set("dexTypeIndex", "I", c.def.map_or(NO_INDEX, |d| d.class));
    set("objectSize", "I", c.size);
    let p = b"\0ZBCSIJFDV".iter().position(|&x| x != 0 && x == c.prim).unwrap_or(0);
    set("primitiveType", "I", p as u32);
    Ok(())
}

pub fn bootstrap(t: &mut Thread) -> R<()> {
    let object = find_boot(t, b"Ljava/lang/Object;")?.expect("java.lang.Object");
    let class = find_boot(t, b"Ljava/lang/Class;")?.expect("java.lang.Class");
    let mut g = |d: &str| -> R<&'static Class> { Ok(find_boot(t, d.as_bytes())?.unwrap_or_else(|| panic!("{d}"))) };
    let k = Known {
        object, class,
        string: g("Ljava/lang/String;")?,
        throwable: g("Ljava/lang/Throwable;")?,
        reference: g("Ljava/lang/ref/Reference;")?,
        thread: g("Ljava/lang/Thread;")?,
        loader: g("Ljava/lang/ClassLoader;")?,
        c_native: class.field("methods", "J").off(),
        c_name: class.field("name", "Ljava/lang/String;").off(),
    };
    for d in ["Ljava/lang/Cloneable;", "Ljava/io/Serializable;"] { g(d)?; }
    let _ = KNOWN.set(k);
    // класс Class описывает сам себя: сначала ему, потом остальным
    make_mirror(t, class)?;
    heap::put(class.mirror(), 0, class.mirror());
    let mut rest = vec![];
    each_class(|c| if c.mirror() == 0 { rest.push(c) });
    // предки раньше потомков
    rest.sort_by_key(|c| { let (mut n, mut x) = (0, c.sup); while let Some(s) = x { n += 1; x = s.sup; } n });
    for c in rest { make_mirror(t, c)?; }
    let m = class.mirror();
    heap::put(m, class.field("superClass", "Ljava/lang/Class;").off(), object.mirror());
    for p in b"ZBCSIJFDV" {
        let mut c = Class::blank(Box::leak(vec![*p].into_boxed_slice()));
        c.prim = *p;
        c.access = ACC_PUBLIC | ACC_FINAL | ACC_ABSTRACT;
        *c.status.get_mut() = READY;
        let c: &'static Class = Box::leak(Box::new(c));
        make_mirror(t, c)?;
        remember(0, c);
    }
    Ok(())
}

// ---- номера DEX → классы, методы, поля ----

#[inline]
pub fn resolve_class(t: &mut Thread, f: &'static DexFile, i: u32) -> R<&'static Class> {
    let p = f.types[i as usize].load(Acquire);
    if !p.is_null() { return Ok(unsafe { &*p }); }
    let c = find_class(t, f.loader.load(Relaxed), f.dex.type_name(i).unwrap_or(b"?"))?;
    f.types[i as usize].store(c as *const _ as *mut _, Release);
    Ok(c)
}

#[inline]
pub fn resolve_method(t: &mut Thread, f: &'static DexFile, i: u32) -> R<&'static Method> {
    let p = f.methods[i as usize].load(Acquire);
    if !p.is_null() { return Ok(unsafe { &*p }); }
    let id = f.dex.method(i).unwrap();
    let c = resolve_class(t, f, id.class as u32)?;
    let (name, sig) = (sym_static(f.dex.string(id.name).unwrap().0), f.sig(id.kind as u32));
    let m = match c.find_method(name, sig).or_else(|| if c.is_interface() { known().object.own_method(name, sig).map(|m| unsafe { &*(m as *const Method) }) } else { None }) {
        Some(m) => m,
        None => return Err(t.throw("Ljava/lang/NoSuchMethodError;", &format!("No method {}{} in class {}", String::from_utf8_lossy(sym_name(name)), String::from_utf8_lossy(sym_name(sig)), c.name()))),
    };
    f.methods[i as usize].store(m as *const _ as *mut _, Release);
    Ok(m)
}

#[inline]
pub fn resolve_field(t: &mut Thread, f: &'static DexFile, i: u32) -> R<&'static Field> {
    let p = f.fields[i as usize].load(Acquire);
    if !p.is_null() { return Ok(unsafe { &*p }); }
    let id = f.dex.field(i).unwrap();
    let c = resolve_class(t, f, id.class as u32)?;
    let name = f.dex.string(id.name).unwrap().0;
    let x = match c.find_field(sym_static(name), f.dex.type_name(id.kind as u32).unwrap()) {
        Some(x) => x,
        None => return Err(t.throw("Ljava/lang/NoSuchFieldError;", &format!("No field {} in class {}", String::from_utf8_lossy(name), c.name()))),
    };
    f.fields[i as usize].store(x as *const _ as *mut _, Release);
    Ok(x)
}
