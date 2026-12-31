#![cfg(feature = "xlsx")]
#![allow(clippy::disallowed_macros, clippy::expect_used)]
use pr3_photos::{Row, report_workbook, workbook};
use pr3_workbook::{Answer, analyze, read};
const TRADE: &[u8] = include_bytes!("trades.xlsx");

fn ask(question: &str) -> Answer {
    let book = read(TRADE).expect("read trades fixture");
    analyze(&book, question, None, None).expect("valid workbook question")
}

#[test]
fn compressed_excel_shared_strings_cached_formulas_and_dates() {
    let book = read(TRADE).unwrap();
    assert_eq!(book.len(), 2);
    let sheet = &book[0];
    assert_eq!(sheet.name, "January");
    assert_eq!(sheet.rows.len(), 4);
    assert_eq!(sheet.rows[0].get(0), "BTC");
    assert_eq!(sheet.rows[0].get(6), "2026-01-01");
    assert_eq!(sheet.rows[0].get(7), "000100");
    assert_eq!(sheet.rows[0].get(8), "0.8125");
    assert_eq!(sheet.rows[2].get(4), "");
    assert!(sheet.notes.iter().any(|s| s.contains("3 formula")));
    assert!(sheet.notes.iter().any(|s| s.contains("hidden")));
    assert_eq!(ask("summary").rows.len(), 5);
}

#[test]
fn filtering_and_grouping_use_raw_decimals() {
    let a = ask("Total revenue by Region");
    assert_eq!(a.rows[1], ["East", "240.2", "2"]);
    assert!(a.summary.starts_with("502.7 "));
    assert_eq!(ask("sum revenue where region = east").rows[0][1], "240.2");
    assert_eq!(ask("average revenue where amount >= 2").rows[1][1], "250.2");
    assert_eq!(ask("Revenue by Month").rows[0], ["2026-01", "502.7", "4"]);
    assert_eq!(ask("sum revenue for BTC").rows[0][1], "240.2");
    assert_eq!(ask("sum revenue where Price=40.0").rows[0][1], "250.2");
    assert!(ask("count rows where Cost > 80").summary.starts_with("1 "));
    assert_eq!(ask("total revenue by City").title, "Check the question");
}

#[test]
fn multiple_sheets_and_followups() {
    let b = read(TRADE).unwrap();
    let a = ask("compare revenue across sheets");
    assert_eq!(a.rows[1], ["February", "605.7", "1 / 1"]);
    assert!(a.summary.ends_with("= 103"));
    let b_mean = analyze(
        &b,
        "What is the average?",
        Some("February"),
        a.metric.as_deref(),
    )
    .unwrap();
    assert!(b_mean.summary.starts_with("605.7 "));
    assert_eq!(
        ask("compare January and February")
            .rows
            .iter()
            .find(|r| r[0] == "Revenue")
            .unwrap(),
        &["Revenue", "502.7", "605.7", "103"]
    );
    assert_eq!(ask("total revenue in February").sheet, "February");
}

#[test]
fn quality_checks_and_ranking_keep_original_row_numbers() {
    assert_eq!(
        ask("duplicate rows")
            .rows
            .iter()
            .map(|r| r[0].as_str())
            .collect::<Vec<_>>(),
        ["2", "5"]
    );
    assert_eq!(ask("find 000100").rows.len(), 2);
    assert_eq!(
        ask("which rows have missing cost?").rows[0],
        ["Cost", "1", "4"]
    );
    assert_eq!(ask("top 2 by Revenue").rows[0], ["ETH", "250.2", "3"]);
    assert_eq!(ask("which asset has the lowest price?").rows[0][1], "3.25");
    assert_eq!(ask("show rows containing ETH").rows.len(), 2);
    assert_eq!(ask("find all missing values").rows.len(), 4);
}

#[test]
fn portfolio_and_profit_are_computed_with_decimal_arithmetic() {
    assert!(
        ask("What is this portfolio worth?")
            .summary
            .starts_with("101.625 ")
    );
    assert!(
        ask("Calculate profit and loss")
            .summary
            .starts_with("360.2 ")
    );
    assert!(
        ask("profit by region")
            .notes
            .iter()
            .any(|note| note.contains("1 blank"))
    );
    assert_eq!(ask("total code").title, "Check the question");
    assert_eq!(ask("total unicorns").title, "Check the question");
    assert_eq!(ask("show me the future").title, "Check the question");
}

#[test]
fn photo_exports_recognize_inner_headings_and_keep_identifiers() {
    let make = |asset: &str, amount: &str, price: &str| Row {
        photo: 1,
        cells: vec![asset.into(), amount.into(), price.into()],
    };
    let bytes = workbook(
        &[
            make("Asset", "Amount", "Price"),
            make("000100", "0.00000001", "90000"),
            make("ABC", "2.500", "0.020"),
        ],
        false,
    )
    .unwrap();
    let book = read(&bytes).unwrap();
    assert_eq!(book[0].rows[0].get(1), "000100");
    let a = analyze(&book, "portfolio value", None, None).unwrap();
    assert_eq!(a.rows[0][0], "ABC");
    assert!(a.summary.starts_with("0.0509 "));
}

#[test]
fn reports_preserve_literal_data_and_source_references() {
    let data = vec![
        vec!["Metric".into(), "Value".into()],
        vec!["=1+1".into(), "0000789".into()],
    ];
    let file = report_workbook(&data).unwrap();
    assert!(!file.windows(3).any(|b| b == b"<f>"));
    let sheet = read(&file).unwrap();
    assert_eq!(sheet[0].name, "Analysis");
    assert_eq!(sheet[0].rows[0].cells, data[1]);
    assert!(report_workbook(&[vec!["\0".into()]]).is_err());
}

