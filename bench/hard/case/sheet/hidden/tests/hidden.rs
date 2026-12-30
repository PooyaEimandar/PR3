use sheet::{Error, Sheet, Value};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

fn sheet(cells: &[(&str, &str)]) -> Sheet {
    let mut sheet = Sheet::new();
    for (name, text) in cells {
        assert!(sheet.set(name, text), "{name}");
    }
    sheet
}

fn one(formula: &str) -> Value {
    sheet(&[("Z9", formula)]).get("Z9")
}

fn number(formula: &str, want: f64) {
    match one(formula) {
        Value::Number(n) => assert!((n - want).abs() < 1e-9, "{formula} gave {n}, not {want}"),
        other => panic!("{formula} gave {other:?}, not {want}"),
    }
}

fn error(formula: &str, want: Error) {
    assert_eq!(one(formula), Value::Error(want), "{formula}");
}

#[test]
fn names() {
    let mut s = Sheet::new();
    for name in [
        "", "A", "1", "A0", "A01", "AAA1", "A10000", "A-1", "A 1", " A1", "Ä1", "A1B",
    ] {
        assert!(!s.set(name, "1"), "{name:?}");
        assert_eq!(s.get(name), Value::Empty, "{name:?}");
    }
    assert!(s.set("zz9999", "7"));
    assert_eq!(s.get("ZZ9999"), Value::Number(7.0));
    assert_eq!(s.get("zZ9999"), Value::Number(7.0));
}

#[test]
fn what_is_written() {
    let mut s = Sheet::new();
    for (text, want) in [
        (" 12 ", Value::Number(12.0)),
        ("-0.50", Value::Number(-0.5)),
        ("007", Value::Number(7.0)),
        ("inf", Value::Text("inf".into())),
        ("NaN", Value::Text("NaN".into())),
        ("1e3", Value::Text("1e3".into())),
        ("+5", Value::Text("+5".into())),
        (".5", Value::Text(".5".into())),
        ("5.", Value::Text("5.".into())),
        ("- 5", Value::Text("- 5".into())),
        ("-", Value::Text("-".into())),
        (" a b ", Value::Text(" a b ".into())),
        (" =1", Value::Text(" =1".into())),
        ("  ", Value::Empty),
        ("", Value::Empty),
    ] {
        assert!(s.set("A1", "9"));
        assert!(s.set("A1", text));
        assert_eq!(s.get("A1"), want, "{text:?}");
    }
}

#[test]
fn order_of_operations() {
    number("=2-3-4", -5.0);
    number("=100/10/5", 2.0);
    number("=2+3*4^2/8-1", 7.0);
    number("=2^-1", 0.5);
    number("=2^-1^2", 0.5);
    number("=2*-3", -6.0);
    number("=-2^2", -4.0);
    number("=(-2)^2", 4.0);
    number("=--3", 3.0);
    number("=2--3", 5.0);
    number("=-(1+2)*3", -9.0);
    number("=((((7))))", 7.0);
    number("= 1 +\t2 * ( 3 + 4 ) ", 15.0);
    number("=1.5*2", 3.0);
    number("=Q7+1", 1.0);
}

#[test]
fn unreadable() {
    for formula in [
        "=",
        "= ",
        "=1+",
        "=*1",
        "=1 2",
        "=(1",
        "=1)",
        "=()",
        "=1..2",
        "=.5",
        "=5.",
        "=1e3",
        "=A0",
        "=A01",
        "=AAA1",
        "=A10000",
        "=A 1",
        "=A",
        "=SUM",
        "=SUM()",
        "=SUM(1,)",
        "=SUM(,1)",
        "=SUM(1;2)",
        "=SUM(A1:)",
        "=SUM(A1:B2:C3)",
        "=SUM(A1:B2+1)",
        "=SUM(1:2)",
        "=A1:B2",
        "=(A1:B2)",
        "=AVG(1)",
        "=SUM(1)2",
        "=+1",
        "=2^",
        "=1+hello",
        "=\"a\"",
        "=1,2",
        "=#",
    ] {
        error(formula, Error::Syntax);
    }
    let s = sheet(&[("A1", "=1/0"), ("A2", "=A1+")]);
    assert_eq!(s.get("A2"), Value::Error(Error::Syntax));
}

#[test]
fn functions() {
    let s = sheet(&[
        ("A1", "3"),
        ("A2", "text"),
        ("B1", "-4"),
        ("B3", "=A1*2"),
        ("D1", "=sum(B3:A1)"),
        ("D2", "=Min(A1:B3)"),
        ("D3", "=MAX(A1:B3, 10-1)"),
        ("D4", "=COUNT(A1:B3)"),
        ("D5", "=COUNT(A2)"),
        ("D6", "=SUM(A2,A1)"),
        ("D7", "=MIN(C1:C9)+MAX(A2)"),
        ("D8", "=COUNT(A3:B1, 1+1, C5)"),
        ("D9", "=SUM(1,2*3,(4))^2"),
        ("E1", "=SUM(A3 : B1)"),
        ("E2", "=SUM(A2+1)"),
        ("E3", "=-SUM(A1)"),
        ("E4", "=MIN(5,A1)"),
    ]);
    for (name, want) in [
        ("D1", 5.0),
        ("D2", -4.0),
        ("D3", 9.0),
        ("D4", 3.0),
        ("D5", 0.0),
        ("D6", 3.0),
        ("D7", 0.0),
        ("D8", 4.0),
        ("D9", 121.0),
        ("E1", 5.0),
        ("E3", -3.0),
        ("E4", 3.0),
    ] {
        assert_eq!(s.get(name), Value::Number(want), "{name}");
    }
    assert_eq!(s.get("E2"), Value::Error(Error::Type));
}

