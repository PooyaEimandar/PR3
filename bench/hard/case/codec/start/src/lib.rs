//! Values as bytes. The README holds the format.

mod read;
mod write;

pub use read::decode;
pub use write::encode;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Text(String),
    List(Vec<Value>),
    Map(Vec<(String, Value)>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    NotOurs,
    Version(u8),
    Short,
    Broken,
    Deep,
    Checksum,
    Extra,
}

const MAGIC: &[u8; 4] = b"PR3V";
const VERSION: u8 = 2;

fn checksum(bytes: &[u8]) -> u32 {
    bytes
        .iter()
        .fold(1, |sum, byte| sum * 31 + u32::from(*byte))
}
