use super::{Answer, Row, Sheet, letter};
use alloc::{
    collections::{BTreeMap, BTreeSet},
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use rust_decimal::Decimal;

const RANGE: &str = "A result exceeds the supported decimal range. Use a smaller selection.";
const DISPLAY: usize = 30;
type Result<T> = core::result::Result<T, &'static str>;

/// Excel saves rounding leftovers such as 5.55E-17. They have more decimal
/// places than Decimal holds, so round them there instead of failing.
fn scientific(raw: &str) -> Option<Decimal> {
    if let Ok(value) = Decimal::from_scientific(raw) {
        return Some(value);
    }
    let (digits, exponent) = raw.split_once(['e', 'E'])?;
    let mut places = exponent.strip_prefix('-')?.parse::<u32>().ok()?;
    let mut value = Decimal::from_str_exact(digits).ok()?;
    while places > 0 && !value.is_zero() {
        let step = places.min(Decimal::MAX_SCALE);
        value = value.checked_mul(Decimal::new(1, step))?;
        places -= step;
    }
    Some(value)
}

// Decimal text is common in photo exports. Do not strip arbitrary characters
// or infer that a padded number (such as an account code) is an amount.
pub(crate) fn number(value: &str) -> Option<Decimal> {
    let raw = value.trim();
    if raw.is_empty() || raw.len() > 64 {
        return None;
    }
    let negative = raw.starts_with('(') && raw.ends_with(')');
    let raw = if negative {
        &raw[1..raw.len() - 1]
    } else {
        raw
    };
    let raw = raw.strip_prefix(['$', '£', '€', '¥']).unwrap_or(raw).trim();
    let percent = raw.ends_with('%');
    let raw = raw.strip_suffix('%').unwrap_or(raw);
    let unsigned = raw.strip_prefix(['-', '+']).unwrap_or(raw);
    if unsigned.starts_with('0') && unsigned.as_bytes().get(1).is_some_and(u8::is_ascii_digit) {
        return None;
    }
    let clean;
    let raw = if raw.contains(',') {
        let integer = unsigned.split('.').next()?;
        let mut parts = integer.split(',');
        let first = parts.next()?;
        if !(1..=3).contains(&first.len())
            || !first.bytes().all(|b| b.is_ascii_digit())
            || !integer.contains(',')
            || unsigned[integer.len()..].contains(',')
            || !parts.all(|p| p.len() == 3 && p.bytes().all(|b| b.is_ascii_digit()))
        {
            return None;
        }
        clean = raw.replace(',', "");
        clean.as_str()
    } else {
        raw
    };
    if raw.contains('_') || unsigned.is_empty() {
        return None;
    }
    let mut n = if raw.contains(['e', 'E']) {
        scientific(raw)?
    } else {
        Decimal::from_str_exact(raw).ok()?
    };
    if percent {
        n = n.checked_div(Decimal::ONE_HUNDRED)?;
    }
    if negative {
        n = n.checked_mul(Decimal::NEGATIVE_ONE)?;
    }
    Some(n)
}

fn fmt(v: Decimal) -> String {
    v.normalize().to_string()
}

pub(crate) fn words(s: &str) -> String {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|v| !v.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}
pub(crate) fn has(s: &str, phrase: &str) -> bool {
    !phrase.is_empty()
        && s.match_indices(phrase).any(|(i, v)| {
            (i == 0 || s.as_bytes()[i - 1] == b' ')
                && (i + v.len() == s.len() || s.as_bytes()[i + v.len()] == b' ')
        })
}
pub(crate) fn any(s: &str, list: &[&str]) -> bool {
    list.iter().any(|p| has(s, p))
}

pub(crate) fn identifier(header: &str) -> bool {
    any(
        &words(header),
        &[
            "id",
            "identifier",
            "code",
            "reference",
            "ref",
            "zip",
            "phone",
            "account",
            "sku",
            "serial",
            "year",
            "invoice number",
            "order number",
            "postal",
            "date",
        ],
    )
}

#[derive(Clone, Copy)]
enum Measure {
    Column(usize),
    Product(usize, usize),
    Difference(usize, usize),
    Count,
    Present(usize),
}

impl Measure {
    fn label(self, s: &Sheet) -> String {
        let h = &s.headers;
        match self {
            Self::Column(i) | Self::Present(i) => h[i].clone(),
            Self::Product(a, b) => format!("{} × {}", h[a], h[b]),
            Self::Difference(a, b) => format!("{} − {}", h[a], h[b]),
            Self::Count => "Rows".into(),
        }
    }
    fn repeated(self, sheet: &Sheet, row: &Row) -> bool {
        match self {
            Self::Count => sheet.subtotals.contains_key(&row.number),
            Self::Column(i) | Self::Present(i) => sheet.subtotal(row, i),
            Self::Product(a, b) | Self::Difference(a, b) => {
                sheet.subtotal(row, a) || sheet.subtotal(row, b)
            }
        }
    }

    fn eval(self, row: &Row) -> Result<Option<Decimal>> {
        let n = |i| number(row.get(i));
        Ok(match self {
            Self::Column(i) => n(i),
            Self::Count => Some(Decimal::ONE),
            Self::Present(i) => (!row.get(i).trim().is_empty()).then_some(Decimal::ONE),
            Self::Product(a, b) | Self::Difference(a, b) => {
                let (Some(a), Some(b)) = (n(a), n(b)) else {
                    return Ok(None);
                };
                Some(
                    if matches!(self, Self::Product(..)) {
                        a.checked_mul(b)
                    } else {
                        a.checked_sub(b)
                    }
                    .ok_or(RANGE)?,
                )
            }
        })
    }
}

#[derive(Default)]
struct Stats {
    n: usize,
    total: Decimal,
    min: Option<Decimal>,
    max: Option<Decimal>,
}
impl Stats {
    fn add(&mut self, value: Decimal) -> Result<()> {
        self.total = self.total.checked_add(value).ok_or(RANGE)?;
        self.min = Some(self.min.map_or(value, |m| m.min(value)));
        self.max = Some(self.max.map_or(value, |m| m.max(value)));
        self.n += 1;
        Ok(())
    }
    fn get(&self, op: Op) -> Option<Decimal> {
        if self.n == 0 && op != Op::Count {
            return None;
        }
        match op {
            Op::Count => Some(self.n.into()),
            Op::Min => self.min,
            Op::Max => self.max,
            Op::Sum => Some(self.total),
            Op::Mean => self.total.checked_div(self.n.into()),
        }
    }
}
#[derive(Clone, Copy, PartialEq)]
enum Op {
    Sum,
    Mean,
    Min,
    Max,
    Count,
}
impl Op {
    fn label(self) -> &'static str {
        match self {
            Self::Sum => "Total",
            Self::Mean => "Average",
            Self::Count => "Count",
            Self::Min => "Minimum",
            Self::Max => "Maximum",
        }
    }
    fn parse(s: &str) -> Option<Self> {
        if any(s, &["average", "avg", "mean"]) {
            Some(Self::Mean)
        } else if any(
            s,
            &["highest", "largest", "most", "max", "maximum", "biggest"],
        ) {
            Some(Self::Max)
        } else if any(s, &["lowest", "smallest", "min", "minimum", "least"]) {
            Some(Self::Min)
        } else if any(s, &["count", "how many", "number of"]) {
            Some(Self::Count)
        } else if any(
            s,
            &["total", "sum", "totals", "add up", "how much", "combined"],
        ) {
            Some(Self::Sum)
        } else {
            None
        }
    }
}