#[test]
fn which_error_wins() {
    let s = sheet(&[
        ("A1", "text"),
        ("A2", "=1/0"),
        ("A3", "=1+"),
        ("B1", "=A1+A2"),
        ("B2", "=A2+A1"),
        ("B3", "=1/(A1*1)"),
        ("B4", "=(1/0)+A3"),
        ("B5", "=A3*(1/0)"),
        ("B6", "=SUM(A1:A3)"),
        ("B7", "=COUNT(A3,A2)"),
        ("B8", "=A1/0"),
        ("B9", "=5/Q1"),
        ("C1", "=1+A1^A2"),
    ]);
    for (name, want) in [
        ("B1", Error::Type),
        ("B2", Error::DivideByZero),
        ("B3", Error::Type),
        ("B4", Error::DivideByZero),
        ("B5", Error::Syntax),
        ("B6", Error::DivideByZero),
        ("B7", Error::Syntax),
        ("B8", Error::Type),
        ("B9", Error::DivideByZero),
        ("C1", Error::Type),
    ] {
        assert_eq!(s.get(name), Value::Error(want), "{name}");
    }
    let s = sheet(&[
        ("A2", "=1+"),
        ("B1", "=1/0"),
        ("C1", "=SUM(A1:B2)"),
        ("C2", "=SUM(B2:A1)"),
    ]);
    assert_eq!(s.get("C1"), Value::Error(Error::DivideByZero));
    assert_eq!(s.get("C2"), Value::Error(Error::DivideByZero));
    error("=0^-1", Error::Type);
    error("=(-8)^0.5", Error::Type);
    error("=10^400", Error::Type);
}

#[test]
fn circles() {
    let s = sheet(&[
        ("A1", "=A1"),
        ("B1", "=1/0+C1"),
        ("C1", "=D1*2"),
        ("D1", "=SUM(A5:B1)"),
        ("E1", "=1/0+B1"),
        ("F1", "=B1+1/0"),
        ("G1", "=COUNT(G1:G3)"),
        ("H1", "=H2+"),
        ("H2", "=H1"),
        ("I1", "=J1+J1"),
        ("J1", "=5"),
    ]);
    for name in ["A1", "B1", "C1", "D1", "F1", "G1"] {
        assert_eq!(s.get(name), Value::Error(Error::Cycle), "{name}");
    }
    assert_eq!(s.get("E1"), Value::Error(Error::DivideByZero));
    assert_eq!(s.get("H1"), Value::Error(Error::Syntax));
    assert_eq!(s.get("H2"), Value::Error(Error::Syntax));
    assert_eq!(s.get("I1"), Value::Number(10.0));
}

#[test]
fn changes_show_at_once() {
    let mut s = sheet(&[("A1", "1"), ("B1", "=A1*10"), ("C1", "=SUM(A1:B1)")]);
    assert_eq!(s.get("C1"), Value::Number(11.0));
    assert!(s.set("a1", "2"));
    assert_eq!(s.get("C1"), Value::Number(22.0));
    assert!(s.set("A1", "=C1"));
    assert_eq!(s.get("C1"), Value::Error(Error::Cycle));
    assert!(s.set("A1", ""));
    assert_eq!(s.get("C1"), Value::Number(0.0));
}

#[test]
fn a_long_column() {
    within(8, || {
        let mut s = Sheet::new();
        s.set("A1", "1");
        for row in 2..=9999 {
            s.set(&format!("A{row}"), &format!("=(A{0}+A{0})/2", row - 1));
        }
        assert_eq!(s.get("A9999"), Value::Number(1.0));
        s.set("A1", "=A9999");
        assert_eq!(s.get("A5000"), Value::Error(Error::Cycle));
        s.set("A1", "4");
        s.set("B1", "=SUM(ZZ9999:A1)");
        assert_eq!(s.get("B1"), Value::Error(Error::Cycle));
        s.set("B1", "=SUM(A9999:A1)");
        assert_eq!(s.get("B1"), Value::Number(4.0 * 9999.0));
    });
}

/// Fails if `work` is not done in time, without waiting for it.
fn within(seconds: u64, work: impl FnOnce() + Send + 'static) {
    let (done, wait) = mpsc::channel();
    let worker = thread::spawn(move || {
        work();
        let _ = done.send(());
    });
    match wait.recv_timeout(Duration::from_secs(seconds)) {
        Err(mpsc::RecvTimeoutError::Timeout) => panic!("not done after {seconds} seconds"),
        _ => worker.join().unwrap(),
    }
}
