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
/// The most values a tree may hold, not counting lists of numbers, which are kept packed. Unpacked, an empty one takes
/// dozens of times the room it takes in a file.
const MOST_VALUES: usize = 2_000_000;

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

    /// The entries of a list of anything but numbers.
    pub fn items(&self) -> &[Tag] {
        match self {
            Tag::List(items) => items,
            _ => &[],
        }
    }

    /// The numbers in a list or an array of whole ones.
    pub fn numbers(&self) -> Vec<i64> {
        match self {
            Tag::Bytes(all) => all.iter().map(|&n| i64::from(n as i8)).collect(),
            Tag::Ints(all) => all.iter().map(|&n| n.into()).collect(),
            Tag::Longs(all) => all.clone(),
            _ => Vec::new(),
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
    value(r, form, kind, 0, &mut { MOST_VALUES })
}

fn spend(left: &mut usize, values: usize) -> Read<()> {
    *left = left.checked_sub(values).ok_or(Broken("a tree holds too much"))?;
    Ok(())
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

fn short(r: &mut Reader, form: Form) -> Read<i16> {
    if form == Form::Big { r.i16() } else { r.li16() }
}

fn value(r: &mut Reader, form: Form, kind: u8, depth: u32, left: &mut usize) -> Read<Tag> {
    if depth > DEEPEST {
        return Err(Broken("a tree is too deep"));
    }
    Ok(match kind {
        1 => Tag::Byte(r.i8()?),
        2 => Tag::Short(short(r, form)?),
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
            match kind {
                0 => Tag::List(Vec::new()),
                // Numbers are kept packed, as in the arrays. A plan can be a list of millions of them.
                1 => Tag::Bytes(r.bytes(n)?.to_vec()),
                2 => Tag::Ints((0..n).map(|_| short(r, form).map(i32::from)).collect::<Read<_>>()?),
                3 => Tag::Ints((0..n).map(|_| int(r, form)).collect::<Read<_>>()?),
                4 => Tag::Longs((0..n).map(|_| long(r, form)).collect::<Read<_>>()?),
                _ => {
                    spend(left, n)?;
                    Tag::List((0..n).map(|_| value(r, form, kind, depth + 1, left)).collect::<Read<_>>()?)
                }
            }
        }
        10 => {
            let mut fields = Vec::new();
            loop {
                let kind = r.u8()?;
                if kind == 0 {
                    break Tag::Compound(fields);
                }
                spend(left, 1)?;
                fields.push((text(r, form)?, value(r, form, kind, depth + 1, left)?));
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A tree with one list in it: of what kind, how long, and what's in it.
    fn list(kind: u8, count: u32, body: &[u8]) -> Vec<u8> {
        let mut bytes = vec![10, 0, 0, 9, 0, 1, b'a', kind];
        bytes.extend(count.to_be_bytes());
        bytes.extend(body);
        bytes.push(0);
        bytes
    }

    fn read_big(bytes: &[u8]) -> Read<Tag> {
        read(&mut Reader::new(bytes), Form::Big)
    }

    #[test]
    fn lists_of_numbers_are_kept_packed() {
        let bytes = read_big(&list(1, 3, &[1, 2, 255])).unwrap();
        assert_eq!(bytes.get("a"), Some(&Tag::Bytes(vec![1, 2, 255])));
        assert_eq!(bytes.get("a").unwrap().numbers(), [1, 2, -1]);
        let ints = read_big(&list(3, 2, &[0, 0, 0, 7, 255, 255, 255, 255])).unwrap();
        assert_eq!(ints.get("a"), Some(&Tag::Ints(vec![7, -1])));
    }

    #[test]
    fn a_small_file_cannot_ask_for_a_huge_tree() {
        // Millions of empty compounds, each one byte in the file.
        let count = MOST_VALUES + 1;
        let bytes = list(10, count as u32, &vec![0; count]);
        assert!(matches!(read_big(&bytes), Err(Broken("a tree holds too much"))));
    }
}
