//! Reads and calculates formulas.

use crate::{Cell, Error, Sheet, Value, cell, plain_number};
use std::collections::HashMap;

#[derive(Debug)]
pub enum Part {
    Number(f64),
    Cell(Cell),
    Minus(Box<Part>),
    Two(char, Box<Part>, Box<Part>),
    Function(Function, Vec<Argument>),
}

#[derive(Debug, Clone, Copy)]
pub enum Function {
    Sum,
    Min,
    Max,
    Count,
}

#[derive(Debug)]
pub enum Argument {
    Range(Cell, Cell),
    Part(Part),
}

#[derive(Debug, PartialEq)]
enum Token {
    Sign(char),
    Word(String),
}

pub fn read(text: &str) -> Option<Part> {
    let mut tokens = Vec::new();
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let length = rest
            .find(|c: char| !c.is_ascii_alphanumeric() && c != '.')
            .unwrap_or(rest.len());
        if first.is_whitespace() {
            rest = &rest[first.len_utf8()..];
        } else if length > 0 {
            tokens.push(Token::Word(rest[..length].to_string()));
            rest = &rest[length..];
        } else if "+-*/^(),:".contains(first) {
            tokens.push(Token::Sign(first));
            rest = &rest[1..];
        } else {
            return None;
        }
    }
    let mut reader = Reader { tokens, at: 0 };
    let part = reader.sum()?;
    (reader.at == reader.tokens.len()).then_some(part)
}

struct Reader {
    tokens: Vec<Token>,
    at: usize,
}

impl Reader {
    fn sign(&mut self, wanted: &str) -> Option<char> {
        match self.tokens.get(self.at) {
            Some(Token::Sign(c)) if wanted.contains(*c) => {
                self.at += 1;
                Some(*c)
            }
            _ => None,
        }
    }

    fn sum(&mut self) -> Option<Part> {
        let mut left = self.product()?;
        while let Some(sign) = self.sign("+-") {
            left = Part::Two(sign, left.into(), self.product()?.into());
        }
        Some(left)
    }

    fn product(&mut self) -> Option<Part> {
        let mut left = self.minus()?;
        while let Some(sign) = self.sign("*/") {
            left = Part::Two(sign, left.into(), self.minus()?.into());
        }
        Some(left)
    }

    fn minus(&mut self) -> Option<Part> {
        if self.sign("-").is_some() {
            return Some(Part::Minus(self.minus()?.into()));
        }
        let left = self.value()?;
        match self.sign("^") {
            Some(sign) => Some(Part::Two(sign, left.into(), self.minus()?.into())),
            None => Some(left),
        }
    }

    fn value(&mut self) -> Option<Part> {
        if self.sign("(").is_some() {
            let part = self.sum()?;
            return self.sign(")").map(|_| part);
        }
        let Some(Token::Word(word)) = self.tokens.get(self.at) else {
            return None;
        };
        let word = word.clone();
        self.at += 1;
        if let Some(number) = plain_number(&word) {
            return Some(Part::Number(number));
        }
        if let Some(cell) = cell(&word) {
            return Some(Part::Cell(cell));
        }
        let function = match word.to_ascii_uppercase().as_str() {
            "SUM" => Function::Sum,
            "MIN" => Function::Min,
            "MAX" => Function::Max,
            "COUNT" => Function::Count,
            _ => return None,
        };
        self.sign("(")?;
        let mut arguments = vec![self.argument()?];
        while self.sign(",").is_some() {
            arguments.push(self.argument()?);
        }
        self.sign(")")?;
        Some(Part::Function(function, arguments))
    }

    fn argument(&mut self) -> Option<Argument> {
        if let Some(Token::Word(word)) = self.tokens.get(self.at)
            && let Some(first) = cell(word)
        {
            match self.tokens.get(self.at + 1) {
                Some(Token::Sign(':')) => {
                    let Some(Token::Word(word)) = self.tokens.get(self.at + 2) else {
                        return None;
                    };
                    let last = cell(word)?;
                    self.at += 3;
                    return Some(Argument::Range(first, last));
                }
                Some(Token::Sign(',' | ')')) => {
                    self.at += 1;
                    return Some(Argument::Range(first, first));
                }
                _ => {}
            }
        }
        self.sum().map(Argument::Part)
    }
}

impl Part {
    pub fn needs(&self, sheet: &Sheet, cells: &mut Vec<Cell>) {
        match self {
            Self::Number(_) => {}
            Self::Cell(cell) => cells.push(*cell),
            Self::Minus(part) => part.needs(sheet, cells),
            Self::Two(_, left, right) => {
                left.needs(sheet, cells);
                right.needs(sheet, cells);
            }
            Self::Function(_, arguments) => {
                for argument in arguments {
                    match argument {
                        Argument::Range(a, b) => cells.extend(sheet.range((*a, *b))),
                        Argument::Part(part) => part.needs(sheet, cells),
                    }
                }
            }
        }
    }

    pub fn value(&self, sheet: &Sheet, values: &HashMap<Cell, Value>) -> Result<f64, Error> {
        let result = match self {
            Self::Number(number) => *number,
            Self::Cell(cell) => match values.get(cell) {
                None | Some(Value::Empty) => 0.0,
                Some(Value::Number(number)) => *number,
                Some(Value::Text(_)) => return Err(Error::Type),
                Some(Value::Error(error)) => return Err(*error),
            },
            Self::Minus(part) => -part.value(sheet, values)?,
            Self::Two(sign, left, right) => {
                let left = left.value(sheet, values)?;
                let right = right.value(sheet, values)?;
                match sign {
                    '+' => left + right,
                    '-' => left - right,
                    '*' => left * right,
                    '/' if right == 0.0 => return Err(Error::DivideByZero),
                    '/' => left / right,
                    _ => left.powf(right),
                }
            }
            Self::Function(function, arguments) => {
                let mut numbers = Vec::new();
                for argument in arguments {
                    match argument {
                        Argument::Part(part) => numbers.push(part.value(sheet, values)?),
                        Argument::Range(a, b) => {
                            for cell in sheet.range((*a, *b)) {
                                match values.get(&cell) {
                                    Some(Value::Number(number)) => numbers.push(*number),
                                    Some(Value::Error(error)) => return Err(*error),
                                    _ => {}
                                }
                            }
                        }
                    }
                }
                match function {
                    Function::Sum => numbers.iter().sum(),
                    Function::Count => numbers.len() as f64,
                    Function::Min => numbers.iter().copied().reduce(f64::min).unwrap_or(0.0),
                    Function::Max => numbers.iter().copied().reduce(f64::max).unwrap_or(0.0),
                }
            }
        };
        if result.is_finite() {
            Ok(result)
        } else {
            Err(Error::Type)
        }
    }
}
