//! Evidence for a review is computed over the sheet independently of model sampling.
use super::{
    Answer, Sheet,
    analysis::{any, field, has, identifier, label, names, number},
    letter,
};
use alloc::{collections::BTreeMap, format, string::String, vec, vec::Vec};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Edit {
    pub sheet: String,
    pub cell: String,
    pub before: String,
    pub value: String,
    /// Only independently re-derived, local formula proposals may set this.
    #[serde(default, skip_serializing_if = "core::ops::Not::not")]
    pub formula: bool,
}

pub(crate) fn address(text: &str) -> Option<(usize, u32)> {
    let t = text.as_bytes();
    let split = t.iter().position(u8::is_ascii_digit)?;
    if !(1..=2).contains(&split)
        || t[split] == b'0'
        || !t[..split].iter().all(u8::is_ascii_alphabetic)
        || !t[split..].iter().all(u8::is_ascii_digit)
    {
        return None;
    }
    let index = t[..split].iter().fold(0usize, |n, c| {
        n * 26 + usize::from(c.to_ascii_uppercase() - b'A' + 1)
    }) - 1;
    let row = text[split..].parse::<u32>().ok()?;
    (index < super::MAX_COLUMNS && row <= 1_048_576).then_some((index, row))
}

impl Sheet {
    pub(crate) fn data_cell(&self, cell: &str) -> Result<(usize, u32, &str), &'static str> {
        let (col, row) = address(cell).ok_or("Use a cell address such as C5.")?;
        let record = self
            .rows
            .iter()
            .find(|r| r.number == row)
            .filter(|_| col < self.headers.len())
            .ok_or("Choose a data cell inside this table.")?;
        if self.formula(row, col).is_some() {
            return Err(
                "This cell contains a formula. Change its inputs instead. The formula will be preserved.",
            );
        }
        Ok((col, row, record.get(col)))
    }
}

fn plan(a: &mut Answer, s: &Sheet, raw: &str) -> Result<(), &'static str> {
    let mut edits = Vec::new();
    let mut addressed = Vec::new();
    for command in raw
        .split([';', '\n'])
        .map(str::trim)
        .filter(|c| !c.is_empty())
    {
        let lower = command.to_ascii_lowercase();
        let start = [
            "set ", "change ", "replace ", "update ", "correct ", "fix ", "clear ",
        ]
        .iter()
        .find_map(|pre| lower.strip_prefix(pre))
        .unwrap_or(&lower);
        let start = start.strip_prefix("cell ").unwrap_or(start);
        let end = start.find([' ', '=']).unwrap_or(start.len());
        let cell = start[..end].to_ascii_uppercase();
        let (col, row, before) = s.data_cell(&cell)?;
        let tail = start[end..].trim_start();
        let value = if lower.starts_with("clear ") && tail.is_empty() {
            ""
        } else {
            let rest = ["to ", "with ", "="]
                .iter()
                .find_map(|pre| tail.strip_prefix(pre))
                .ok_or("Specify a new value, for example “Set C5 to 12.5”.")?
                .trim_start();
            if any(
                rest,
                &[
                    "and export",
                    "then export",
                    "and save",
                    "then save",
                    "and download",
                    "then download",
                ],
            ) {
                return Err(
                    "Preview the cell change first, then ask to export the revised file separately.",
                );
            }
            if rest.is_empty() || rest.contains(" and set ") || rest.contains(" and change ") {
                return Err(
                    "Separate edits with a semicolon or a new line. Use “Clear C5” to remove a value.",
                );
            }
            &command[command.len() - rest.len()..]
        };
        if value.len() > 1024 || addressed.len() >= 32 || before.len() > 1024 {
            return Err("Use up to 32 edits of at most 1,024 bytes each.");
        }
        if addressed.contains(&(row, col)) {
            return Err("Give one replacement per cell.");
        }
        addressed.push((row, col));
        if before == value {
            a.unchanged.push(cell);
            continue;
        }
        edits.push(Edit {
            sheet: s.name.clone(),
            cell: format!("{}{row}", letter(col)),
            before: before.into(),
            value: value.into(),
            formula: false,
        });
    }
    if edits.is_empty() {
        a.title = "No changes needed".into();
        a.summary = "The original cells already have the requested values.".into();
        return Ok(());
    }
    a.title = "Proposed changes".into();
    a.summary = "Review the changes before saving a separate copy.".into();
    a.headers = names(&["Cell", "Current", "Replacement"]);
    for edit in &edits {
        a.rows.push(vec![
            edit.cell.clone(),
            display(&edit.before),
            display(&edit.value),
        ]);
    }
    a.notes.push("The original stays unchanged. Excel will recalculate formulas when the copy opens. Formula-like input is saved as text.".into());
    a.edits = edits;
    Ok(())
}

