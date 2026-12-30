use codec::{Error, Value, decode, encode};

#[test]
fn a_number_as_bytes() {
    let bytes = encode(&Value::Int(-3));
    assert_eq!(bytes[..7], [b'P', b'R', b'3', b'V', 2, 3, 5]);
    assert_eq!(decode(&bytes), Ok(Value::Int(-3)));
}

#[test]
fn values_come_back() {
    for value in [
        Value::Null,
        Value::Text("hallå".into()),
        Value::List(vec![Value::Bool(true), Value::Int(128)]),
        Value::Map(vec![("a".into(), Value::Int(1)), ("b".into(), Value::Null)]),
    ] {
        assert_eq!(decode(&encode(&value)), Ok(value));
    }
}

#[test]
fn bytes_that_end_too_early() {
    let bytes = encode(&Value::Text("hello".into()));
    assert_eq!(decode(&bytes[..8]), Err(Error::Short));
    assert_eq!(decode(&bytes[..2]), Err(Error::NotOurs));
}