#[test]
fn file_and_question_limits() {
    assert!(read(b"not a spreadsheet").is_err());
    assert!(read(b"PK\x03\x04invalid").is_err());
    assert!(read(&vec![0; pr3_workbook::MAX_BYTES + 1]).is_err());
    assert!(analyze(&read(TRADE).unwrap(), &"x".repeat(2049), None, None).is_err());
}

#[test]
fn unrelated_photo_tables_do_not_mix_values() {
    let row = |photo, texts: &[&str]| Row {
        photo,
        cells: texts.iter().map(|s| s.to_string()).collect(),
    };
    let mut rows = vec![
        row(1, &["Asset", "Amount", "Price"]),
        row(1, &["BTC", "0.5", "2"]),
        row(2, &["Code", "Balance"]),
        row(2, &["000123", "90"]),
    ];
    let book = read(&workbook(&rows, false).unwrap()).unwrap();
    assert_eq!(book.len(), 2);
    assert_eq!(
        analyze(&book, "total amount", None, None).unwrap().rows[0][1],
        "0.5"
    );
    assert_eq!(
        analyze(&book, "total balance", Some("Photo 2"), None)
            .unwrap()
            .rows[0][1],
        "90"
    );
    rows[2] = row(2, &["Asset", "Amount", "Price"]);
    let book = read(&workbook(&rows, false).unwrap()).unwrap();
    assert_eq!(book.len(), 1);
    assert_eq!(book[0].rows.len(), 2);
}

/// The price list from a printed page: a title above the headings, one row twice.
fn price_list(photo: u16, above: &[&str]) -> Vec<Row> {
    let table = [
        ["Item", "Units", "Price", "Cost"],
        ["Coffee", "12", "24.50", "294.00"],
        ["Tea", "20", "11.75", "235.00"],
        ["Sugar", "35", "4.20", "147.00"],
        ["Milk", "48", "6.90", "331.20"],
        ["Tea", "20", "11.75", "235.00"],
        ["Water", "60", "2.15", "129.00"],
    ];
    above
        .iter()
        .map(|&title| [title, "", "", ""])
        .chain(table)
        .map(|cells| Row {
            photo,
            cells: cells.map(String::from).to_vec(),
        })
        .collect()
}

#[test]
fn photo_titles_above_the_headings_do_not_hide_the_columns() {
    for above in [
        &[][..],
        &["Price list"],
        &["Price list", "December"],
        &["Price list", "30.12.2026"],
    ] {
        for numbers in [false, true] {
            let file = workbook(&price_list(1, above), numbers).unwrap();
            let book = read(&file).unwrap();
            let headers = ["Source", "Item", "Units", "Price", "Cost", "Review"];
            assert_eq!(book[0].headers, headers, "{above:?}");
            let total = analyze(&book, "Total Cost", None, None).unwrap();
            assert!(total.summary.starts_with("1371.2 "), "{}", total.summary);
            assert!(total.summary.contains("6 of 6 rows"), "{}", total.summary);
            let same = analyze(&book, "Find duplicate rows", None, None).unwrap();
            assert_eq!(same.rows.len(), 2);
            for (i, _) in above.iter().enumerate() {
                let note = format!("Treated row {} as a title.", i + 2);
                assert!(book[0].notes.contains(&note), "{:?}", book[0].notes);
            }
        }
    }
}

#[test]
fn repeated_photo_headings_do_not_remove_matching_data() {
    let mut rows = price_list(1, &["Stock"]);
    rows.push(rows[0].clone());
    rows.push(rows[1].clone());
    rows.extend(price_list(2, &["Stock"]));
    let book = read(&workbook(&rows, true).unwrap()).unwrap();
    assert_eq!(book[0].rows.len(), 14);
    assert_eq!(book[0].rows[6].get(1), "Stock");
    assert_eq!(book[0].rows[7].get(1), "Item");
}

#[test]
fn a_single_numeric_value_above_text_is_data() {
    let rows = price_list(1, &["250"]);
    let book = read(&workbook(&rows, true).unwrap()).unwrap();
    assert_eq!(book[0].rows[0].get(1), "250");
}

#[test]
fn an_incomplete_capture_cannot_relabel_another_photos_data() {
    for numbers in [true, false] {
        let mut first = price_list(1, &["Shop", "December"]);
        first.truncate(3);
        let mut second = price_list(2, &["Shop", "December"]);
        second[2].cells[3] = "Stock".into();
        for rows in [
            [first.clone(), second.clone()].concat(),
            [second.clone(), first.clone()].concat(),
        ] {
            let book = read(&workbook(&rows, numbers).unwrap()).unwrap();
            assert_eq!(book.len(), 2);
            let stock = analyze(&book, "Sum Stock", Some("Photo 2"), None).unwrap();
            assert!(stock.summary.starts_with("1371.2 "), "{stock:?}");
            assert!(
                book.iter()
                    .find(|s| s.name == "Photo 1")
                    .unwrap()
                    .rows
                    .is_empty()
            );
        }
        first.extend(price_list(2, &["Shop", "December"]));
        let book = read(&workbook(&first, numbers).unwrap()).unwrap();
        assert_eq!(book.len(), 1);
        assert_eq!(book[0].rows.len(), 6);
    }
}

