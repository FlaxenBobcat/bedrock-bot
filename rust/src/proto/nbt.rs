//! The game's tree of named values, as it stands in packets (`Var`: numbers packed, `Fixed`: little endian).

use super::buf::{Broken, Read, Reader};

#[derive(Clone, Debug, PartialEq)]
pub enum Tag {
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    Bytes(Vec<u8>),
    String(String),
    List(Vec<Tag>),
    Compound(Vec<(String, Tag)>),
    Ints(Vec<i32>),
}

#[derive(Clone, Copy, PartialEq)]
pub enum Form {
    Var,
    Fixed,
}

const DEEPEST: u32 = 64;

impl Tag {
    pub fn get(&self, name: &str) -> Option<&Tag> {
        match self {
            Tag::Compound(fields) => fields.iter().find(|(n, _)| n == name).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn int(&self) -> Option<i64> {
        match *self {
            Tag::Byte(v) => Some(v.into()),
            Tag::Short(v) => Some(v.into()),
            Tag::Int(v) => Some(v.into()),
            Tag::Long(v) => Some(v),
            _ => None,
        }
    }

    pub fn text(&self) -> Option<&str> {
        match self {
            Tag::String(s) => Some(s),
            _ => None,
        }
    }

    pub fn items(&self) -> &[Tag] {
        match self {
            Tag::List(items) => items,
            _ => &[],
        }
    }
}

/// A whole tree with its (usually empty) name in front.
pub fn read(r: &mut Reader, form: Form) -> Read<Tag> {
    let kind = r.u8()?;
    if kind == 0 {
        return Ok(Tag::Compound(Vec::new()));
    }
    text(r, form)?;
    value(r, form, kind, 0)
}

fn text(r: &mut Reader, form: Form) -> Read<String> {
    let size = if form == Form::Var { r.varint()? as usize } else { r.lu16()? as usize };
    Ok(String::from_utf8_lossy(r.bytes(size)?).into_owned())
}

fn int(r: &mut Reader, form: Form) -> Read<i32> {
    if form == Form::Var { r.zigzag32() } else { r.li32() }
}

fn size(r: &mut Reader, form: Form) -> Read<usize> {
    let n = int(r, form)?.max(0) as usize;
    if n > r.left() { Err(Broken("a list is too long")) } else { Ok(n) }
}

fn value(r: &mut Reader, form: Form, kind: u8, depth: u32) -> Read<Tag> {
    if depth > DEEPEST {
        return Err(Broken("a tree is too deep"));
    }
    Ok(match kind {
        1 => Tag::Byte(r.i8()?),
        2 => Tag::Short(r.li16()?),
        3 => Tag::Int(int(r, form)?),
        4 => Tag::Long(if form == Form::Var { r.zigzag64()? } else { r.li64()? }),
        5 => Tag::Float(r.lf32()?),
        6 => Tag::Double(r.lf64()?),
        7 => {
            let n = size(r, form)?;
            Tag::Bytes(r.bytes(n)?.to_vec())
        }
        8 => Tag::String(text(r, form)?),
        9 => {
            let kind = r.u8()?;
            let n = size(r, form)?;
            if kind == 0 {
                return Ok(Tag::List(Vec::new()));
            }
            Tag::List((0..n).map(|_| value(r, form, kind, depth + 1)).collect::<Read<_>>()?)
        }
        10 => {
            let mut fields = Vec::new();
            loop {
                let kind = r.u8()?;
                if kind == 0 {
                    break Tag::Compound(fields);
                }
                fields.push((text(r, form)?, value(r, form, kind, depth + 1)?));
            }
        }
        11 => {
            let n = size(r, form)?;
            Tag::Ints((0..n).map(|_| int(r, form)).collect::<Read<_>>()?)
        }
        _ => return Err(Broken("an unknown kind of value")),
    })
}
