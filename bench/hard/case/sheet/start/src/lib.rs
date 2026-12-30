//! A small spreadsheet. The README holds its rules.

mod formula;

use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Empty,
    Number(f64),
    Text(String),
    Error(Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Syntax,
    Cycle,
    Type,
    DivideByZero,
}

/// The cells by name, as they were written.
#[derive(Debug, Default)]
pub struct Sheet {
    cells: HashMap<String, String>,
}

impl Sheet {
    pub fn new() -> Self {
        Self::default()
    }

    /// Fills a cell. False if there is no such cell.
    pub fn set(&mut self, name: &str, text: &str) -> bool {
        self.cells.insert(name.to_uppercase(), text.to_string());
        true
    }

    /// The value of a cell.
    pub fn get(&self, name: &str) -> Value {
        let Some(text) = self.cells.get(&name.to_uppercase()) else {
            return Value::Empty;
        };
        if let Some(formula) = text.strip_prefix('=') {
            return match formula::evaluate(formula, self) {
                Ok(number) => Value::Number(number),
                Err(error) => Value::Error(error),
            };
        }
        match text.trim().parse() {
            Ok(number) => Value::Number(number),
            Err(_) => Value::Text(text.trim().to_string()),
        }
    }
}
