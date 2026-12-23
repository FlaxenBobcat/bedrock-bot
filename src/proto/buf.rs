//! Reading and writing the numbers and texts that packets are made of.

#[derive(Debug)]
pub struct Broken(pub &'static str);

impl std::fmt::Display for Broken {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "broken packet: {}", self.0)
    }
}
impl std::error::Error for Broken {}

pub type Read<T> = Result<T, Broken>;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Pos {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

pub const fn pos(x: i32, y: i32, z: i32) -> Pos {
    Pos { x, y, z }
}

pub const fn vec3(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3 { x, y, z }
}

pub struct Reader<'a> {
    left: &'a [u8],
}

macro_rules! fixed {
    ($($name:ident $type:ty, $from:ident;)*) => {$(
        pub fn $name(&mut self) -> Read<$type> {
            const N: usize = size_of::<$type>();
            let (now, rest) = self.left.split_first_chunk::<N>().ok_or(Broken("it ends too early"))?;
            self.left = rest;
            Ok(<$type>::$from(*now))
        }
    )*};
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Reader { left: bytes }
    }

    pub fn left(&self) -> usize {
        self.left.len()
    }

    fixed! {
        u8 u8, from_le_bytes;
        i8 i8, from_le_bytes;
        lu16 u16, from_le_bytes;
        li16 i16, from_le_bytes;
        lu32 u32, from_le_bytes;
        li32 i32, from_le_bytes;
        u16 u16, from_be_bytes;
        i16 i16, from_be_bytes;
        i32 i32, from_be_bytes;
        i64 i64, from_be_bytes;
        f32 f32, from_be_bytes;
        f64 f64, from_be_bytes;
        lu64 u64, from_le_bytes;
        li64 i64, from_le_bytes;
        lf32 f32, from_le_bytes;
        lf64 f64, from_le_bytes;
    }

    pub fn bytes(&mut self, count: usize) -> Read<&'a [u8]> {
        if count > self.left.len() {
            return Err(Broken("it ends too early"));
        }
        let (now, rest) = self.left.split_at(count);
        self.left = rest;
        Ok(now)
    }

    pub fn bool(&mut self) -> Read<bool> {
        Ok(self.u8()? != 0)
    }

    pub fn varint64(&mut self) -> Read<u64> {
        let mut value = 0u64;
        for shift in (0..70).step_by(7) {
            let byte = self.u8()?;
            value |= u64::from(byte & 0x7f).checked_shl(shift).unwrap_or(0);
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(Broken("a number is too long"))
    }

    pub fn varint(&mut self) -> Read<u32> {
        Ok(self.varint64()? as u32)
    }

    pub fn zigzag32(&mut self) -> Read<i32> {
        let n = self.varint()?;
        Ok((n >> 1) as i32 ^ -((n & 1) as i32))
    }

    pub fn zigzag64(&mut self) -> Read<i64> {
        let n = self.varint64()?;
        Ok((n >> 1) as i64 ^ -((n & 1) as i64))
    }

    /// How many things follow. Each takes at least one byte, so more than are left can't be true.
    pub fn count(&mut self) -> Read<usize> {
        let n = self.varint()? as usize;
        if n > self.left.len() { Err(Broken("a list is too long")) } else { Ok(n) }
    }

    pub fn sized(&mut self) -> Read<&'a [u8]> {
        let n = self.varint()? as usize;
        self.bytes(n)
    }

    pub fn string(&mut self) -> Read<String> {
        Ok(String::from_utf8_lossy(self.sized()?).into_owned())
    }

    pub fn skip_string(&mut self) -> Read<()> {
        self.sized().map(|_| ())
    }

    pub fn vec3(&mut self) -> Read<Vec3> {
        Ok(vec3(self.lf32()?.into(), self.lf32()?.into(), self.lf32()?.into()))
    }

    pub fn pos(&mut self) -> Read<Pos> {
        Ok(pos(self.zigzag32()?, self.zigzag32()?, self.zigzag32()?))
    }

    pub fn option<T>(&mut self, read: impl FnOnce(&mut Self) -> Read<T>) -> Read<Option<T>> {
        if self.bool()? { read(self).map(Some) } else { Ok(None) }
    }

    pub fn list<T>(&mut self, mut read: impl FnMut(&mut Self) -> Read<T>) -> Read<Vec<T>> {
        let n = self.count()?;
        (0..n).map(|_| read(self)).collect()
    }
}

#[derive(Default)]
pub struct Writer {
    pub out: Vec<u8>,
}

impl Writer {
    pub fn packet(id: u32) -> Self {
        let mut w = Writer { out: Vec::with_capacity(64) };
        w.varint(id);
        w
    }

    pub fn bytes(&mut self, bytes: &[u8]) -> &mut Self {
        self.out.extend_from_slice(bytes);
        self
    }

    pub fn u8(&mut self, v: u8) -> &mut Self {
        self.out.push(v);
        self
    }

    pub fn bool(&mut self, v: bool) -> &mut Self {
        self.u8(v.into())
    }

    pub fn lf32(&mut self, v: f64) -> &mut Self {
        self.bytes(&(v as f32).to_le_bytes())
    }

    pub fn varint64(&mut self, mut v: u64) -> &mut Self {
        while v >= 0x80 {
            self.out.push(v as u8 | 0x80);
            v >>= 7;
        }
        self.u8(v as u8)
    }

    pub fn varint(&mut self, v: u32) -> &mut Self {
        self.varint64(v.into())
    }

    pub fn zigzag32(&mut self, v: i32) -> &mut Self {
        self.varint(((v << 1) ^ (v >> 31)) as u32)
    }

    pub fn zigzag64(&mut self, v: i64) -> &mut Self {
        self.varint64(((v << 1) ^ (v >> 63)) as u64)
    }

    pub fn sized(&mut self, bytes: &[u8]) -> &mut Self {
        self.varint(bytes.len() as u32).bytes(bytes)
    }

    pub fn string(&mut self, text: &str) -> &mut Self {
        self.sized(text.as_bytes())
    }

    pub fn vec3(&mut self, v: Vec3) -> &mut Self {
        self.lf32(v.x).lf32(v.y).lf32(v.z)
    }

    pub fn pos(&mut self, p: Pos) -> &mut Self {
        self.zigzag32(p.x).zigzag32(p.y).zigzag32(p.z)
    }
}