pub(crate) fn label(s: &str) -> String {
    s.chars().take(128).collect()
}
pub(crate) fn names(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

impl Answer {
    pub(crate) fn show(&mut self, row: Vec<String>) {
        if self.rows.len() < DISPLAY {
            self.rows.push(row);
        } else if self.rows.len() == DISPLAY
            && !self
                .notes
                .iter()
                .any(|n| n.starts_with("Showing the first"))
        {
            self.notes
                .push(format!("Showing the first {DISPLAY} results."));
        }
    }
}

pub(crate) fn field(sheet: &Sheet, text: &str) -> Result<Option<usize>> {
    let mut columns = (0..sheet.headers.len())
        .filter(|&i| has(text, &format!("column {}", letter(i).to_ascii_lowercase())));
    if let Some(i) = columns.next() {
        return if columns.next().is_none() {
            Ok(Some(i))
        } else {
            Err("More than one column matches. Use a single heading or column letter.")
        };
    }
    let mut matched = None;
    let mut longest = String::new();
    for (i, h) in sheet.headers.iter().enumerate() {
        let name = words(h);
        if has(text, &name) {
            if matched.is_some() && !has(&longest, &name) && !has(&name, &longest) {
                return Err("More than one column matches. Use a single heading or column letter.");
            }
            if name.len() > longest.len() {
                matched = Some(i);
                longest = name;
            }
        }
    }
    Ok(matched)
}

fn exact(sheet: &Sheet, names: &[&str]) -> Option<usize> {
    names
        .iter()
        .find_map(|n| sheet.headers.iter().position(|h| words(h) == *n))
}

fn choose(
    sheet: &Sheet,
    q: &str,
    previous: Option<&str>,
    numeric: &[usize],
    count: bool,
) -> Result<Measure> {
    if count {
        if let Some(i) = field(sheet, q)? {
            return Ok(Measure::Present(i));
        }
        return Ok(Measure::Count);
    }
    // An explicit product always uses the requested operands. Only portfolio
    // questions may infer quantity and price from the available headings.
    if any(q, &["multiply", "times", "multiplied by"]) {
        let operands = q
            .split_once(" times ")
            .or_else(|| q.split_once(" multiplied by "))
            .or_else(|| {
                q.split_once("multiply ").and_then(|(_, rest)| {
                    rest.split_once(" by ").or_else(|| rest.split_once(" and "))
                })
            });
        let error = "Name both columns, for example “multiply Amount by Price”.";
        let (left, right) = operands.ok_or(error)?;
        let operand = |text: &str| {
            field(sheet, text)?
                .filter(|&i| !identifier(&sheet.headers[i]))
                .ok_or(error)
        };
        return Ok(Measure::Product(operand(left)?, operand(right)?));
    }
    if any(
        q,
        &[
            "portfolio value",
            "portfolio worth",
            "total value",
            "market value",
            "holdings value",
            "value of",
            "portfolio",
        ],
    ) {
        if let Some(i) = exact(
            sheet,
            &["market value", "total value", "value", "portfolio value"],
        ) {
            return Ok(Measure::Column(i));
        }
        if let (Some(a), Some(b)) = (
            exact(
                sheet,
                &[
                    "quantity", "qty", "units", "amount", "holdings", "balance", "shares",
                ],
            ),
            exact(
                sheet,
                &[
                    "price",
                    "unit price",
                    "price usd",
                    "current price",
                    "rate",
                    "close",
                ],
            ),
        ) {
            return Ok(Measure::Product(a, b));
        }
    }
    if any(
        q,
        &["profit", "profit and loss", "p l", "loss", "net profit"],
    ) {
        if let Some(i) = exact(
            sheet,
            &[
                "net profit",
                "profit",
                "profit loss",
                "p l",
                "pnl",
                "gain loss",
            ],
        ) {
            return Ok(Measure::Column(i));
        }
        if let (Some(a), Some(b)) = (
            exact(sheet, &["revenue", "sales", "income", "proceeds"]),
            exact(sheet, &["cost", "costs", "expenses", "cost basis"]),
        ) {
            return Ok(Measure::Difference(a, b));
        }
    }
    // Questions can name a label and a measure ("which asset has the lowest price?").
    // Never pick one of two independent numeric columns simply by name length.
    let mut measures = numeric
        .iter()
        .copied()
        .filter(|&i| has(q, &words(&sheet.headers[i])))
        .collect::<Vec<_>>();
    measures.sort_by_key(|&i| core::cmp::Reverse(sheet.headers[i].len()));
    if let Some(&i) = measures.first() {
        if measures
            .iter()
            .skip(1)
            .any(|&j| !has(&words(&sheet.headers[i]), &words(&sheet.headers[j])))
        {
            return Err("Ask for one numeric measure at a time.");
        }
        return Ok(Measure::Column(i));
    }
    if let Some(i) = field(sheet, q)? {
        if identifier(&sheet.headers[i]) {
            return Err(
                "This column looks like an identifier or date. Use it for grouping or row lookup.",
            );
        }
        return Ok(Measure::Column(i));
    }
    // Carry the previous measure only for a short follow-up. Unknown named
    // measures (e.g. "total tax") must never silently reuse it.
    if !q.split_whitespace().all(|part| {
        part.parse::<usize>().is_ok()
            || matches!(
                part,
                "the"
                    | "a"
                    | "it"
                    | "its"
                    | "what"
                    | "is"
                    | "was"
                    | "how"
                    | "much"
                    | "and"
                    | "show"
                    | "calculate"
                    | "please"
                    | "me"
                    | "give"
                    | "can"
                    | "you"
                    | "minimum"
                    | "min"
                    | "maximum"
                    | "max"
                    | "mean"
                    | "average"
                    | "avg"
                    | "total"
                    | "sum"
                    | "top"
                    | "bottom"
                    | "compare"
                    | "comparison"
                    | "all"
                    | "across"
                    | "by"
                    | "each"
                    | "sheet"
                    | "sheets"
                    | "chart"
                    | "plot"
                    | "graph"
                    | "that"
                    | "this"
                    | "those"
                    | "about"
                    | "highest"
                    | "lowest"
                    | "largest"
                    | "smallest"
            )
    }) {
        return Err(
            "Name an available numeric column, or use a column letter such as “total column C”.",
        );
    }
    if let Some(last) = previous
        && let Some(i) = sheet.headers.iter().position(|s| s == last)
    {
        return Ok(Measure::Column(i));
    }
    if let [i] = numeric {
        return Ok(Measure::Column(*i));
    }
    Err("Name the measure in your question, for example “Total Amount” or “Average column C”.")
}

fn records(a: &mut Answer, s: &Sheet, rows: &[&Row], limit: usize) {
    a.headers = vec!["Row".into()];
    a.headers.extend(s.headers.iter().take(12).cloned());
    if s.headers.len() > 12 {
        a.notes
            .push("Preview includes the first 12 columns.".into());
    }
    for r in rows.iter().take(limit) {
        let mut line = vec![r.number.to_string()];
        line.extend((0..s.headers.len().min(12)).map(|i| label(r.get(i))));
        a.show(line);
    }
    if rows.len() > limit {
        a.notes
            .push(format!("Showing the first {limit} of {} rows.", rows.len()));
    }
}

fn overview(
    a: &mut Answer,
    s: &Sheet,
    rows: &[&Row],
    stats: &[Stats],
    numeric: &[usize],
) -> Result<()> {
    a.title = "Worksheet summary".into();
    a.summary = format!(
        "{} data {} · {} columns · {} numeric",
        rows.len(),
        if rows.len() == 1 { "row" } else { "rows" },
        s.headers.len(),
        numeric.len()
    );
    if numeric.is_empty() {
        records(a, s, rows, 10);
        return Ok(());
    }
    a.headers = names(&[
        "Column", "Numbers", "Total", "Average", "Minimum", "Maximum", "Blank", "Other",
    ]);
    let mut skipped = 0;
    for &i in numeric {
        let st = &stats[i];
        let repeated = rows.iter().filter(|r| s.subtotal(r, i)).count();
        let blank = rows.iter().filter(|r| s.blank(r, i)).count();
        let other = rows.len() - repeated - blank - st.n;
        a.show(vec![
            s.headers[i].clone(),
            st.n.to_string(),
            fmt(st.total),
            fmt(st.get(Op::Mean).ok_or(RANGE)?),
            fmt(st.min.ok_or(RANGE)?),
            fmt(st.max.ok_or(RANGE)?),
            blank.to_string(),
            other.to_string(),
        ]);
        skipped += other;
    }
    if skipped > 0 {
        a.notes.push(format!("Other counts {skipped} nonblank cells excluded from numeric calculations. Ask which cells were skipped to see their locations."));
    }
    if numeric.len() == 1 {
        a.metric = Some(s.headers[numeric[0]].clone());
    }
    Ok(())
}

fn filtered<'a, 'b>(s: &'a Sheet, raw: &'b str) -> Result<(&'b str, Vec<&'a Row>)> {
    let mut rows = s.rows.iter().collect::<Vec<_>>();
    let lower = raw.trim_end_matches(['?', '.']).trim();
    if let Some((main, clause)) = lower.split_once(" where ") {
        let (left, op, right) = [
            ">=",
            "<=",
            "!=",
            "=",
            ">",
            "<",
            " greater than ",
            " more than ",
            " less than ",
            " above ",
            " below ",
            " is ",
            " equals ",
        ]
        .iter()
        .find_map(|op| clause.split_once(op).map(|(l, r)| (l, *op, r)))
        .ok_or("Use a condition like “where Region = East” or “where Price > 10”.")?;
        if left.contains(['<', '>', '=']) || any(left, &["and", "or", "where"]) {
            return Err("Ask for one filter at a time.");
        }
        let left = left.trim().strip_suffix(" is").unwrap_or(left);
        let i = field(s, &words(left))?.ok_or("The filter column was not found.")?;
        let val = right.trim().trim_matches(['"', '\'']);
        if val.contains(['<', '>', '=']) || val.contains(" and ") || val.contains(" or ") {
            return Err("Ask for one filter at a time.");
        }
        let threshold = number(val);
        if threshold.is_none() && !matches!(op, "=" | "!=" | " is " | " equals ") {
            return Err("Use a number after a comparison operator.");
        }
        rows.retain(|r| {
            let cell = r.get(i).trim();
            let equal = number(cell)
                .zip(threshold)
                .map_or_else(|| cell.to_lowercase() == val, |(x, y)| x == y);
            match op {
                "=" | " is " | " equals " => equal,
                "!=" => !equal,
                _ => number(cell).zip(threshold).is_some_and(|(x, y)| match op {
                    ">" | " above " | " greater than " | " more than " => x > y,
                    ">=" => x >= y,
                    "<" | " below " | " less than " => x < y,
                    _ => x <= y,
                }),
            }
        });
        return Ok((main, rows));
    }
    if let Some((main, value)) = lower
        .rsplit_once(" for ")
        .or_else(|| lower.rsplit_once(" in "))
        && !value.starts_with("each ")
        && !value.starts_with("column ")
        && ![
            "this workbook",
            "this sheet",
            "this file",
            "the workbook",
            "the file",
            "this data",
            "this spreadsheet",
            "this table",
        ]
        .contains(&value)
        && !has(&words(value), &words(&s.name))
        && field(s, &words(value))?.is_none()
        && (Op::parse(main).is_some()
            || any(
                main,
                &[
                    "revenue",
                    "price",
                    "sales",
                    "profit",
                    "balance",
                    "portfolio",
                    "amount",
                    "show rows",
                ],
            ))
    {
        let value = value.trim().trim_matches(['"', '\'']);
        let mut matched = None;
        for i in 0..s.headers.len() {
            if rows.iter().any(|r| r.get(i).trim().to_lowercase() == value)
                && matched.replace(i).is_some()
            {
                return Err(
                    "This value occurs in multiple columns. Specify a filter with “where Column = value”.",
                );
            }
        }
        let i =
            matched.ok_or("No matching category. Specify a filter with “where Column = value”.")?;
        rows.retain(|r| r.get(i).trim().to_lowercase() == value);
        return Ok((main, rows));
    }
    if lower.contains(['>', '<', '='])
        || any(
            lower,
            &[
                "above",
                "below",
                "greater than",
                "less than",
                "over",
                "under",
                "between",
                "excluding",
            ],
        )
    {
        return Err("Use a single filter, such as “total Revenue where Price > 10”.");
    }
    // Avoid silently summing every row when a category appears outside a
    // supported filter ("total BTC revenue", "total revenue from East").
    let prompt = words(lower);
    if Op::parse(&prompt).is_some()
        && !any(
            &prompt,
            &["compare", "comparison", "across sheets", "by sheet"],
        )
    {
        let tab = words(&s.name);
        for (i, header) in s.headers.iter().enumerate() {
            if has(&prompt, &words(header)) {
                continue;
            }
            for row in &rows {
                let value = row.get(i).trim();
                if s.subtotals.contains_key(&row.number)
                    && matches!(
                        value.to_ascii_lowercase().as_str(),
                        "total" | "subtotal" | "grand total"
                    )
                {
                    continue;
                }
                if (2..=64).contains(&value.len())
                    && value.starts_with(char::is_alphabetic)
                    && has(&prompt, &words(value))
                    && !has(&tab, &words(value))
                {
                    return Err(
                        "Specify the category with a filter, such as “total Revenue where Asset = BTC”.",
                    );
                }
            }
        }
    }
    Ok((lower, rows))
}

fn add_sheet_notes(a: &mut Answer, sheet: &Sheet) {
    for note in &sheet.notes {
        if !note.starts_with("Headings from") && !note.starts_with("Skipped ") {
            a.notes.push(format!("{} · {note}", sheet.name));
        }
    }
}

fn compare_columns(a: &mut Answer, book: &[Sheet], q: &str) -> Result<()> {
    let named: Vec<_> = book
        .iter()
        .filter(|sheet| has(q, &words(&sheet.name)))
        .collect();
    let (left, right) = match (named.as_slice(), book) {
        ([left, right], _) => (*left, *right),
        ([], [left, right]) => (left, right),
        _ => return Err("Choose two worksheets or specify a numeric column to compare."),
    };
    a.title = "Comparison of column totals".into();
    a.headers = vec![
        "Measure".into(),
        left.name.clone(),
        right.name.clone(),
        "Change".into(),
    ];
    a.summary = format!("{} minus {}", right.name, left.name);
    let sum = |sheet: &Sheet, i: usize| -> Result<Option<(Decimal, usize)>> {
        let mut stats = Stats::default();
        for row in &sheet.rows {
            if !sheet.subtotal(row, i)
                && let Some(value) = number(row.get(i))
            {
                stats.add(value)?;
            }
        }
        Ok(stats.get(Op::Sum).map(|n| (n, stats.n)))
    };
    let mut skipped = 0;
    for (i, h) in left.headers.iter().enumerate() {
        if identifier(h) {
            continue;
        }
        if let Some(j) = right.headers.iter().position(|col| col == h)
            && let (Some((x, n)), Some((y, m))) = (sum(left, i)?, sum(right, j)?)
        {
            skipped += left.rows.len() - n + right.rows.len() - m;
            a.show(vec![
                h.clone(),
                fmt(x),
                fmt(y),
                fmt(y.checked_sub(x).ok_or(RANGE)?),
            ]);
        }
    }
    if a.rows.is_empty() {
        return Err("No shared numeric columns were found.");
    }
    if skipped > 0 {
        a.notes.push(format!(
            "Skipped {skipped} blank, non-numeric or subtotal cells in these measures."
        ));
    }
    for sheet in [left, right] {
        if sheet.name != a.sheet {
            add_sheet_notes(a, sheet);
        }
    }
    Ok(())
}

fn duplicates(a: &mut Answer, s: &Sheet, mut rows: Vec<&Row>, q: &str) -> Result<()> {
    let idx = field(s, q)?;
    let mut counts = BTreeMap::new();
    let photo = (s.name == "Photos" || s.name.starts_with("Photo "))
        && s.headers.first().is_some_and(|v| v == "Source")
        && s.headers.last().is_some_and(|v| v == "Review");
    let key = |r: &Row| -> Vec<usize> {
        if let Some(i) = idx {
            return vec![i];
        }
        (usize::from(photo)..r.cells.len().min(s.headers.len() - usize::from(photo))).collect()
    };
    for row in &rows {
        let mut values = key(row).into_iter().map(|i| row.get(i)).collect::<Vec<_>>();
        while values.last() == Some(&"") {
            values.pop();
        }
        if !values.is_empty() {
            counts
                .entry(values)
                .or_insert_with(Vec::new)
                .push(row.number);
        }
    }
    let matches = counts
        .values()
        .filter(|nums| nums.len() > 1)
        .collect::<Vec<_>>();
    let n: usize = matches.iter().map(|nums| nums.len()).sum();
    let ids: BTreeSet<_> = matches
        .iter()
        .flat_map(|nums| nums.iter().copied())
        .collect();
    rows.retain(|r| ids.contains(&r.number));
    a.title = idx.map_or_else(
        || "Duplicate rows".into(),
        |i| format!("Duplicate {}", s.headers[i]),
    );
    let extra = n - matches.len();
    a.summary = format!(
        "{n} rows in {} repeated {} · {extra} extra {}",
        matches.len(),
        if matches.len() == 1 {
            "group"
        } else {
            "groups"
        },
        if extra == 1 { "copy" } else { "copies" }
    );
    records(a, s, &rows, DISPLAY);

    Ok(())
}

fn missing_values(a: &mut Answer, s: &Sheet, rows: &[&Row], q: &str) -> Result<()> {
    let mut missing = 0;
    a.title = "Missing values".into();
    a.headers = names(&["Column", "Blank", "First affected rows"]);
    let idx = field(s, q)?;
    for (i, h) in s.headers.iter().enumerate() {
        if idx.is_some_and(|index| index != i) {
            continue;
        }
        let nums = rows
            .iter()
            .filter(|r| s.blank(r, i))
            .map(|r| r.number)
            .collect::<Vec<_>>();
        missing += nums.len();
        if !nums.is_empty() || idx.is_some() {
            a.show(vec![
                h.clone(),
                nums.len().to_string(),
                nums.iter()
                    .take(8)
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", "),
            ]);
        }
    }
    a.summary = format!("{missing} blank cells across {} rows", rows.len());

    Ok(())
}

