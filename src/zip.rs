//! Чтение ZIP (jar, apk). Несжатый файл отдаётся прямо из отображения — его память общая у всех процессов.
use crate::os;
use std::{collections::HashMap, fs::File};

#[derive(Clone, Copy, Debug)]
pub struct Entry {
    pub method: u16,
    pub crc: u32,
    pub packed: u32,
    pub size: u32,
    /// Смещение локального заголовка.
    pub head: u32,
    pub time: u32,
    /// Смещение записи в оглавлении.
    pub cen: u32,
}
pub struct Zip {
    pub b: &'static [u8],
    pub path: String,
    pub entries: Vec<(&'static [u8], Entry)>,
    index: HashMap<&'static [u8], usize>,
}

fn u16_(b: &[u8], o: usize) -> Option<u16> { Some(u16::from_le_bytes(b.get(o..o + 2)?.try_into().ok()?)) }
fn u32_(b: &[u8], o: usize) -> Option<u32> { Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?)) }

/// Куда складывать распакованные DEX: рядом с системой, одни на всех клиентов.
pub static CACHE: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
impl Zip {
    pub fn open(path: &str) -> Result<Zip, String> {
        let f = File::open(path).map_err(|e| format!("{path}: {e}"))?;
        let b = os::map_file(&f).map_err(|e| format!("{path}: {e}"))?;
        Zip::parse(b, path).ok_or_else(|| format!("{path}: повреждённый архив"))
    }
    /// Архив целиком в памяти (остаётся в ней до конца работы).
    pub fn of(b: Vec<u8>, name: &str) -> Result<Zip, String> { Zip::parse(Box::leak(b.into_boxed_slice()), name).ok_or_else(|| format!("{name}: повреждённый архив")) }
    fn parse(b: &'static [u8], path: &str) -> Option<Zip> {
        let from = b.len().saturating_sub(65557);
        let end = (from..b.len().checked_sub(21)?).rev().find(|&i| b[i..].starts_with(b"PK\x05\x06"))?;
        let (n, mut at) = (u16_(b, end + 10)?, u32_(b, end + 16)? as usize);
        let mut entries = Vec::with_capacity(n as usize);
        for _ in 0..n {
            if !b.get(at..)?.starts_with(b"PK\x01\x02") { return None; }
            let (nl, xl, cl) = (u16_(b, at + 28)? as usize, u16_(b, at + 30)? as usize, u16_(b, at + 32)? as usize);
            let e = Entry { method: u16_(b, at + 10)?, time: u32_(b, at + 12)?, crc: u32_(b, at + 16)?, packed: u32_(b, at + 20)?, size: u32_(b, at + 24)?, head: u32_(b, at + 42)?, cen: at as u32 };
            entries.push((b.get(at + 46..at + 46 + nl)?, e));
            at += 46 + nl + xl + cl;
        }
        let index = entries.iter().enumerate().map(|(i, (n, _))| (*n, i)).collect();
        Some(Zip { b, path: path.into(), entries, index })
    }
    /// (флаги, доп. поля, комментарий)
    pub fn more(&self, e: &Entry) -> (u16, &'static [u8], &'static [u8]) {
        let (b, at) = (self.b, e.cen as usize);
        let g = |o| u16_(b, at + o).unwrap_or(0) as usize;
        let (n, x, c) = (g(28), g(30), g(32));
        (g(8) as u16, b.get(at + 46 + n..at + 46 + n + x).unwrap_or(&[]), b.get(at + 46 + n + x..at + 46 + n + x + c).unwrap_or(&[]))
    }
    pub fn find_index(&self, name: &[u8]) -> Option<usize> { self.index.get(name).copied() }
    pub fn find(&self, name: &str) -> Option<Entry> { self.index.get(name.as_bytes()).map(|&i| self.entries[i].1) }
    /// Байты в архиве как есть (сжатые, если `method` не 0).
    pub fn raw(&self, e: &Entry) -> Option<&'static [u8]> {
        let h = e.head as usize;
        if !self.b.get(h..)?.starts_with(b"PK\x03\x04") { return None; }
        let at = h + 30 + u16_(self.b, h + 26)? as usize + u16_(self.b, h + 28)? as usize;
        self.b.get(at..at + e.packed as usize)
    }
    pub fn read(&self, e: &Entry) -> Result<Vec<u8>, String> {
        let r = self.raw(e).ok_or_else(|| format!("{}: повреждённый архив", self.path))?;
        match e.method {
            0 => Ok(r.to_vec()),
            8 => miniz_oxide::inflate::decompress_to_vec_with_limit(r, e.size as usize).map_err(|x| format!("{}: {x}", self.path)),
            m => Err(format!("{}: сжатие {m}", self.path)),
        }
    }
    /// Навсегда доступные байты в памяти: ресурсы приложения на диск не попадают.
    pub fn keep(&self, e: &Entry) -> Result<&'static [u8], String> {
        if e.method == 0 { return self.raw(e).ok_or_else(|| "повреждённый архив".into()); }
        Ok(Box::leak(self.read(e)?.into_boxed_slice()))
    }
    /// Навсегда доступные байты. Сжатый DEX один раз распаковывается в кэш и дальше отображается оттуда.
    pub fn data(&self, e: &Entry) -> Result<&'static [u8], String> {
        if e.method == 0 {
            let r = self.raw(e).ok_or("повреждённый архив")?;
            if r.as_ptr() as usize % 4 == 0 { return Ok(r); }
        }
        let dir = CACHE.get().cloned().or_else(|| std::env::var_os("WR_DEX_CACHE").map(Into::into)).unwrap_or_else(|| std::env::temp_dir().join("winroid-dex"));
        // имя — отпечаток содержимого: CRC подделать легко, и чужой DEX подменил бы этот
        let raw = self.raw(e).ok_or("повреждённый архив")?;
        let mut h = [0u8; 32];
        unsafe { boring_sys::SHA256(raw.as_ptr(), raw.len(), h.as_mut_ptr()); }
        let id: String = h.iter().map(|b| format!("{b:02x}")).collect();
        let p = dir.join(format!("{id}-{}-{}.dex", e.method, e.size));
        if std::fs::metadata(&p).map(|m| m.len()).ok() != Some(e.size as u64) {
            let b = self.read(e)?;
            if b.len() != e.size as usize || crate::natives::zip::crc32(0, &b) != e.crc { return Err(format!("{}: не сходится CRC", self.path)); }
            let tmp = dir.join(format!("{id}.{}.tmp", std::process::id())); let _ = std::fs::create_dir_all(&dir);
            // в песочнице общая папка только для чтения: чужой DEX (приложение скачало его само) остаётся в памяти
            if std::fs::write(&tmp, &b).and_then(|_| std::fs::rename(&tmp, &p)).is_err() { return Ok(Box::leak(b.into_boxed_slice())) }
        }
        os::map_file(&File::open(&p).map_err(|x| x.to_string())?).map_err(|x| x.to_string())
    }
}
