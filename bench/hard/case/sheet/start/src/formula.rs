//! Reads and calculates formulas.

use crate::{Error, Sheet, Value};

pub fn evaluate(text: &str, sheet: &Sheet) -> Result<f64, Error> {
    let text: String = text.split_whitespace().collect();
    sum(&text, sheet)
}

/// Splits at the last `+` or `-`, so the left side is calculated first.
fn sum(text: &str, sheet: &Sheet) -> Result<f64, Error> {
    if let Some(at) = text.rfind(['+', '-']) {
        let left = sum(&text[..at], sheet)?;
        let right = product(&text[at + 1..], sheet)?;
        return Ok(if text[at..].starts_with('+') {
            left + right
        } else {
            left - right
        });
    }
    product(text, sheet)
}

fn product(text: &str, sheet: &Sheet) -> Result<f64, Error> {
    if let Some(at) = text.rfind(['*', '/']) {
        let left = product(&text[..at], sheet)?;
        let right = value(&text[at + 1..], sheet)?;
        return Ok(if text[at..].starts_with('*') {
            left * right
        } else {
            left / right
        });
    }
    value(text, sheet)
}

fn value(text: &str, sheet: &Sheet) -> Result<f64, Error> {
    if let Ok(number) = text.parse() {
        return Ok(number);
    }
    match sheet.get(text) {
        Value::Number(number) => Ok(number),
        Value::Empty => Ok(0.0),
        Value::Text(_) => Err(Error::Type),
        Value::Error(error) => Err(error),
    }
}