fn compare_measure(
    a: &mut Answer,
    s: &Sheet,
    book: &[Sheet],
    q: &str,
    measure: Measure,
    op: Op,
    heading: String,
) -> Result<()> {
    let named = book
        .iter()
        .filter(|sheet| has(q, &words(&sheet.name)))
        .count();
    if book.len() < 2 {
        return Err("This file has one worksheet. Use “total Amount by Region” to compare groups.");
    }
    a.title = heading.clone();
    a.headers = vec!["Sheet".into(), heading, "Rows used".into()];
    let mut values = Vec::new();
    for sheet in book {
        if named >= 2 && !has(q, &words(&sheet.name)) {
            continue;
        }
        let map = |i| {
            sheet
                .headers
                .iter()
                .position(|h| h == &s.headers[i])
                .ok_or("The worksheets do not share that column name.")
        };
        let m = match measure {
            Measure::Column(i) => Measure::Column(map(i)?),
            Measure::Product(i, j) => Measure::Product(map(i)?, map(j)?),
            Measure::Difference(i, j) => Measure::Difference(map(i)?, map(j)?),
            Measure::Count => Measure::Count,
            Measure::Present(i) => Measure::Present(map(i)?),
        };
        let mut stat = Stats::default();
        for row in &sheet.rows {
            if !m.repeated(sheet, row)
                && let Some(v) = m.eval(row)?
            {
                stat.add(v)?;
            }
        }
        let value = stat
            .get(op)
            .ok_or("One of these worksheets has no matching numeric values.")?;
        values.push(value);
        a.show(vec![
            sheet.name.clone(),
            fmt(value),
            format!("{} / {}", stat.n, sheet.rows.len()),
        ]);
        if sheet.name != s.name {
            add_sheet_notes(a, sheet);
        }
    }
    a.summary = if let [v1, v2] = values.as_slice() {
        format!(
            "{} minus {} = {}",
            a.rows[1][0],
            a.rows[0][0],
            fmt(v2.checked_sub(*v1).ok_or(RANGE)?)
        )
    } else {
        format!("Compared {} sheets", values.len())
    };
    a.chart = Some(1);

    Ok(())
}