fn display(text: &str) -> String {
    if text.is_empty() {
        "(blank)".into()
    } else {
        text.into()
    }
}

const FILL: &[&str] = &[
    "fill missing ",
    "fill the missing ",
    "change the missing ",
    "set the missing ",
    "fill blank ",
    "replace missing ",
    "set missing ",
];

/// Identify edits before choosing a worksheet. The replacement is literal data
/// even when it includes the name of another worksheet or an operation.
pub(crate) fn edit_command(raw: &str) -> Option<&str> {
    let lowercase = raw.to_ascii_lowercase();
    let polite = [
        "please can you ",
        "can you please ",
        "could you please ",
        "please ",
        "can you ",
        "could you ",
    ]
    .iter()
    .find(|prefix| lowercase.starts_with(**prefix));
    let command = if let Some(prefix) = polite {
        raw[prefix.len()..].trim_end_matches('?').trim()
    } else {
        raw
    };
    let start = command.split([' ', '=']).next()?.to_ascii_lowercase();
    let editing = matches!(
        start.as_str(),
        "change" | "set" | "replace" | "update" | "clear" | "correct" | "fix"
    );
    let cell = command
        .split([' ', '='])
        .skip(1)
        .find(|v| !v.eq_ignore_ascii_case("cell") && !v.is_empty());
    let lower = command.to_ascii_lowercase();
    let fill = FILL.iter().any(|pre| lower.starts_with(pre));
    (fill
        || editing && cell.and_then(address).is_some()
        || address(&start).is_some() && (command.contains('=') || lower.contains(" should be ")))
    .then_some(command)
}

fn propose(a: &mut Answer, s: &Sheet, command: &str) -> Result<(), &'static str> {
    let start = command
        .split([' ', '='])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if address(&start).is_some()
        && let Some((_, new)) = command.to_ascii_lowercase().split_once(" should be ")
    {
        return plan(
            a,
            s,
            &format!("Set {start} to {}", &command[command.len() - new.len()..]),
        );
    }
    if matches!(start.as_str(), "fill" | "replace" | "set" | "change") {
        let lower = command.to_ascii_lowercase();
        if let Some(rest) = FILL.iter().find_map(|prefix| lower.strip_prefix(prefix))
            && let Some((header, value)) = rest
                .split_once(" with ")
                .or_else(|| rest.split_once(" to "))
        {
            let found = s
                .headers
                .iter()
                .position(|h| h.eq_ignore_ascii_case(header));
            return match found {
                Some(i) if !value.trim().is_empty() && !value.contains([';', '\n']) => {
                    let replacement = &command[command.len() - value.len()..];
                    let mut updates = Vec::new();
                    for r in s.rows.iter().filter(|r| s.blank(r, i)).take(33) {
                        updates.push(format!("Set {}{} to {}", letter(i), r.number, replacement));
                    }
                    if updates.is_empty() {
                        Err("There are no blank cells in that column.")
                    } else if updates.len() > 32 {
                        Err("More than 32 blank cells. Specify individual cells to revise.")
                    } else {
                        plan(a, s, &updates.join(";"))
                    }
                }
                _ => Err(
                    "Use the exact heading and a single replacement, for example “Fill missing Cost with 10”.",
                ),
            };
        }
    }
    plan(a, s, command)
}

