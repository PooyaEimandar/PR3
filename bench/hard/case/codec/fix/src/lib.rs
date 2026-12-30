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
/// Lists and maps inside each other.
const MAX_DEPTH: usize = 64;

fn checksum(bytes: &[u8]) -> u32 {
    bytes.iter().fold(1, |sum: u32, byte| {
        sum.wrapping_mul(31).wrapping_add(u32::from(*byte))
    })
}
