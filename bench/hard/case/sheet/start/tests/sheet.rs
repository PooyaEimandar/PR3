use sheet::{Error, Sheet, Value};

fn sheet(cells: &[(&str, &str)]) -> Sheet {
    let mut sheet = Sheet::new();
    for (name, text) in cells {
        assert!(sheet.set(name, text), "{name}");
    }
    sheet
}

#[test]
fn adds_and_multiplies() {
    let s = sheet(&[("A1", "4"), ("A2", "=A1*2+1"), ("A3", "=1+2*3")]);
    assert_eq!(s.get("A2"), Value::Number(9.0));
    assert_eq!(s.get("A3"), Value::Number(7.0));
}

#[test]
fn powers_and_parentheses() {
    let s = sheet(&[("A1", "=2^3^2"), ("A2", "=(1+2)*3"), ("A3", "=-2^2")]);
    assert_eq!(s.get("A1"), Value::Number(512.0));
    assert_eq!(s.get("A2"), Value::Number(9.0));
    assert_eq!(s.get("A3"), Value::Number(-4.0));
}

#[test]
fn sums_a_range() {
    let s = sheet(&[
        ("A1", "1"),
        ("A2", "two"),
        ("B1", "3"),
        ("C1", "=SUM(A1:B2)"),
    ]);
    assert_eq!(s.get("C1"), Value::Number(4.0));
}

#[test]
fn notices_a_circle() {
    let s = sheet(&[("A1", "=B1"), ("B1", "=A1")]);
    assert_eq!(s.get("A1"), Value::Error(Error::Cycle));
}
