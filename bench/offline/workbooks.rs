use super::observe;
use pr3_workbook::{Edit, Exchange, Sheet, analyze, ask, read, revise};
use std::fs;

const TRADES: &[u8] = include_bytes!("../../crate/pr3-workbook/tests/trades.xlsx");
const STOCK: &[u8] = include_bytes!("../../crate/pr3-workbook/tests/sections.xlsx");

fn reopen(original: &[u8], edits: &[Edit]) -> Vec<Sheet> {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("input.xlsx");
    let dst = dir.path().join("output.xlsx");
    fs::write(&src, original).unwrap();
    fs::write(&dst, revise(&fs::read(&src).unwrap(), edits).unwrap()).unwrap();
    assert_eq!(fs::read(src).unwrap(), original);
    let book = read(&fs::read(dst).unwrap()).unwrap();
    let before = read(original).unwrap();
    assert_eq!(book.len(), before.len());
    for (sheet, old) in book.iter().zip(&before) {
        assert_eq!(sheet.name, old.name);
        assert_eq!(sheet.headers, old.headers);
        assert_eq!(sheet.rows.len(), old.rows.len());
        for (row, prior) in sheet.rows.iter().zip(&old.rows) {
            assert_eq!(row.number, prior.number);
            for i in 0..old.headers.len() {
                let cell = format!("{}{}", (b'A' + i as u8) as char, row.number);
                let detail = |sheets: &[Sheet]| {
                    let answer =
                        analyze(sheets, &format!("Show {cell}"), Some(&sheet.name), None).unwrap();
                    assert_eq!(answer.rows[0][0], cell);
                    answer.rows[0][3].clone()
                };
                let edit = edits
                    .iter()
                    .find(|e| e.sheet == sheet.name && e.cell == cell);
                let expected = match edit {
                    Some(e) if e.formula => e.value.clone(),
                    Some(_) => String::new(),
                    None => detail(&before),
                };
                assert_eq!(detail(&book), expected, "formula in {} {cell}", sheet.name);
                if prior.get(i) != row.get(i) {
                    // A formula cache may normalize 100.0 to 100 or change
                    // after an input edit. Verify the formula and independent result.
                    if original == TRADES && sheet.name == "January" && cell == "I3" {
                        let expected = if edits.iter().any(|e| e.cell == "B3") {
                            "190"
                        } else {
                            "100"
                        };
                        let detail = analyze(&book, "Show I3", Some("January"), None).unwrap();
                        assert_eq!(detail.rows[0][2..], [expected, "=B3*C3"]);
                    } else {
                        assert!(edit.is_some(), "unexpected change in {cell}");
                    }
                }
            }
        }
    }
    observe("edits", edits);
    book
}

#[test]
fn review_then_patch_missing_cost() {
    let book = read(TRADES).unwrap();
    let review = ask(&book, "Where is the issue?", Some("January"), None, &[])
        .unwrap()
        .answer;
    assert!(review.rows.iter().any(|r| r[2].contains("E4")));
    assert!(review.rows.iter().any(|r| r[0] == "Rows 2, 5"));
    let answer = analyze(&book, "Set E4 to 10.25", Some("January"), None).unwrap();
    assert_eq!(answer.edits.len(), 1);
    let updated = reopen(TRADES, &answer.edits);
    assert_eq!(updated[0].rows[2].get(4), "10.25");
    assert_eq!(updated[1].rows[0].get(0), "SOL");
}

#[test]
fn review_then_repair_stock() {
    let book = read(STOCK).unwrap();
    let review = analyze(&book, "Find issues", None, None).unwrap();
    let history = [Exchange {
        question: "Find issues".into(),
        answer: review.summary,
    }];
    let answer = ask(
        &book,
        "Fix it and export the revised file",
        Some("Stock"),
        None,
        &history,
    )
    .unwrap()
    .answer;
    assert_eq!(answer.edits.len(), 4);
    let after = reopen(STOCK, &answer.edits);
    for (cell, value, formula) in [
        ("H3", "14", "=C3+E3"),
        ("E9", "5", "=SUM(E7:E8)"),
        ("F9", "45", "=C9-D9"),
        ("G9", "50", "=F9+E9"),
        ("G5", "27", "=F5+E5"),
    ] {
        let result = analyze(&after, &format!("Show {cell}"), None, None).unwrap();
        assert_eq!(result.rows[0][2..], [value, formula]);
    }
    assert!(
        analyze(&after, "Fix issues", None, None)
            .unwrap()
            .edits
            .is_empty()
    );
}

#[test]
fn followup_keeps_selected_sheet() {
    let book = read(TRADES).unwrap();
    let january = analyze(&book, "Total revenue by region", Some("January"), None).unwrap();
    assert!(january.summary.starts_with("502.7 "));
    let feb = analyze(
        &book,
        "What is the average?",
        Some("February"),
        january.metric.as_deref(),
    )
    .unwrap();
    observe("average", &feb.rows);
    assert_eq!(feb.rows[0][1], "605.7");
    let comparison = analyze(&book, "Compare revenue across sheets", None, None).unwrap();
    assert!(comparison.summary.ends_with("= 103"));
}

#[test]
fn identifiers_and_formula_like_labels_stay_literal() {
    let book = read(TRADES).unwrap();
    let answer = analyze(&book, "Set H3 to 000013; Set A2 to =SUM(B3:C5)", None, None).unwrap();
    assert_eq!(answer.edits.len(), 2);
    let after = reopen(TRADES, &answer.edits);
    assert_eq!(after[0].rows[1].get(7), "000013");
    assert_eq!(after[0].rows[0].get(0), "=SUM(B3:C5)");
}

#[test]
fn recalculation_after_changing_an_input() {
    let book = read(TRADES).unwrap();
    let answer = analyze(&book, "Set B3 to 4.75", None, None).unwrap();
    let after = reopen(TRADES, &answer.edits);
    let cell = analyze(&after, "Show I3", None, None).unwrap();
    observe("dependent", &cell.rows);
    assert_eq!(cell.rows[0][2..], ["190", "=B3*C3"]);
}

#[test]
fn conflicting_repairs_refuse_export() {
    let book = read(STOCK).unwrap();
    let mut edits = analyze(&book, "Fix issues", None, None).unwrap().edits;
    edits.extend(analyze(&book, "Clear E7", None, None).unwrap().edits);
    assert_eq!(edits.len(), 5);
    observe("rejected", revise(STOCK, &edits).unwrap_err());
}
