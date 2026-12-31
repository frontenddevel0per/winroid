//! Полный обход DEX: каждая строка, класс, метод и инструкция.
use crate::{dex::{Bad, Dex, NO_INDEX}, insn};

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Totals {
    pub strings: u64,
    pub classes: u64,
    pub methods: u64,
    pub native: u64,
    pub insns: u64,
    pub tries: u64,
}

pub fn walk(b: &[u8]) -> Result<Totals, Bad> {
    let d = Dex::new(b)?;
    let mut t = Totals::default();
    for i in 0..d.string_count() { d.utf16(i)?; t.strings += 1; }
    for i in 0..d.type_count() { d.type_name(i)?; }
    for i in 0..d.field_count() { let f = d.field(i)?; d.type_name(f.class as u32)?; d.type_name(f.kind as u32)?; d.string(f.name)?; }
    for i in 0..d.method_count() { let m = d.method(i)?; d.type_name(m.class as u32)?; d.proto(m.kind as u32)?; d.string(m.name)?; }
    for i in 0..d.class_count() {
        let c = d.class(i)?;
        d.type_name(c.class)?;
        if c.superclass != NO_INDEX { d.type_name(c.superclass)?; }
        for x in d.type_list(c.interfaces_off)? { d.type_name(x as u32)?; }
        t.classes += 1;
        let data = d.class_data(&c)?;
        for m in data.direct.iter().chain(&data.virtuals) {
            t.methods += 1;
            if m.access & 0x100 != 0 { t.native += 1; }
            if m.code_off == 0 { continue; }
            let code = d.code(m.code_off)?;
            t.tries += code.tries.len() as u64;
            // обход по длинам обязан кончиться ровно в конце метода
            let mut at = 0;
            while at < code.insns.len() {
                at += insn::width(&code.insns, at).ok_or(Bad("неизвестная инструкция"))?;
                t.insns += 1;
            }
        }
    }
    Ok(t)
}