fn group_rows(
    a: &mut Answer,
    s: &Sheet,
    used: &[(&Row, Decimal)],
    label: &str,
    op: Op,
) -> Result<()> {
    let monthly = any(label, &["month", "months"]) && exact(s, &["month"]).is_none();
    let i = if monthly {
        exact(s, &["date", "transaction date", "day"])
    } else {
        field(s, label)?
    }
    .ok_or("Name a column after “by” to group the results.")?;
    let mut groups: BTreeMap<&str, Stats> = BTreeMap::new();
    for (row, value) in used {
        let raw = row.get(i).trim();
        let key = if raw.is_empty() {
            "(blank)"
        } else if monthly {
            if raw.as_bytes().get(4) != Some(&b'-') || raw.as_bytes().get(7) != Some(&b'-') {
                return Err("Monthly grouping needs an Excel date or YYYY-MM-DD.");
            }
            raw.get(..7).ok_or("Invalid date.")?
        } else {
            raw
        };
        groups.entry(key).or_default().add(*value)?;
    }
    let mut groups = groups.into_iter().collect::<Vec<_>>();
    if !monthly {
        groups.sort_by_key(|(_, st)| core::cmp::Reverse(st.get(op)));
    }
    a.headers = vec![
        if monthly {
            "Month".into()
        } else {
            s.headers[i].clone()
        },
        op.label().into(),
        "Rows".into(),
    ];
    for (group, st) in groups {
        a.show(vec![
            self::label(group),
            fmt(st.get(op).ok_or(RANGE)?),
            st.n.to_string(),
        ]);
    }
    a.chart = Some(1);
    Ok(())
}

