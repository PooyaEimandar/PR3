//! Writing.

use crate::{MAGIC, VERSION, Value, checksum};
use std::collections::BTreeMap;

pub fn encode(value: &Value) -> Vec<u8> {
    let mut bytes = MAGIC.to_vec();
    bytes.push(VERSION);
    write(value, &mut bytes);
    let sum = checksum(&bytes);
    bytes.extend(sum.to_le_bytes());
    bytes
}

fn count(mut number: u64, bytes: &mut Vec<u8>) {
    while number > 127 {
        bytes.push(number as u8 | 128);
        number >>= 7;
    }
    bytes.push(number as u8);
}

fn text(text: &str, bytes: &mut Vec<u8>) {
    count(text.len() as u64, bytes);
    bytes.extend(text.as_bytes());
}

fn write(value: &Value, bytes: &mut Vec<u8>) {
    match value {
        Value::Null => bytes.push(0),
        Value::Bool(b) => bytes.push(1 + u8::from(*b)),
        Value::Int(number) => {
            bytes.push(3);
            count(((number << 1) ^ (number >> 63)) as u64, bytes);
        }
        Value::Text(t) => {
            bytes.push(4);
            text(t, bytes);
        }
        Value::List(values) => {
            bytes.push(5);
            count(values.len() as u64, bytes);
            for value in values {
                write(value, bytes);
            }
        }
        Value::Map(entries) => {
            bytes.push(6);
            let entries: BTreeMap<&str, &Value> =
                entries.iter().map(|(k, v)| (k.as_str(), v)).collect();
            count(entries.len() as u64, bytes);
            for (key, value) in entries {
                text(key, bytes);
                write(value, bytes);
            }
        }
    }
}