#[test]
fn matching_photos_exclude_each_footer_and_keep_physical_row_numbers() {
    let row = |photo, item: &str, cost: &str| Row {
        photo,
        cells: vec![item.into(), cost.into()],
    };
    let rows = [
        row(1, "Item", "Cost"),
        row(1, "Hat", "10"),
        row(1, "Total", "10"),
        row(2, "Item", "Cost"),
        row(2, "Lamp", "20"),
        row(2, "Grand Total", "20"),
    ];
    for numbers in [true, false] {
        let book = read(&workbook(&rows, numbers).unwrap()).unwrap();
        assert_eq!(book.len(), 1);
        assert_eq!(
            book[0].rows.iter().map(|r| r.number).collect::<Vec<_>>(),
            [3, 6]
        );
        for question in ["Sum Cost", "Total Cost"] {
            let answer = analyze(&book, question, None, None).unwrap();
            assert!(answer.summary.starts_with("30 "), "{answer:?}");
        }
    }
}

#[test]
fn photos_with_one_title_join_only_when_their_headings_agree() {
    let mut rows = price_list(1, &["Price list"]);
    rows.extend(price_list(2, &["Price list"]));
    let book = read(&workbook(&rows, true).unwrap()).unwrap();
    assert_eq!(book.len(), 1);
    assert_eq!(book[0].rows.len(), 12);
    let total = analyze(&book, "Total Cost", None, None).unwrap();
    assert!(total.summary.starts_with("2742.4 "), "{}", total.summary);

    // The same title over other columns: a stock count is not a cost.
    rows[9].cells[3] = "Stock".into();
    let book = read(&workbook(&rows, true).unwrap()).unwrap();
    assert_eq!(book.len(), 2);
    let ask = |question, sheet| analyze(&book, question, Some(sheet), None).unwrap();
    let total = ask("Total Cost", "Photo 1");
    assert!(total.summary.starts_with("1371.2 "), "{}", total.summary);
    let stock = ask("Total Stock", "Photo 2");
    assert!(stock.summary.starts_with("1371.2 "), "{}", stock.summary);
}

fn package(sheet: &str) -> Vec<u8> {
    styled(sheet, "<styleSheet/>")
}

fn styled(sheet: &str, styles: &str) -> Vec<u8> {
    use std::io::{Cursor, Write};
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, xml) in [
        (
            "xl/workbook.xml",
            r#"<workbook><sheets><sheet id="1" name="Rates"/></sheets></workbook>"#,
        ),
        (
            "xl/_rels/workbook.xml.rels",
            r#"<Relationships><Relationship Id="1" Target="/xl/worksheets/sheet1.xml"/></Relationships>"#,
        ),
        ("xl/worksheets/sheet1.xml", sheet),
        ("xl/styles.xml", styles),
    ] {
        zip.start_file(name, options).expect("start fixture part");
        zip.write_all(xml.as_bytes()).expect("write fixture part");
    }
    zip.finish().expect("finish fixture").into_inner()
}