fn report(
    a: &mut Answer,
    s: &Sheet,
    book: &[Sheet],
    raw: &str,
    previous: Option<&str>,
) -> Result<()> {
    let (request, mut rows) = filtered(s, raw)?;
    let filtered = request != raw.trim_end_matches(['?', '.']).trim();
    let q = words(request);
    let q = q.as_str();
    if filtered {
        a.notes.push(format!("{} matching rows.", rows.len()));
    }
    if rows.is_empty() {
        if Op::parse(q) == Some(Op::Count) {
            a.title = "Count".into();
            a.summary = "0 matching rows".into();
            return Ok(());
        }
        return Err("No data rows match this selection.");
    }
    let preview = any(
        q,
        &[
            "preview",
            "show rows",
            "show data",
            "first rows",
            "list rows",
            "show table",
            "read this file",
        ],
    );
    if preview && !q.starts_with("show rows containing ") {
        a.title = "Worksheet preview".into();
        a.summary = if rows.len() == 1 {
            "1 data row".into()
        } else {
            format!("{} data rows", rows.len())
        };
        records(a, s, &rows, 20);
        return Ok(());
    }
    if any(q, &["duplicate", "duplicates", "repeated", "repeats"]) {
        return duplicates(a, s, rows, q);
    }
    if any(
        q,
        &["missing", "empty", "blanks", "blank", "incomplete", "null"],
    ) {
        return missing_values(a, s, &rows, q);
    }
    if let Some(query) = ["find ", "search for ", "look up ", "show rows containing "]
        .iter()
        .find_map(|p| request.strip_prefix(p))
        && !any(
            q,
            &[
                "highest", "lowest", "average", "total", "top", "bottom", "maximum", "minimum",
            ],
        )
    {
        let search = query.trim_matches(['"', '\'']);
        rows.retain(|r| r.cells.iter().any(|c| c.to_lowercase().contains(search)));
        a.title = "Matching rows".into();
        a.summary = format!("{} rows contain “{}”", rows.len(), label(search));
        records(a, s, &rows, DISPLAY);
        return Ok(());
    }

    let mut stats = Vec::new();
    let mut numeric = Vec::new();
    for (i, header) in s.headers.iter().enumerate() {
        let mut stat = Stats::default();
        if !identifier(header) {
            for row in &rows {
                if !s.subtotal(row, i)
                    && let Some(v) = number(row.get(i))
                {
                    stat.add(v)?;
                }
            }
            if stat.n > 0 {
                numeric.push(i);
            }
        }
        stats.push(stat);
    }
    let chart = any(
        q,
        &[
            "chart",
            "plot",
            "graph",
            "visualize",
            "visualise",
            "breakdown",
        ],
    );
    let ranking = any(
        q,
        &[
            "top", "bottom", "rank", "ranked", "sort", "largest", "smallest", "highest", "lowest",
        ],
    );
    let compare = any(
        q,
        &[
            "compare",
            "comparison",
            "across sheets",
            "by sheet",
            "each sheet",
            "all sheets",
        ],
    );
    let group = if ranking || compare || any(q, &["multiply", "multiplied by"]) {
        None
    } else {
        [" by ", " per ", " for each ", " grouped on "]
            .iter()
            .find_map(|sep| q.split_once(sep))
    };
    let op = Op::parse(q);
    let special = any(
        q,
        &[
            "profit",
            "loss",
            "portfolio",
            "market value",
            "total value",
            "value of",
            "multiply",
            "times",
            "multiplied by",
            "p l",
        ],
    );
    if op.is_none() && !chart && !ranking && !compare && !special && group.is_none() {
        if !any(
            q,
            &[
                "analyze",
                "analyse",
                "analysis",
                "summary",
                "summarize",
                "summarise",
                "overview",
                "insights",
                "stats",
                "statistics",
                "describe",
                "report",
                "read",
                "check",
                "review",
                "explore",
                "tell me",
                "what is in",
                "sheet",
                "sheets",
                "columns",
                "workbook",
                "excel",
                "data",
            ],
        ) {
            return Err(
                "Try a summary, a total by column, a ranking, duplicates, missing values or a row search.",
            );
        }
        return overview(a, s, &rows, &stats, &numeric);
    }
    if compare
        && op.is_none()
        && !special
        && field(s, q)?.is_none()
        && (previous.is_none() || book.iter().filter(|tab| has(q, &words(&tab.name))).count() == 2)
    {
        if filtered {
            return Err("Use a single sheet for a filtered question.");
        }
        return compare_columns(a, book, q);
    }
    let op = op.unwrap_or(Op::Sum);
    let target = group.map_or(q, |(left, _)| left);
    let measure = choose(s, target, previous, &numeric, op == Op::Count)?;
    let name = measure.label(s);
    if let Measure::Column(i) = measure {
        a.metric = Some(s.headers[i].clone());
    }
    let heading = if matches!(measure, Measure::Count) {
        "Row count".to_string()
    } else {
        format!("{} · {name}", op.label())
    };
    if compare {
        if filtered {
            return Err("Compare sheets without a filter, or use the filter on a single sheet.");
        }
        return compare_measure(a, s, book, q, measure, op, heading);
    }
    rows.retain(|r| !measure.repeated(s, r));
    let mut used = Vec::new();
    let mut stat = Stats::default();
    for row in &rows {
        if let Some(v) = measure.eval(row)? {
            stat.add(v)?;
            used.push((*row, v));
        }
    }
    let result = stat.get(op).ok_or(
        "No usable numbers found in this column. Check the headings and saved formula results.",
    )?;
    if used.len() < rows.len() {
        a.notes.push(format!(
            "{} blank or non-numeric rows excluded.",
            rows.len() - used.len()
        ));
    }
    if let Measure::Column(i) = measure
        && rows.iter().any(|r| r.get(i).trim_end().ends_with('%'))
    {
        a.notes
            .push("Percentages are calculated as fractions (25% = 0.25).".into());
    }
    a.title = heading;
    a.summary = format!("{} · {} of {} rows", fmt(result), stat.n, rows.len());
    let key_col = exact(
        s,
        &[
            "asset", "symbol", "ticker", "product", "name", "customer", "category",
        ],
    )
    .or_else(|| {
        s.headers.iter().enumerate().position(|(i, _)| {
            !numeric.contains(&i) && !matches!(measure,Measure::Column(j) if i==j)
        })
    });
    if let Some((_, label)) = group {
        return group_rows(a, s, &used, label, op);
    }
    if ranking || chart || special || matches!(op, Op::Max | Op::Min) {
        let low = any(
            q,
            &[
                "lowest",
                "bottom",
                "smallest",
                "ascending",
                "minimum",
                "min",
            ],
        );
        used.sort_by(|a, b| if low { a.1.cmp(&b.1) } else { b.1.cmp(&a.1) });
        let n = q
            .split_whitespace()
            .skip_while(|w| !matches!(*w, "top" | "bottom"))
            .nth(1)
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(if matches!(op, Op::Max | Op::Min) {
                1
            } else {
                10
            })
            .clamp(1, DISPLAY);
        a.headers = vec![
            key_col.map_or_else(|| "Source".into(), |i| s.headers[i].clone()),
            name,
            "Row".into(),
        ];
        for (row, value) in used.iter().take(n) {
            a.show(vec![
                key_col.map_or_else(|| format!("Row {}", row.number), |i| label(row.get(i))),
                fmt(*value),
                row.number.to_string(),
            ]);
        }
        a.chart = Some(1);
        if n < used.len() {
            a.notes.push(format!(
                "Showing {} {n} of {}.",
                if low { "bottom" } else { "top" },
                used.len()
            ));
        }
    } else if op != Op::Count {
        a.headers = names(&["Measure", "Value"]);
        for kind in [Op::Sum, Op::Mean, Op::Min, Op::Max] {
            a.show(vec![kind.label().into(), fmt(stat.get(kind).ok_or(RANGE)?)]);
        }
    }
    Ok(())
}

