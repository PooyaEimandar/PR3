#![allow(clippy::disallowed_macros)]
use pr3_photos::{Cell, MAX_COLUMNS, MAX_ROWS, Row, layout, scan_digits, workbook};
use std::io::{Cursor, Read};

fn row(values: &[&str]) -> Row {
    Row {
        photo: 1,
        cells: values.iter().map(|s| s.to_string()).collect(),
    }
}

fn worksheet(rows: &[Row], numbers: bool) -> Result<String, Box<dyn std::error::Error>> {
    let bytes = workbook(rows, numbers)?;
    let mut package = zip::ZipArchive::new(Cursor::new(bytes))?;
    assert_eq!(package.len(), 6);
    let mut sheet = String::new();
    for n in 0..package.len() {
        let mut part = package.by_index(n)?;
        let mut xml = String::new();
        part.read_to_string(&mut xml)?;
        let doc = roxmltree::Document::parse(&xml)?;
        assert!(
            !doc.descendants()
                .any(|n| n.has_tag_name("f") || n.attribute("TargetMode") == Some("External"))
        );
        if part.name()? == "xl/worksheets/sheet1.xml" {
            sheet = xml;
        }
    }
    assert!(!sheet.is_empty());
    Ok(sheet)
}

#[test]
fn preserves_every_digit_and_disabled_formulas_as_inline_text() {
    let data = row(&[
        "000042",
        "98765432109876543210",
        "0.0000000000000001",
        "=1+1",
        "+cmd",
        "-2+3",
        "@X",
        "<b>&",
        "_x000D_",
        "€ 0.10",
    ]);
    let xml = worksheet(std::slice::from_ref(&data), false).unwrap();
    assert!(!xml.contains(r#"t="n""#));
    for s in [
        "000042",
        "98765432109876543210",
        "0.0000000000000001",
        "=1+1",
        "+cmd",
        "-2+3",
        "@X",
        "&lt;b&gt;&amp;",
        "_x005F_x000D_",
        "€ 0.10",
    ] {
        assert!(xml.contains(s), "{s}");
    }
    assert_eq!(xml, worksheet(&[data], true).unwrap());
}

#[test]
fn plain_numbers_are_opt_in_and_never_accept_identifiers_or_formulas() {
    let data = row(&[
        "1.2300",
        "-50",
        "123456789012345",
        "0123",
        "1e3",
        "3.4.5",
        "1,234.44",
        "1.",
        "=3",
        "1234567890123456",
    ]);
    let xml = worksheet(&[data], true).unwrap();
    assert_eq!(xml.matches("t=\"n\"").count(), 3);
    for v in ["1.2300", "-50", "123456789012345"] {
        assert!(xml.contains(&format!("<v>{v}</v>")));
    }
}
#[test]
fn duplicate_rows_keep_origins_and_all_columns() {
    let mut data = row(&["X"; MAX_COLUMNS]);
    let first = data.clone();
    data.photo = 2;
    let xml = worksheet(&[first, data], false).unwrap();
    assert!(xml.contains("Photo 1") && xml.contains("Photo 2"));
    assert_eq!(xml.matches(">Duplicate<").count(), 2);
    assert!(xml.contains(r#"autoFilter ref="A1:AH3""#));
}

#[test]
fn review_marks_survive_export_across_different_photo_widths() {
    let xml = worksheet(
        &[
            row(&["I0", "1l"]),
            Row {
                photo: 2,
                cells: vec!["I0".into(), "1l".into(), String::new()],
            },
            row(&["1O", "o3"]),
            row(&["\u{fffd}"]),
            row(&["Oil", "10"]),
        ],
        false,
    )
    .unwrap();
    assert_eq!(xml.matches(">Duplicate / check<").count(), 2);
    assert_eq!(xml.matches(">Check<").count(), 2);
    assert!(xml.contains(r#"r="B2" s="2""#));
}

#[test]
fn blanks_controls_and_oversized_requests_are_rejected() {
    for values in [
        vec![],
        vec![" "],
        vec!["a\u{1}b"],
        vec!["a"; MAX_COLUMNS + 1],
    ] {
        assert!(workbook(&[row(&values)], false).is_err());
    }
    assert!(workbook(&vec![row(&["a"]); MAX_ROWS + 1], false).is_err());
    assert!(workbook(&[row(&[&"a".repeat(1025)])], false).is_err());
    assert!(workbook(&[], false).is_err());
    assert!(
        workbook(
            &[Row {
                photo: 0,
                cells: vec!["x".into()]
            }],
            false
        )
        .is_err()
    );
}
#[test]
fn missing_middle_value_stays_blank_even_with_scrambled_input() {
    let cell = |x, y, text: &str| Cell {
        text: text.into(),
        x,
        y,
        width: 31,
        height: 13,
    };
    let table = layout(vec![
        cell(201, 46, "12"),
        cell(1, 1, "Code"),
        cell(0, 44, "007"),
        cell(204, 0, "Price"),
        cell(100, 0, "Units"),
    ])
    .unwrap();
    assert_eq!(table.len(), 2);
    assert_eq!(table[1][0].text, "007");
    assert_eq!(table[1][1].text, "");
    assert_eq!(table[1][2].text, "12");
    assert!(layout(vec![cell(u32::MAX, 1, "oops")]).is_err());
    assert!(layout(vec![]).is_err());
}
#[test]
fn mismatched_image_shapes_and_blanks_are_not_read_as_numbers() {
    assert!(scan_digits(&[0; 128], 8, 8).is_err());
    assert!(scan_digits(&[0; 128], u32::MAX, 8).is_err());
    assert!(scan_digits(&[255; 128], 16, 8).is_err());
}
