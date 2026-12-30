//! Reading.

use crate::{Error, MAGIC, VERSION, Value, checksum};

pub fn decode(bytes: &[u8]) -> Result<Value, Error> {
    if &bytes[..4] != MAGIC {
        return Err(Error::NotOurs);
    }
    if bytes[4] != VERSION {
        return Err(Error::Version(bytes[4]));
    }
    let mut reader = Reader { bytes, at: 5 };
    let value = reader.value()?;
    let sum = checksum(&bytes[..reader.at]);
    if bytes[reader.at..] != sum.to_be_bytes() {
        return Err(Error::Checksum);
    }
    Ok(value)
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn byte(&mut self) -> Result<u8, Error> {
        let byte = self.bytes.get(self.at).ok_or(Error::Short)?;
        self.at += 1;
        Ok(*byte)
    }

    fn count(&mut self) -> Result<u64, Error> {
        let mut number = 0;
        let mut shift = 0;
        loop {
            let byte = self.byte()?;
            number |= u64::from(byte & 127) << shift;
            shift += 7;
            if byte < 128 {
                return Ok(number);
            }
        }
    }

    fn value(&mut self) -> Result<Value, Error> {
        Ok(match self.byte()? {
            0 => Value::Null,
            1 => Value::Bool(false),
            2 => Value::Bool(true),
            3 => {
                let count = self.count()?;
                let half = (count / 2) as i64;
                Value::Int(if count % 2 == 1 { -half } else { half })
            }
            4 => {
                let length = self.count()? as usize;
                let text = &self.bytes[self.at..self.at + length];
                self.at += length;
                Value::Text(String::from_utf8_lossy(text).into_owned())
            }
            5 => {
                let length = self.count()? as usize;
                let mut values = Vec::with_capacity(length);
                for _ in 0..length {
                    values.push(self.value()?);
                }
                Value::List(values)
            }
            _ => return Err(Error::Broken),
        })
    }
}