/// What PR3 reads from one cell with this number format. `format` is a built-in
/// format number or a custom code.
fn shown(format: &str, value: &str) -> String {
    let (id, custom) = match format.parse::<u32>() {
        Ok(id) => (id, String::new()),
        Err(_) => (
            164,
            format!(r#"<numFmts><numFmt numFmtId="164" formatCode="{format}"/></numFmts>"#),
        ),
    };
    let styles = format!(
        r#"<styleSheet>{custom}<cellXfs><xf numFmtId="0"/><xf numFmtId="{id}"/></cellXfs></styleSheet>"#
    );
    let sheet = format!(
        r#"<worksheet><sheetData>
        <row r="1"><c r="A1" t="str"><v>Name</v></c><c r="B1" t="str"><v>Value</v></c></row>
        <row r="2"><c r="A2" t="str"><v>Ada</v></c><c r="B2" s="1"><v>{value}</v></c></row>
        <row r="3"><c r="A3" t="str"><v>Sam</v></c><c r="B3"><v>7</v></c></row>
    </sheetData></worksheet>"#
    );
    let book = read(&styled(&sheet, &styles)).expect("one odd cell keeps the workbook readable");
    assert_eq!(book[0].rows[1].get(1), "7");
    book[0].rows[0].get(1).to_owned()
}

#[test]
fn totals_past_24_hours_and_negative_times_are_read() {
    const FORTY_HOURS: &str = "1.6666666666666667";
    for format in ["46", "[h]:mm", "[hh]:mm:ss", "[mm]:ss", "[Red][h]:mm"] {
        assert_eq!(shown(format, FORTY_HOURS), "40:00:00", "{format}");
    }
    // A time of day starts again at midnight, as in Excel.
    for format in ["20", "h:mm", "[$-409]h:mm AM/PM"] {
        assert_eq!(shown(format, FORTY_HOURS), "16:00:00", "{format}");
    }
    assert_eq!(shown("21", "-0.041666666666666664"), "-01:00:00");
    assert_eq!(shown("[h]:mm", "-1.25"), "-30:00:00");
    assert_eq!(shown("21", "-0.0000001"), "00:00:00");
}

#[test]
fn a_month_name_is_a_date_but_a_unit_is_not() {
    for format in ["14", "mmm", "mmmm yyyy", "d/m/yy"] {
        assert_eq!(shown(format, "45000"), "2023-03-15", "{format}");
    }
    assert_eq!(shown("m/d/yy h:mm", "45000.5"), "2023-03-15 12:00:00");
    assert_eq!(shown("0.0m", "45000"), "45000");
    assert_eq!(shown("0 &quot;[h]&quot;", "1.5"), "1.5");
}

#[test]
fn percentages_lose_only_their_rounding_tail() {
    assert_eq!(shown("10", "4.4999999999999998E-2"), "4.5%");
    assert_eq!(shown("9", "0.07"), "7%");
    assert_eq!(shown("10", "-0.125"), "-12.5%");
    assert_eq!(shown("10", "0"), "0%");
    assert_eq!(shown("10", "1E-400"), "0%");
    assert!(shown("10", "5.5511151231257827E-17").starts_with("0.0000000000000055"));
}

#[test]
fn a_value_its_format_cannot_show_stays_a_number() {
    assert_eq!(shown("14", "-5"), "-5");
    assert_eq!(shown("22", "3000000"), "3000000");
    assert_eq!(shown("21", "1E+300"), "1E+300");
    assert_eq!(shown("10", "1E+300"), "1E+300");
}

#[test]
fn a_rounding_leftover_still_counts_as_a_number() {
    let book = read(&package(
        r#"<worksheet><sheetData>
        <row r="1"><c t="str"><v>Amount</v></c></row>
        <row r="2"><c><v>5.5511151231257827E-17</v></c></row>
        <row r="3"><c><v>8</v></c></row>
    </sheetData></worksheet>"#,
    ))
    .unwrap();
    let answer = analyze(&book, "total amount", None, None).unwrap();
    assert!(answer.summary.contains("2 of 2 rows"), "{}", answer.summary);
}

#[test]
fn malformed_tables_and_unsafe_xml_are_rejected() {
    for row in [
        r#"<row r="1"><c r="XFD1"><v>1</v></c></row>"#,
        r#"<row r="1048577"><c><v>42</v></c></row>"#,
        r#"<row><c t="s"><v>75</v></c></row>"#,
        r#"<row><c r="B1"><v>1</v></c><c r="A1"><v>2</v></c></row>"#,
    ] {
        assert!(
            read(&package(&format!(
                "<worksheet><sheetData>{row}</sheetData></worksheet>"
            )))
            .is_err()
        );
    }
    assert!(
        read(&package(
            r#"<!DOCTYPE worksheet [<!ENTITY example "test">]><worksheet><sheetData/></worksheet>"#
        ))
        .is_err()
    );
}

#[test]
fn uncached_formulas_are_not_recalculated_and_hidden_rows_are_disclosed() {
    let book = read(&package(
        r#"<worksheet><sheetData>
        <row r="1"><c t="str"><v>Amount</v></c></row>
        <row r="3"><c><f>2+2</f></c><c t="str"><v>abc</v></c></row>
        <row r="8" hidden="1"><c><v>8</v></c></row>
    </sheetData></worksheet>"#,
    ))
    .unwrap();
    let a = analyze(&book, "total amount", None, None).unwrap();
    assert!(a.notes.iter().any(|n| n.contains("1 without saved")));
    assert!(a.notes.iter().any(|n| n.contains("1 hidden")));
    assert_eq!(a.rows[0][1], "8");
    assert_eq!(book[0].rows[1].number, 8);
}

#[test]
fn ambiguous_requests_do_not_choose_an_arbitrary_measure() {
    assert_eq!(ask("sum revenue and cost").title, "Check the question");
    assert_eq!(ask("sum BTC revenue").title, "Check the question");
    assert_eq!(
        ask("sum revenue where Price > 1 and Amount < 10").title,
        "Check the question"
    );
    assert_eq!(ask("missing revenue and cost").title, "Check the question");
    let book = read(TRADE).unwrap();
    assert_eq!(
        analyze(
            &book,
            "compare January and February",
            Some("January"),
            Some("Revenue")
        )
        .unwrap()
        .title,
        "Comparison of column totals"
    );
    assert_eq!(
        analyze(&book, "total fees", None, Some("Revenue"))
            .unwrap()
            .title,
        "Check the question"
    );
}

#[test]
fn followup_review_locates_exclusions_after_the_old_notes_limit() {
    let rows = (0..32)
        .map(|r| pr3_workbook::Row {
            number: r + 1,
            cells: (0..18)
                .map(|i| {
                    let skipped = [0, 0, 2, 1, 1, 1, 0, 2, 1, 1, 1, 0, 9, 2, 1, 2, 0, 0][i];
                    if r > 0 && r <= skipped {
                        "heading".into()
                    } else {
                        "13.25".into()
                    }
                })
                .collect(),
        })
        .collect();
    let book = [pr3_workbook::Sheet::from_rows("Sheet1".into(), rows).unwrap()];
    let summary = analyze(&book, "summary", None, None).unwrap();
    assert_eq!(summary.rows[14][7], "1");
    assert_eq!(summary.rows[15][7], "2");
    assert!(summary.notes.iter().any(|s| s.contains("24 nonblank")));
    for prompt in [
        "is it correct?",
        "where is the issue?",
        "please review this workbook",
        "revise and re-generate the correct one",
    ] {
        let a = analyze(&book, prompt, None, None).unwrap();
        assert!(a.summary.contains("24 nonblank"), "{}", a.summary);
        assert_eq!(a.rows[0][0], "Column M");
        assert!(a.rows[0][2].contains("M10"));
        assert!(a.rows.iter().any(|r| r[2].contains("O2")));
        assert!(a.rows.iter().any(|r| r[2].contains("P3")));
        assert!(a.edits.is_empty());
    }
}

#[test]
fn review_separates_formula_errors_missing_results_and_possible_double_counts() {
    let book = read(&package(
        r###"<worksheet><sheetData>
        <row><c t="str"><v>Amount</v></c></row>
        <row><c><v>20</v></c></row>
        <row><c><f>A2*2</f><v>40</v></c></row>
        <row><c><f>SUM(A2:A3)</f><v>60</v></c></row>
        <row><c t="e"><f>#REF!</f><v>#REF!</v></c></row>
        <row><c><f>SUM(B2:B5)</f></c></row>
    </sheetData></worksheet>"###,
    ))
    .unwrap();
    let a = analyze(&book, "is it correct?", None, None).unwrap();
    for (address, issue) in [
        ("A4", "double count"),
        ("A5", "Excel error"),
        ("A6", "No saved"),
    ] {
        assert!(
            a.rows
                .iter()
                .any(|r| r[0] == address && r[1].contains(issue)),
            "{:?}",
            a.rows
        );
    }
    let details = analyze(&book, "what is the formula in A3?", None, None).unwrap();
    assert_eq!(details.rows[0][3], "=A2*2");
}

#[test]
fn model_context_contains_selected_data_and_recent_history_only() {
    let book = read(TRADE).unwrap();
    let history = [pr3_workbook::Exchange {
        question: "Total revenue by region".into(),
        answer: "East was 240.2".into(),
    }];
    let answer =
        pr3_workbook::ask(&book, "Why might that be?", Some("January"), None, &history).unwrap();
    let text = answer.prompt.unwrap().user_message();
    assert!(text.contains("East was 240.2") && text.contains("D2=120.1"));
    assert!(!text.contains("SOL") && !text.contains("Hidden"));
    assert!(
        pr3_workbook::ask(&book, "sum Revenue", None, None, &history)
            .unwrap()
            .prompt
            .is_none()
    );
    let a = pr3_workbook::ask(&book, "Where is the issue?", None, None, &history).unwrap();
    assert!(a.answer.rows.iter().any(|row| row[2].contains("E4")));
    assert!(a.answer.rows.iter().any(|row| row[0] == "Rows 2, 5"));
}

#[test]
fn corrected_copy_preserves_other_tabs_formulas_styles_and_literal_strings() {
    let book = read(TRADE).unwrap();
    let a = analyze(
        &book,
        "Set E4 to 10.25; change A2 to =1+1; Set H3 to 000001",
        None,
        None,
    )
    .unwrap();
    assert_eq!(a.edits.len(), 3);
    let copy = pr3_workbook::revise(TRADE, &a.edits).unwrap();
    let revised = read(&copy).unwrap();
    assert_eq!(revised[0].rows[2].get(4), "10.25");
    assert_eq!(revised[0].rows[0].get(0), "=1+1");
    assert_eq!(revised[0].rows[1].get(7), "000001");
    assert_eq!(revised[0].rows[0].get(6), "2026-01-01");
    assert_eq!(revised[1].rows[0].get(0), "SOL");
    assert_eq!(book[0].rows[2].get(4), "");
    // A reader that cannot calculate formulas can still display the
    // independently recomputed results on both tabs.
    assert_eq!(revised[0].rows[0].get(8), "0.8125");
    assert_eq!(revised[1].rows[0].get(8), "190");
    assert!(
        analyze(&book, "Set I2 to 7", None, None)
            .unwrap()
            .edits
            .is_empty()
    );
    assert!(pr3_workbook::revise(&copy, &a.edits).is_err());
    let mut tampered = a.edits;
    tampered[0].cell = "A2\"/>".into();
    assert!(pr3_workbook::revise(TRADE, &tampered).is_err());
}

#[test]
fn model_review_cannot_cite_unreported_cells_or_use_history_as_verification() {
    let history = [pr3_workbook::Exchange {
        question: "Is I5 blank?".into(),
        answer: "Please check I5.".into(),
    }];
    let prompt = pr3_workbook::ask(
        &read(TRADE).unwrap(),
        "Where is the issue?",
        Some("January"),
        None,
        &history,
    )
    .unwrap()
    .prompt
    .unwrap();
    assert!(pr3_workbook::supported(
        "Check E4 and I4.",
        &prompt.evidence
    ));
    assert!(!pr3_workbook::supported("Check $I$5.", &prompt.evidence));
    assert!(!pr3_workbook::supported("Check I40.", &prompt.evidence));
    let a = ask("Please fill missing Cost with 10");
    assert_eq!(a.edits.len(), 1);
    assert_eq!(a.edits[0].cell, "E4");
    assert_eq!(a.edits[0].value, "10");
    assert!(
        ask("Please fix it and regenerate the correct one")
            .edits
            .is_empty()
    );
    assert_eq!(ask("Can you set E4 to 19.1?").edits[0].value, "19.1");
}

#[test]
fn literal_values_do_not_select_a_different_sheet_or_supply_stale_context() {
    let book = read(TRADE).unwrap();
    for q in [
        "Set A2 to February",
        "A2=February",
        "Can you change A2 to February?",
        "A2 should be February",
    ] {
        let a = analyze(&book, q, Some("January"), None).unwrap();
        assert_eq!(a.sheet, "January");
        assert_eq!(a.edits[0].before, "BTC");
        let copy = pr3_workbook::revise(TRADE, &a.edits).unwrap();
        let revised = read(&copy).unwrap();
        assert_eq!(revised[0].rows[0].get(0), "February");
        assert_eq!(revised[1].rows[0].get(0), "SOL");
    }
    assert_eq!(ask("Find February").sheet, "January");
    assert_eq!(
        ask("Fill missing Region with February").edits[0].sheet,
        "January"
    );
    assert!(analyze(&book, "Set A2 to BTC", Some("missing"), None).is_err());
    let prior = [pr3_workbook::Exchange {
        question: "January only".into(),
        answer: "private detail".into(),
    }];
    let result =
        pr3_workbook::ask(&book, "Explain February", Some("January"), None, &prior).unwrap();
    assert_eq!(result.answer.sheet, "February");
    assert!(
        !result
            .prompt
            .unwrap()
            .user_message()
            .contains("private detail")
    );
    let invalid = pr3_workbook::ask(&book, "Please change I2 to 3", None, None, &[]).unwrap();
    assert!(invalid.prompt.is_none());
    assert!(invalid.answer.summary.contains("formula"));
}

#[test]
fn pending_changes_can_be_restored_without_saving_a_no_op() {
    assert_eq!(ask("Set B3 to 2.5").unchanged, ["B3"]);
    let combined = ask("Set B3 to 2.5; set A2 to ETH");
    assert_eq!(combined.unchanged, ["B3"]);
    assert_eq!(combined.edits[0].cell, "A2");
    let conflicting = ask("Set B3 to 2.5; set B3 to 2");
    assert!(conflicting.unchanged.is_empty() && conflicting.edits.is_empty());
    assert_eq!(conflicting.title, "Check the question");
}

#[test]
fn products_use_named_columns_and_conditions_do_not_drop_operators() {
    for q in [
        "multiply Revenue by Amount",
        "Revenue times Amount",
        "Revenue multiplied by Amount",
    ] {
        let a = ask(q);
        assert_eq!(a.title, "Total · Revenue × Amount");
        assert!(a.summary.starts_with("685.55 "), "{}", a.summary);
    }
    for q in [
        "multiply Revenue by Tax",
        "Total column B and column C",
        "count rows where Amount > 0 and Amount <= 1",
    ] {
        assert_eq!(ask(q).title, "Check the question", "{q}");
    }
    assert!(
        ask("count rows where Amount is greater than 1")
            .summary
            .starts_with("1 ")
    );
    assert!(
        ask("sum revenue where Amount is below 1")
            .summary
            .starts_with("240.2 ")
    );
}

#[test]
fn manual_edits_rebuild_only_verified_results_from_current_inputs() {
    let input = package(
        r#"<worksheet><sheetData>
        <row r="1"><c r="A1" t="str"><v>Units</v></c><c r="B1" t="str"><v>Cost</v></c></row>
        <row r="2"><c r="A2"><v>2</v></c><c r="B2"><v>3</v></c>
          <c r="C2"><f>A2*B2</f><v>6</v></c>
          <c r="D2"><f>ABS(A2)</f><v>2</v></c></row>
        <row r="3"><c r="C3"><v>1</v></c></row>
        <row r="4"><c r="C4"><f>SUM(C2:C3)</f><v>7</v></c>
          <c r="D4"><f>SUM(D2:D3)</f><v>2</v></c></row>
        </sheetData></worksheet>"#,
    );
    let book = read(&input).unwrap();
    let changes = analyze(&book, "Set A2 to 4", None, None).unwrap();
    let copy = pr3_workbook::revise(&input, &changes.edits).unwrap();
    let after = read(&copy).unwrap();
    assert_eq!(after[0].rows[0].get(2), "12");
    assert_eq!(after[0].rows[2].get(2), "13");
    assert_eq!(after[0].rows[0].get(3), "");
    assert_eq!(after[0].rows[2].get(3), "");
    assert_eq!(
        analyze(&after, "Show D2", None, None).unwrap().rows[0][3],
        "=ABS(A2)"
    );
}

#[test]
fn revised_previews_follow_dependencies_without_reusing_stale_or_circular_values() {
    let input = package(
        r#"<worksheet><sheetData>
        <row r="1"><c r="A1" t="str"><v>Units</v></c><c r="B1" t="str"><v>Cost</v></c></row>
        <row r="2"><c r="A2"><v>2</v></c><c r="B2"><v>3</v></c>
          <c r="C2"><f>SUM(D2:D3)</f><v>99</v></c><c r="D2"><f>$A$2*B2</f><v>6</v></c>
          <c r="E2"><f>AVERAGE(D2:D3)</f></c><c r="F2"><f>C2/A2</f></c>
          <c r="G2"><f>MIN(D2:D3)</f></c><c r="H2"><f>MAX(D2:D3)</f></c>
          <c r="I2"><f>J2+A2</f><v>88</v></c><c r="J2"><f>I2+B2</f><v>89</v></c>
          <c r="K2"><f>A2/B3</f><v>90</v></c><c r="L2"><f>SUM(I2:K2)</f></c></row>
        <row r="3"><c r="A3"><v>4</v></c><c r="B3"><v>0</v></c>
          <c r="D3"><f>A3+B3</f><v>77</v></c></row>
        </sheetData></worksheet>"#,
    );
    let book = read(&input).unwrap();
    let changes = analyze(&book, "Set A2 to 4", None, None).unwrap();
    let copy = pr3_workbook::revise(&input, &changes.edits).unwrap();
    let after = read(&copy).unwrap();
    let row = &after[0].rows[0];
    assert_eq!(
        (0..12).map(|c| row.get(c)).collect::<Vec<_>>(),
        ["4", "3", "16", "12", "8", "4", "4", "12", "", "", "", ""]
    );
}

#[test]
fn formula_only_rows_are_preserved_and_excluded_from_blank_edits() {
    let input = package(
        r#"<worksheet><sheetData>
        <row><c t="str"><v>Cost</v></c><c t="str"><v>Label</v></c></row>
        <row><c><f>1+1</f></c></row>
        <row><c r="B3" t="str"><v>Missing</v></c></row>
        <row><c t="e"><f>4/A3</f><v>#DIV/0!</v></c></row>
    </sheetData></worksheet>"#,
    );
    let book = read(&input).unwrap();
    let query = |q| analyze(&book, q, None, None).unwrap();
    assert_eq!(query("What is the formula in A2?").rows[0][3], "=1+1");
    assert_eq!(query("Missing Cost").rows[0], ["Cost", "1", "3"]);
    let edits = query("Fill missing Cost with 2").edits;
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].cell, "A3");
    let copy = pr3_workbook::revise(&input, &edits).unwrap();
    let revised = read(&copy).unwrap();
    let review = analyze(&revised, "Review", None, None).unwrap();
    assert!(
        review
            .rows
            .iter()
            .any(|row| row[0] == "A4" && row[1] == "No saved formula result")
    );
    assert!(!review.summary.contains("Excel errors"));
}