pub(crate) fn respond(
    a: &mut Answer,
    s: &Sheet,
    raw: &str,
    q: &str,
) -> Option<Result<(), &'static str>> {
    if let Some(command) = edit_command(raw) {
        return Some(propose(a, s, command));
    }
    let revise = any(
        q,
        &[
            "revise",
            "revised",
            "fixed",
            "updated",
            "fixes",
            "regenerate",
            "re generate",
            "repair",
            "corrected",
            "fix",
            "correct this",
            "clean up",
            "rebuild",
            "correct one",
            "change",
            "update",
        ],
    );
    let review = revise
        || any(
            q,
            &[
                "review",
                "verify",
                "validate",
                "valid",
                "audit",
                "correct",
                "correctness",
                "right",
                "accurate",
                "accuracy",
                "issue",
                "issues",
                "problem",
                "problems",
                "mistake",
                "mistakes",
                "wrong",
                "error",
                "errors",
                "broken",
                "suspicious",
                "skipped",
                "excluded",
                "non numeric",
                "check",
                "inconsistent",
                "inconsistencies",
                "anomaly",
                "anomalies",
                "looks off",
                "look off",
                "trust",
                "make sense",
            ],
        );
    if review
        || any(q, &["formulas", "formula"]) && !q.split_whitespace().any(|v| address(v).is_some())
    {
        return Some(inspect(a, s, q, revise));
    }
    if let Some((i, n)) = q.split_whitespace().find_map(address)
        && i < s.headers.len()
        && let Some(row) = s.rows.iter().find(|r| r.number == n)
        && !any(
            q,
            &[
                "where", "find", "search", "sum", "total", "average", "by", "count", "compare",
            ],
        )
    {
        a.title = "Cell details".into();
        a.summary = format!(
            "{}{n} · {} · {}",
            letter(i),
            s.headers[i],
            display(&label(row.get(i)))
        );
        a.headers = names(&["Cell", "Column", "Value", "Formula"]);
        for (j, h) in s
            .headers
            .iter()
            .enumerate()
            .filter(|(j, _)| *j == i || !row.get(*j).is_empty())
        {
            let f = s.formula(n, j);
            let entry = vec![
                format!("{}{n}", letter(j)),
                h.clone(),
                label(row.get(j)),
                f.map_or(String::new(), |v| format!("={v}")),
            ];
            if j == i {
                a.rows.insert(0, entry);
                a.rows.truncate(30);
            } else {
                a.show(entry);
            }
        }
        return Some(Ok(()));
    }
    None
}

