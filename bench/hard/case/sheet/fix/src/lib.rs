//! A small spreadsheet. The README holds its rules.

mod formula;

use formula::Part;
use std::collections::{BTreeMap, HashMap, HashSet};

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

/// Row and column, so that cells sort row by row.
pub(crate) type Cell = (u32, u32);

#[derive(Debug)]
enum Content {
    Number(f64),
    Text(String),
    /// None if it cannot be read.
    Formula(Option<Part>),
}

#[derive(Debug, Default)]
pub struct Sheet {
    cells: BTreeMap<Cell, Content>,
}

pub(crate) fn cell(name: &str) -> Option<Cell> {
    let letters = name.bytes().take_while(u8::is_ascii_alphabetic).count();
    let row = &name[letters..];
    let wrong = !(1..=2).contains(&letters)
        || !(1..=4).contains(&row.len())
        || row.starts_with('0')
        || !row.bytes().all(|b| b.is_ascii_digit());
    if wrong {
        return None;
    }
    let column = name[..letters].bytes().fold(0, |c, b| {
        c * 26 + u32::from(b.to_ascii_uppercase() - b'A') + 1
    });
    Some((row.parse().ok()?, column))
}

pub(crate) fn plain_number(text: &str) -> Option<f64> {
    let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    let fits = match text.split_once('.') {
        Some((whole, rest)) => digits(whole) && digits(rest),
        None => digits(text),
    };
    fits.then(|| text.parse().ok()).flatten()
}

impl Sheet {
    pub fn new() -> Self {
        Self::default()
    }

    /// Fills a cell. False if there is no such cell.
    pub fn set(&mut self, name: &str, text: &str) -> bool {
        let Some(at) = cell(name) else { return false };
        let trimmed = text.trim();
        let content = if let Some(formula) = text.strip_prefix('=') {
            Content::Formula(formula::read(formula))
        } else if trimmed.is_empty() {
            self.cells.remove(&at);
            return true;
        } else {
            let (minus, digits) = match trimmed.strip_prefix('-') {
                Some(rest) => (-1.0, rest),
                None => (1.0, trimmed),
            };
            match plain_number(digits) {
                Some(number) => Content::Number(minus * number),
                None => Content::Text(text.to_string()),
            }
        };
        self.cells.insert(at, content);
        true
    }

    /// The value of a cell.
    pub fn get(&self, name: &str) -> Value {
        cell(name)
            .and_then(|at| self.values(at).remove(&at))
            .unwrap_or(Value::Empty)
    }

    /// The filled cells of a range, row by row.
    pub(crate) fn range(&self, (a, b): (Cell, Cell)) -> impl Iterator<Item = Cell> {
        let rows = a.0.min(b.0)..=a.0.max(b.0);
        let columns = a.1.min(b.1)..=a.1.max(b.1);
        self.cells
            .range((*rows.start(), 0)..=(*rows.end(), u32::MAX))
            .map(|(at, _)| *at)
            .filter(move |at| columns.contains(&at.1))
    }

    fn needs(&self, at: Cell) -> Vec<Cell> {
        let mut cells = Vec::new();
        if let Some(Content::Formula(Some(part))) = self.cells.get(&at) {
            part.needs(self, &mut cells);
        }
        cells
    }

    /// The values of `start` and of everything it needs: Tarjan's search for circles, which
    /// finishes a cell after the cells it needs. Without recursion, as a column is long.
    fn values(&self, start: Cell) -> HashMap<Cell, Value> {
        let mut values = HashMap::new();
        let mut low: HashMap<Cell, usize> = HashMap::new();
        let mut open: Vec<Cell> = Vec::new();
        let mut waiting: HashSet<Cell> = HashSet::new();
        let mut path = vec![(start, self.needs(start), 0, 0)];
        low.insert(start, 0);
        open.push(start);
        waiting.insert(start);
        let mut count = 1;
        while let Some((at, needs, next, number)) = path.last_mut() {
            let (at, number) = (*at, *number);
            if let Some(&need) = needs.get(*next) {
                *next += 1;
                if !low.contains_key(&need) {
                    low.insert(need, count);
                    open.push(need);
                    waiting.insert(need);
                    path.push((need, self.needs(need), 0, count));
                    count += 1;
                } else if waiting.contains(&need) {
                    let least = low[&need].min(low[&at]);
                    low.insert(at, least);
                }
                continue;
            }
            let own = needs.contains(&at);
            path.pop();
            if let Some((parent, ..)) = path.last() {
                let least = low[parent].min(low[&at]);
                low.insert(*parent, least);
            }
            if low[&at] != number {
                continue;
            }
            let from = open.iter().rposition(|c| *c == at).unwrap_or(0);
            let circle = open.split_off(from);
            for c in &circle {
                waiting.remove(c);
            }
            if own || circle.len() > 1 {
                values.extend(circle.into_iter().map(|c| (c, Value::Error(Error::Cycle))));
            } else {
                let value = self.value(at, &values);
                values.insert(at, value);
            }
        }
        values
    }

    fn value(&self, at: Cell, values: &HashMap<Cell, Value>) -> Value {
        match self.cells.get(&at) {
            None => Value::Empty,
            Some(Content::Number(number)) => Value::Number(*number),
            Some(Content::Text(text)) => Value::Text(text.clone()),
            Some(Content::Formula(None)) => Value::Error(Error::Syntax),
            Some(Content::Formula(Some(part))) => match part.value(self, values) {
                Ok(number) => Value::Number(number),
                Err(error) => Value::Error(error),
            },
        }
    }
}