#[test]
fn revisions_do_not_write_invisible_merged_values_or_overwrite_array_results() {
    for sheet in [
        r#"<worksheet><sheetData><row><c><v>1</v></c><c><v>2</v></c></row></sheetData><mergeCells><mergeCell ref="A1:B1"/></mergeCells></worksheet>"#,
        r#"<worksheet><sheetData><row><c><f t="array" ref="A1:B1">TRANSPOSE(D1:D2)</f><v>1</v></c><c><v>2</v></c></row></sheetData></worksheet>"#,
    ] {
        let input = package(sheet);
        let edits = analyze(&read(&input).unwrap(), "Set B1 to 3", None, None)
            .unwrap()
            .edits;
        assert_eq!(edits.len(), 1);
        assert!(pr3_workbook::revise(&input, &edits).is_err());
    }
}

// Synthetic stock counts. Rows 5 and 9 are independent subtotals. The file
// uses prefixed SpreadsheetML and omits blank <c> elements entirely.
const SECTIONS: &[u8] = include_bytes!("sections.xlsx");

#[test]
fn reviewed_formulas_round_trip_in_the_original_sheet_with_mobile_results() {
    let book = read(SECTIONS).unwrap();
    let review = analyze(&book, "find issues", None, None).unwrap();
    assert!(review.edits.is_empty());
    assert_eq!(review.rows.len(), 4);
    assert!(!review.summary.contains("double count"));
    let fixed = pr3_workbook::ask(
        &book,
        "fix it and export the revised file",
        Some("Stock"),
        None,
        &[pr3_workbook::Exchange {
            question: "find issues".into(),
            answer: review.summary,
        }],
    )
    .unwrap();
    assert!(fixed.prompt.is_none());
    let edits = fixed.answer.edits;
    assert_eq!(edits.len(), 4);
    assert!(edits.iter().all(|e| {
        e.formula
            && e.before.is_empty()
            && review
                .rows
                .iter()
                .any(|row| row[0] == e.cell && row[2] == e.value)
    }));
    let copy = pr3_workbook::revise(SECTIONS, &edits).unwrap();
    let after = read(&copy).unwrap();
    assert_eq!(after[0].name, "Stock");
    for (cell, value, f) in [
        ("H3", "14", "=C3+E3"),
        ("E9", "5", "=SUM(E7:E8)"),
        ("F9", "45", "=C9-D9"),
        ("G9", "50", "=F9+E9"),
        ("G5", "27", "=F5+E5"),
    ] {
        let answer = analyze(&after, &format!("Show {cell}"), None, None).unwrap();
        assert_eq!(answer.rows[0][2..], [value, f]);
    }
    assert!(
        analyze(&after, "fix it", None, None)
            .unwrap()
            .edits
            .is_empty()
    );
    assert!(pr3_workbook::revise(&copy, &edits).is_err());
    let mut forged = edits.clone();
    forged[0].value = "=HYPERLINK(\"https://example.invalid\")".into();
    assert!(pr3_workbook::revise(SECTIONS, &forged).is_err());
    assert!(pr3_workbook::revise(SECTIONS, &edits[1..]).is_err());
    let mut literal = edits[0].clone();
    literal.formula = false;
    let text_copy = pr3_workbook::revise(SECTIONS, &[literal]).unwrap();
    let text = analyze(&read(&text_copy).unwrap(), "Show E9", None, None).unwrap();
    assert_eq!(text.rows[0][2..], ["=SUM(E7:E8)", ""]);
}

