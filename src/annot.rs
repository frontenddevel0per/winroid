//! Значения из DEX (`encoded_value`): начальные значения полей, аннотации, аргументы лямбд.
use crate::dex::{Bad, Cur};

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// Целое, знак распространён; char — без знака. Буква — исходный тип: B S C I J.
    Int(i64),
    Float(f32),
    Double(f64),
    Bool(bool),
    Proto(u32),
    Handle(u32),
    String(u32),
    Type(u32),
    Field(u32),
    Method(u32),
    Enum(u32),
    Array(Vec<Tagged>),
    Annotation(Annotation),
    Null,
}
/// Значение с байтом исходного типа (тип числа нужен аннотациям).
#[derive(Debug, Clone, PartialEq)]
pub struct Tagged(pub u8, pub Value);
#[derive(Debug, Clone, PartialEq)]
pub struct Annotation { pub ty: u32, pub elems: Vec<(u32, Tagged)> }

pub fn value(p: &mut Cur) -> Result<Value, Bad> { tagged(p).map(|v| v.1) }

pub fn tagged(p: &mut Cur) -> Result<Tagged, Bad> { deep(p, 0) }

fn deep(p: &mut Cur, depth: u32) -> Result<Tagged, Bad> {
    if depth > 32 { return Err(Bad("вложенность значения")); }
    let h = p.u8()?;
    let (ty, n) = (h & 31, (h >> 5) as usize + 1);
    let mut raw = |p: &mut Cur| -> Result<u64, Bad> { let mut v = 0u64; for i in 0..n { v |= (p.u8()? as u64) << (8 * i); } Ok(v) };
    let up = 64 - 8 * n as u32;
    let v = match ty {
        0x00 | 0x02 | 0x04 | 0x06 => Value::Int((raw(p)? << up) as i64 >> up),
        0x03 => Value::Int(raw(p)? as i64),
        0x10 => Value::Float(f32::from_bits((raw(p)? << up >> 32) as u32)),
        0x11 => Value::Double(f64::from_bits(raw(p)? << up)),
        0x15 => Value::Proto(raw(p)? as u32),
        0x16 => Value::Handle(raw(p)? as u32),
        0x17 => Value::String(raw(p)? as u32),
        0x18 => Value::Type(raw(p)? as u32),
        0x19 => Value::Field(raw(p)? as u32),
        0x1a => Value::Method(raw(p)? as u32),
        0x1b => Value::Enum(raw(p)? as u32),
        0x1c => { let n = p.uleb()?; let mut v = vec![]; for _ in 0..n { v.push(deep(p, depth + 1)?); } Value::Array(v) }
        0x1d => Value::Annotation(annotation_at(p, depth + 1)?),
        0x1e => Value::Null,
        0x1f => Value::Bool(n == 2),
        _ => return Err(Bad("тип значения")),
    };
    Ok(Tagged(ty, v))
}

pub fn annotation(p: &mut Cur) -> Result<Annotation, Bad> { annotation_at(p, 0) }
fn annotation_at(p: &mut Cur, depth: u32) -> Result<Annotation, Bad> {
    let (ty, n) = (p.uleb()?, p.uleb()?);
    let mut elems = vec![];
    for _ in 0..n { let k = p.uleb()?; elems.push((k, deep(p, depth)?)); }
    Ok(Annotation { ty, elems })
}
