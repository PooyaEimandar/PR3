//! Reading.

use crate::{Error, MAGIC, MAX_DEPTH, VERSION, Value, checksum};

pub fn decode(bytes: &[u8]) -> Result<Value, Error> {
    let rest = bytes.strip_prefix(MAGIC).ok_or(Error::NotOurs)?;
    match rest.first() {
        None => return Err(Error::Short),
        Some(&VERSION) => {}
        Some(&other) => return Err(Error::Version(other)),
    }
    let mut reader = Reader { rest: &rest[1..] };
    let value = reader.value(0)?;
    let (body, _) = bytes.split_at(bytes.len() - reader.rest.len());
    let sum = checksum(body);
    if reader.take(4)? != sum.to_le_bytes() {
        return Err(Error::Checksum);
    }
    if !reader.rest.is_empty() {
        return Err(Error::Extra);
    }
    Ok(value)
}

struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, length: usize) -> Result<&'a [u8], Error> {
        let (taken, rest) = self.rest.split_at_checked(length).ok_or(Error::Short)?;
        self.rest = rest;
        Ok(taken)
    }

    fn count(&mut self) -> Result<u64, Error> {
        let mut number = 0;
        for group in 0..10 {
            let byte = self.take(1)?[0];
            // The tenth group has room for one bit.
            if (group > 0 && byte == 0) || (group == 9 && byte > 1) {
                return Err(Error::Broken);
            }
            number |= u64::from(byte & 127) << (7 * group);
            if byte < 128 {
                return Ok(number);
            }
        }
        Err(Error::Broken)
    }

    fn length(&mut self) -> Result<usize, Error> {
        let count = self.count()?;
        usize::try_from(count)
            .ok()
            .filter(|n| *n <= self.rest.len())
            .ok_or(Error::Short)
    }

    fn text(&mut self) -> Result<String, Error> {
        let length = self.length()?;
        String::from_utf8(self.take(length)?.to_vec()).map_err(|_| Error::Broken)
    }

    /// A value inside `depth` lists and maps.
    fn value(&mut self, depth: usize) -> Result<Value, Error> {
        let kind = self.take(1)?[0];
        if (kind == 5 || kind == 6) && depth == MAX_DEPTH {
            return Err(Error::Deep);
        }
        Ok(match kind {
            0 => Value::Null,
            1 => Value::Bool(false),
            2 => Value::Bool(true),
            3 => {
                let count = self.count()?;
                Value::Int((count >> 1) as i64 ^ -((count & 1) as i64))
            }
            4 => Value::Text(self.text()?),
            5 => {
                let mut values = Vec::new();
                for _ in 0..self.length()? {
                    values.push(self.value(depth + 1)?);
                }
                Value::List(values)
            }
            6 => {
                let mut entries: Vec<(String, Value)> = Vec::new();
                for _ in 0..self.length()? {
                    let key = self.text()?;
                    if entries.last().is_some_and(|(last, _)| *last >= key) {
                        return Err(Error::Broken);
                    }
                    entries.push((key, self.value(depth + 1)?));
                }
                Value::Map(entries)
            }
            _ => return Err(Error::Broken),
        })
    }
}