#[test]
fn repairs_require_matching_local_evidence_and_leave_unrelated_cells_alone() {
    for expression in ["A4-B4", "$A4*B4", "A4*B4+1", "Other!A4*B4", "A4*B4"] {
        let bytes = package(&format!(
            r#"<worksheet><sheetData>
        <row r="2"><c r="A2"><v>2</v></c><c r="B2"><v>3</v></c><c r="C2" cm="1"><f t="array" ref="C2">A2*B2</f><v>6</v></c></row>
        <row r="3"><c r="A3"><v>5</v></c><c r="B3"><v>6</v></c><c r="C3" s="3"/><c r="D3"><f>UNSUPPORTED(A3)</f><v>100</v></c></row>
        <row r="4"><c r="A4"><v>4</v></c><c r="B4"><v>5</v></c><c r="C4"><f>{expression}</f><v>20</v></c></row>
        </sheetData></worksheet>"#
        ));
        let book = read(&bytes).unwrap();
        let a = analyze(&book, "fix the issues", None, None).unwrap();
        if expression != "A4*B4" {
            assert!(a.edits.is_empty());
            continue;
        }
        assert_eq!(a.edits.len(), 1);
        let copy = pr3_workbook::revise(&bytes, &a.edits).unwrap();
        let after = read(&copy).unwrap();
        assert_eq!(after[0].rows[1].get(2), "30");
        assert_eq!(after[0].rows[1].get(3), "");
        assert_eq!(after[0].rows[0].get(2), "6");
    }
}