/// Each question is evaluated against the source rows. Only the selected sheet
/// and last column name carry over to follow-ups.
pub fn analyze(
    book: &[Sheet],
    question: &str,
    selected: Option<&str>,
    previous: Option<&str>,
) -> Result<Answer> {
    if question.len() > 2048 {
        return Err("Shorten the question to 2,048 bytes.");
    }
    let raw = question.trim().to_lowercase();
    let q = words(&raw);
    // Filter values may coincide with another worksheet name. In comparisons
    // keep the user's selected tab when it is one of the tabs being compared.
    let scope = words(
        raw.split_once(" where ")
            .map_or(raw.as_str(), |(main, _)| main),
    );
    let compare = any(
        &q,
        &[
            "compare",
            "comparison",
            "across sheets",
            "by sheet",
            "each sheet",
            "all sheets",
        ],
    );
    let current = selected
        .map(|name| {
            book.iter()
                .find(|s| s.name == name)
                .ok_or("Selected worksheet not found.")
        })
        .transpose()?;
    let literal = super::review::edit_command(question.trim()).is_some()
        || ["find ", "search for ", "look up ", "show rows containing "]
            .iter()
            .any(|p| raw.starts_with(p));
    let sheet = book
        .iter()
        .filter(|s| {
            !literal && (selected.is_none() || q != "summary") && has(&scope, &words(&s.name))
        })
        .max_by_key(|s| (compare && Some(s.name.as_str()) == selected, s.name.len()))
        .or(current)
        .or_else(|| book.iter().find(|s| !s.rows.is_empty()))
        .or_else(|| book.first())
        .ok_or("No worksheets found.")?;
    let mut a = Answer {
        sheets: book.iter().map(|s| s.name.clone()).collect(),
        sheet: sheet.name.clone(),
        columns: sheet.headers.clone(),
        row_count: sheet.rows.len(),
        title: String::new(),
        summary: String::new(),
        headers: Vec::new(),
        rows: Vec::new(),
        notes: sheet.notes.clone(),
        metric: None,
        chart: None,
        edits: Vec::new(),
        unchanged: Vec::new(),
    };
    let result = if let Some(review) = crate::review::respond(&mut a, sheet, question.trim(), &q) {
        review
    } else {
        let switched = current.is_some_and(|s| s.name != sheet.name);
        report(
            &mut a,
            sheet,
            book,
            &raw,
            if switched { None } else { previous },
        )
    };
    if let Err(reason) = result {
        a.title = "Check the question".into();
        a.summary = reason.into();
        a.unchanged.clear();
        a.headers.clear();
        a.rows.clear();
        a.chart = None;
        a.metric = None;
    }
    Ok(a)
}
