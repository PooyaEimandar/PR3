use super::observe;
use pr3_photos::{Row, Scanner, rows, workbook};

const PORTFOLIO: &[u8] = include_bytes!("../../crate/pr3-photos/tests/portfolio.png");
const CODES: &[u8] = include_bytes!("../../crate/pr3-photos/tests/codes.jpg");

fn check_scan(scanner: &Scanner, bytes: &[u8], expected: &[&[&str]]) -> Vec<Row> {
    let grid = scanner.scan_file(bytes).unwrap();
    let data: Vec<_> = rows(1, grid).collect();
    observe("raw", &data);
    let actual: Vec<_> = data.iter().map(|row| row.cells.as_slice()).collect();
    let matched = actual
        .iter()
        .zip(expected)
        .map(|(a, e)| {
            a.iter()
                .zip(*e)
                .filter(|(v, answer)| v.as_str() == **answer)
                .count()
        })
        .sum::<usize>();
    observe(
        "raw_cells",
        serde_json::json!({
            "matched": matched,
            "expected": expected.iter().map(|row| row.len()).sum::<usize>(),
            "detected": actual.iter().map(|row| row.len()).sum::<usize>()
        }),
    );
    assert_eq!(actual, expected);
    data
}

fn portfolio(scanner: &Scanner) -> Vec<Row> {
    check_scan(
        scanner,
        PORTFOLIO,
        &[
            &["Asset", "Amount", "Price"],
            &["BTC", "0.01234567", "43210.50"],
            &["ETH", "2.7500", "2168.99"],
        ],
    )
}

fn codes() -> Vec<Row> {
    check_scan(
        &Scanner::new().unwrap(),
        CODES,
        &[
            &["Code", "Balance"],
            &["001234567890123456", "0.00001234"],
            &["054321098765432110", "145.0020"],
        ],
    )
}

fn exported(data: &[Row], numbers: bool) -> pr3_workbook::Sheet {
    let bytes = workbook(data, numbers).unwrap();
    let book = pr3_workbook::read(&bytes).unwrap();
    assert_eq!(book.len(), 1);
    let sheet = book.into_iter().next().unwrap();
    observe(
        "exported",
        sheet.rows.iter().map(|r| &r.cells).collect::<Vec<_>>(),
    );
    sheet
}

#[test]
fn decimal_scale_in_text_mode() {
    let data = portfolio(&Scanner::new().unwrap());
    let sheet = exported(&data, false);
    assert_eq!(sheet.rows.len(), 2);
    for (r, original) in sheet.rows.iter().zip(&data[1..]) {
        assert_eq!(&r.cells[1..4], original.cells);
    }
}

#[test]
fn dark_jpeg_identifiers_in_number_mode() {
    let data = codes();
    let sheet = exported(&data, true);
    for i in 0..2 {
        assert_eq!(sheet.rows[i].get(1), data[i + 1].cells[0]);
    }
    assert_eq!(sheet.rows[0].get(2), "0.00001234");
}

#[test]
fn repeated_photos_preserve_provenance() {
    let scanner = Scanner::new().unwrap();
    let mut data = portfolio(&scanner);
    let mut second = portfolio(&scanner);
    for row in &mut second {
        row.photo = 2;
    }
    data.extend(second);
    let sheet = exported(&data, false);
    assert_eq!(sheet.rows.len(), 4);
    assert_ne!(sheet.rows[0].get(0), sheet.rows[2].get(0));
    assert_eq!(sheet.rows[0].get(1), sheet.rows[2].get(1));
}

#[test]
fn edited_grid_keeps_literal_correction() {
    let mut data = codes();
    data[1].cells[1] = "-0.00001300".into();
    data[2].cells[0] = "=1+2".into();
    let sheet = exported(&data, false);
    let edited = [sheet.rows[0].get(2), sheet.rows[1].get(1)];
    let expected = ["-0.00001300", "=1+2"];
    observe(
        "corrected_cells",
        serde_json::json!({
            "matched": edited.iter().zip(&expected).filter(|(v,e)| v == e).count(),
            "expected": expected.len()
        }),
    );
    assert_eq!(edited, expected);
    assert_eq!(sheet.rows[0].get(1), data[1].cells[0]);
    assert_eq!(sheet.rows[1].get(2), data[2].cells[1]);
}

#[test]
fn empty_scan_cannot_export() {
    let reason = Scanner::new()
        .unwrap()
        .scan(&vec![255; 320 * 200], 320, 200)
        .unwrap_err();
    assert!(reason.contains("No text found"));
    assert!(workbook(&[], false).is_err());
    observe("rejected", reason);
}

#[test]
fn damaged_file_does_not_contaminate_next_scan() {
    let scanner = Scanner::new().unwrap();
    assert!(scanner.scan_file(&CODES[..64]).is_err());
    portfolio(&scanner);
}