#[test]
fn repeated_subtotals_are_visible_but_do_not_inflate_their_inputs() {
    let book = read(SECTIONS).unwrap();
    let query = |q| analyze(&book, q, None, None).unwrap();
    assert_eq!(query("total column C").rows[0][1], "100");
    assert_eq!(query("sum In").rows[0][1], "100");
    assert_eq!(query("Summary").rows[0][2], "100");
    assert_eq!(query("Top 1 In").rows[0][1], "50");
    assert_eq!(query("total Balance").rows[0][1], "24");
    assert_eq!(query("Show C5").rows[0][2], "40");
    assert_eq!(query("find issues in this workbook").rows.len(), 4);
    assert_eq!(query("count rows").summary, "5 · 5 of 5 rows");
}

#[test]
fn section_totals_in_the_first_column_and_numeric_text() {
    let source = r#"<worksheet><sheetData>
    <row r="1"><c r="A1" t="str"><v>Item</v></c><c r="B1" t="str"><v>Qty</v></c></row>
    <row r="2"><c r="B2"><v>3</v></c><c r="C2"><v>4</v></c><c r="D2"><v>5</v></c></row>
    <row r="3"><c r="A3" t="str"><v>Total</v></c><c r="B3"><f>SUM(B2:B2)</f><v>3</v></c><c r="C3"><f>SUM(C2:C2)</f><v>4</v></c><c r="D3"><f>SUM(D2:D2)</f><v>5</v></c></row>
    <row r="4"><c r="B4"><v>5</v></c><c r="C4"><v>6</v></c><c r="D4"><v>7</v></c></row>
    <row r="5"><c r="A5" t="str"><v>Total</v></c><c r="B5"><f>SUM(B4:B4)</f><v>5</v></c><c r="C5"><f>SUM(C4:C4)</f><v>6</v></c></row>
    </sheetData></worksheet>"#;
    let book = read(&package(source)).unwrap();
    assert_eq!(
        analyze(&book, "sum Qty", None, None).unwrap().rows[0][1],
        "8"
    );
    let edits = analyze(&book, "fix it", None, None).unwrap().edits;
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].cell, "D5");
    // Excel SUM ignores text, even when the text looks numeric to PR3.
    let as_text = source.replace("r=\"D4\"", "r=\"D4\" t=\"str\"");
    let other = read(&package(&as_text)).unwrap();
    assert!(
        analyze(&other, "fix it", None, None)
            .unwrap()
            .edits
            .is_empty()
    );
    assert!(pr3_workbook::revise(&package(&as_text), &edits).is_err());
    // Repeated labels alone do not establish a section. Keep the normal
    // footer rule when there is no evidence for the final range.
    let unverified = source.replace("<f>SUM(B4:B4)</f>", "");
    let plain = read(&package(&unverified)).unwrap();
    assert_eq!(plain[0].rows.last().unwrap().number, 4);
}

