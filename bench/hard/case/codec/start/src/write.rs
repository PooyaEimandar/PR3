//! Writing.

use crate::{MAGIC, VERSION, Value, checksum};

pub fn encode(value: &Value) -> Vec<u8> {
    let mut bytes = MAGIC.to_vec();
    bytes.push(VERSION);
    write(value, &mut bytes);
    let sum = checksum(&bytes);
    bytes.extend(sum.to_be_bytes());
    bytes
}

fn count(mut number: u64, bytes: &mut Vec<u8>) {
    while number > 128 {
        bytes.push(number as u8 | 128);
        number >>= 7;
    }
    bytes.push(number as u8);
}

fn write(value: &Value, bytes: &mut Vec<u8>) {
    match value {
        Value::Null => bytes.push(0),
        Value::Bool(b) => bytes.push(1 + u8::from(*b)),
        Value::Int(number) => {
            bytes.push(3);
            let double = number.unsigned_abs() * 2;
            count(if *number < 0 { double - 1 } else { double }, bytes);
        }
        Value::Text(text) => {
            bytes.push(4);
            count(text.chars().count() as u64, bytes);
            bytes.extend(text.as_bytes());
        }
        Value::List(values) => {
            bytes.push(5);
            count(values.len() as u64, bytes);
            for value in values {
                write(value, bytes);
            }
        }
        Value::Map(_) => todo!("maps"),
    }
}