fn inspect(a: &mut Answer, s: &Sheet, q: &str, revise: bool) -> Result<(), &'static str> {
    // A short heading such as "In" must not turn "issues in this
    // workbook" into a review of that one column.
    let scope = [
        "in this workbook",
        "in the workbook",
        "in this file",
        "in the file",
        "in this sheet",
        "in the sheet",
        "in this spreadsheet",
        "in the spreadsheet",
    ]
    .iter()
    .fold(String::from(q), |text, phrase| text.replace(phrase, " "));
    let target = field(s, scope.trim())?;
    let show_formulas = any(q, &["formula", "formulas"]);
    let skipped_only = any(q, &["skipped", "excluded", "non numeric"]);
    a.title = if revise {
        "Review before revising"
    } else if has(q, "where") {
        "Cells to check"
    } else {
        "Workbook review"
    }
    .into();
    a.headers = names(&["Location", "Finding", "Evidence"]);
    let plan = super::repair::check(s, |i, _| target.is_none_or(|col| col == i));
    let mut findings = Vec::new();
    if !skipped_only {
        if !plan.edits.is_empty() {
            findings.push(if plan.edits.len() > 32 {
                "More than 32 blank cells match formula patterns".into()
            } else {
                format!("{} blank cells match formula patterns", plan.edits.len())
            });
            for edit in &plan.edits {
                a.show(vec![
                    edit.cell.clone(),
                    "Possible missing formula".into(),
                    edit.value.clone(),
                ]);
            }
        }
        for check in plan.checks {
            findings.push(format!("Check {} against the earlier section", check[0]));
            a.show(check);
        }
    }
    let mut blockers = 0;
    let mut overlap = 0;
    let mut uncached = 0;
    let mut formulas = 0;
    for d in s
        .details
        .iter()
        .filter(|d| target.is_none_or(|i| d.col == i))
    {
        let at = format!("{}{}", letter(d.col), d.row);
        if d.formula.is_some() {
            formulas += 1;
        }
        let f = d.formula.as_deref().unwrap_or("");
        if d.error || f.to_ascii_uppercase().contains("#REF!") {
            blockers += 1;
            a.show(vec![
                at,
                "Excel error".into(),
                format!("{} {}", d.saved, label(f)),
            ]);
        } else if d.formula.is_some() && d.saved.is_empty() {
            uncached += 1;
            a.show(vec![at, "No saved formula result".into(), label(f)]);
        }
    }
    if !skipped_only {
        for d in s
            .details
            .iter()
            .filter(|d| target.is_none_or(|i| d.col == i))
        {
            if let Some(f) = &d.formula {
                let upper = f.to_ascii_uppercase().replace('$', "");
                let same = format!("({}", letter(d.col));
                if ["SUM(", "SUBTOTAL(", "AGGREGATE("]
                    .iter()
                    .any(|name| upper.starts_with(name))
                    && (upper.contains(&same) || upper.contains(&format!(",{}", letter(d.col))))
                    && !plan.totals.contains(&d.row)
                    && s.rows.binary_search_by_key(&d.row, |r| r.number).is_ok()
                    && number(&d.saved).is_some()
                {
                    overlap += 1;
                    a.show(vec![
                        format!("{}{}", letter(d.col), d.row),
                        "Possible double count".into(),
                        format!("={}", label(f)),
                    ]);
                }
            }
        }
    }
    let mut mixed = Vec::new();
    let mut gaps = Vec::new();
    let mut skipped = 0;
    let mut count = 0;
    for (i, h) in s.headers.iter().enumerate() {
        if target.is_some_and(|j| j != i) || identifier(h) {
            continue;
        }
        let mut nums = 0;
        let mut other = Vec::new();
        let mut empty = Vec::new();
        for row in &s.rows {
            if !skipped_only
                && (plan.totals.contains(&row.number)
                    || plan.first.is_some_and(|first| row.number < first))
            {
                continue;
            }
            let v = row.get(i).trim();
            if v.is_empty() {
                if s.blank(row, i) {
                    empty.push(row.number);
                }
            } else if number(v).is_some() {
                nums += 1;
            } else {
                other.push((row.number, v));
            }
        }
        if nums == 0 {
            continue;
        }
        count += 1;
        if !other.is_empty() {
            skipped += other.len();
            let evidence = other
                .iter()
                .take(10)
                .map(|(r, v)| {
                    format!(
                        "{}{r} “{}”",
                        letter(i),
                        v.chars().take(30).collect::<String>()
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            mixed.push((
                other.len(),
                vec![
                    h.clone(),
                    format!(
                        "{} of {} nonblank cells excluded",
                        other.len(),
                        nums + other.len()
                    ),
                    evidence,
                ],
            ));
        }
        if !empty.is_empty() && nums >= 2 && nums * 4 >= s.rows.len() * 3 {
            let ids = empty
                .iter()
                .take(10)
                .map(|r| format!("{}{r}", letter(i)))
                .collect::<Vec<_>>()
                .join(", ");
            gaps.push(vec![
                h.clone(),
                format!("{} blank in mostly numeric column", empty.len()),
                ids,
            ]);
        }
    }
    mixed.sort_by_key(|(n, _)| core::cmp::Reverse(*n));
    if !skipped_only && !gaps.is_empty() {
        findings.push(format!(
            "Check the blanks in {}",
            gaps.iter()
                .take(4)
                .map(|row| row[2].as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if blockers > 0 {
        findings.push(format!("{blockers} Excel errors or broken references"));
    }
    if uncached > 0 {
        findings.push(format!("{uncached} formulas without saved results"));
    }
    if overlap > 0 {
        findings.push(format!(
            "{overlap} possible double counts from totals in the data"
        ));
    }
    if let Some((n, row)) = mixed.first() {
        findings.push(format!(
            "{skipped} nonblank entries excluded across {} numeric columns, including {n} in {}",
            mixed.len(),
            row[0]
        ));
    }
    for (_, row) in mixed {
        a.show(row);
    }
    if !skipped_only {
        for gap in gaps {
            a.show(gap);
        }
        if target.is_none() {
            let mut seen = BTreeMap::new();
            let mut repeats = 0;
            for r in &s.rows {
                let mut cells = r.cells.as_slice();
                while cells.last().is_some_and(|v| v.is_empty()) {
                    cells = &cells[..cells.len() - 1];
                }
                if cells.iter().filter(|s| !s.is_empty()).count() < 2 {
                    continue;
                }
                let first = *seen.entry(cells).or_insert(r.number);
                if first != r.number {
                    repeats += 1;
                    a.show(vec![
                        format!("Rows {first}, {}", r.number),
                        "Identical values".into(),
                        "Both rows count in totals. Check whether both belong.".into(),
                    ]);
                }
            }
            if repeats > 0 {
                findings.push(if repeats == 1 {
                    "One repeated row counts in totals".into()
                } else {
                    format!("{repeats} repeated rows count in totals")
                });
            }
        }
    }
    if show_formulas {
        for d in s
            .details
            .iter()
            .filter(|d| target.is_none_or(|i| i == d.col))
        {
            if let Some(f) = &d.formula {
                a.show(vec![
                    format!("{}{}", letter(d.col), d.row),
                    display(&d.saved),
                    format!("={}", label(f)),
                ]);
            }
        }
    }
    let mut result = if findings.is_empty() {
        if a.rows.is_empty() {
            format!(
                "No clear errors found in {}. That alone cannot establish correctness.",
                s.name
            )
        } else {
            format!(
                "Review the flagged cells in {}. No definite Excel error was found.",
                s.name
            )
        }
    } else {
        format!("{} — {}.", s.name, findings.join(". "))
    };
    if skipped > 0 {
        result.push_str(
            " Labels can be intentional. Check whether any excluded values should be numbers.",
        );
    }
    if s.header_row.is_none() && count > 0 && plan.first.is_none() {
        result.push_str(" No header was detected. The first row counts as data.");
    }
    if formulas > 0 {
        result.push_str(&format!(
            " {formulas} formulas were inspected without recalculation."
        ));
    }
    if revise && !skipped_only && !plan.edits.is_empty() && plan.edits.len() <= 32 {
        a.title = "Proposed formula repairs".into();
        result.push_str(" Check the proposed formulas before saving a separate copy. Existing values and formulas will stay in place.");
        a.edits = plan.edits;
    } else if revise {
        result.push_str(if plan.edits.len() > 32 {
            " More than 32 candidates. Narrow the request to one column."
        } else {
            " I need an exact replacement before I can make a revised file. For example, “Set C5 to 12.5”."
        });
    } else if !skipped_only && !plan.edits.is_empty() {
        result.push_str(" Ask me to fix the missing formulas to preview the changes.");
    }
    a.summary = result;
    Ok(())
}