#[test]
fn column_repairs_are_limited_after_selecting_the_column() {
    let mut source = String::from("<worksheet><sheetData>");
    for n in 1..=41 {
        source.push_str(&format!(
            r#"<row r="{n}"><c r="A{n}"><v>2</v></c><c r="B{n}"><v>3</v></c>"#
        ));
        if n % 2 == 1 {
            source.push_str(&format!(r#"<c r="C{n}"><f>A{n}+B{n}</f><v>5</v></c><c r="D{n}"><f>A{n}*B{n}</f><v>6</v></c>"#));
        }
        source.push_str("</row>");
    }
    source.push_str("</sheetData></worksheet>");
    let bytes = package(&source);
    let book = read(&bytes).unwrap();
    let all = analyze(&book, "fix issues", None, None).unwrap();
    assert!(all.edits.is_empty());
    assert!(all.summary.contains("More than 32"));
    let answer = analyze(&book, "fix issues in column D", None, None).unwrap();
    assert_eq!(answer.edits.len(), 20);
    let copy = pr3_workbook::revise(&bytes, &answer.edits).unwrap();
    let after = read(&copy).unwrap();
    assert_eq!(after[0].rows[39].get(3), "6");
    assert_eq!(after[0].rows[39].get(2), "");
}

#[test]
fn pending_text_and_removed_inputs_cannot_silently_change_a_repair() {
    let book = read(SECTIONS).unwrap();
    for command in ["Set C3 to unknown", "Clear E3", "Set E7 to 0001"] {
        let mut edits = analyze(&book, "fix it", None, None).unwrap().edits;
        let manual = analyze(&book, command, None, None).unwrap();
        assert_eq!(manual.edits.len(), 1);
        edits.extend(manual.edits);
        assert!(pr3_workbook::revise(SECTIONS, &edits).is_err(), "{command}");
    }
    let ambiguous = analyze(
        &book,
        "Set C3 to 11 and export the revised file",
        None,
        None,
    )
    .unwrap();
    assert!(ambiguous.edits.is_empty());
}
