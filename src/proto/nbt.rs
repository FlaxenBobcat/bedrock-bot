//! The game's tree of named values, as it stands in packets (`Var`: numbers packed, `Fixed`: little endian) and in the
//! files of the Java edition (`Big`: big endian).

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
    Longs(Vec<i64>),
}

#[derive(Clone, Copy, PartialEq)]
pub enum Form {
    Var,
    Fixed,
    Big,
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
    let size = match form {
        Form::Var => r.varint()? as usize,
        Form::Fixed => r.lu16()?.into(),
        Form::Big => r.u16()?.into(),
    };
    Ok(String::from_utf8_lossy(r.bytes(size)?).into_owned())
}

fn int(r: &mut Reader, form: Form) -> Read<i32> {
    match form {
        Form::Var => r.zigzag32(),
        Form::Fixed => r.li32(),
        Form::Big => r.i32(),
    }
}

fn long(r: &mut Reader, form: Form) -> Read<i64> {
    match form {
        Form::Var => r.zigzag64(),
        Form::Fixed => r.li64(),
        Form::Big => r.i64(),
    }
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
        2 => Tag::Short(if form == Form::Big { r.i16()? } else { r.li16()? }),
        3 => Tag::Int(int(r, form)?),
        4 => Tag::Long(long(r, form)?),
        5 => Tag::Float(if form == Form::Big { r.f32()? } else { r.lf32()? }),
        6 => Tag::Double(if form == Form::Big { r.f64()? } else { r.lf64()? }),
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
        12 => {
            let n = size(r, form)?;
            Tag::Longs((0..n).map(|_| long(r, form)).collect::<Read<_>>()?)
        }
        _ => return Err(Broken("an unknown kind of value")),
    })
}
