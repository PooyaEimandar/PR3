#![allow(clippy::disallowed_macros)]
use pr3_workbook::{Row, Sheet, analyze};

#[test]
fn host_supplied_rows_support_filters_and_preserve_source_numbers() {
    let rows = [
        ["Symbol", "Amount"],
        ["ABC", "0.1"],
        ["DEF", "0.2"],
        ["Total", "0.3"],
    ]
    .into_iter()
    .enumerate()
    .map(|(i, cells)| Row {
        number: 4 + i as u32,
        cells: cells.into_iter().map(String::from).collect(),
    })
    .collect();
    let book = [Sheet::from_rows("Data".into(), rows).unwrap()];
    let ask = |q| analyze(&book, q, None, None).unwrap();
    assert_eq!(ask("sum amount").rows[0][1], "0.3");
    assert!(
        ask("sum amount")
            .notes
            .iter()
            .any(|n| n.contains("footer at row 7"))
    );
    assert_eq!(ask("top 1 by amount").rows[0], ["DEF", "0.2", "6"]);
    assert_eq!(ask("total Amount where Symbol = ABC").rows[0][1], "0.1");
    assert_eq!(
        ask("count rows where Amount > 5").summary,
        "0 matching rows"
    );
    assert_eq!(ask("total amount over 3").title, "Check the question");
    assert_eq!(ask("sum unknown").title, "Check the question");
}
