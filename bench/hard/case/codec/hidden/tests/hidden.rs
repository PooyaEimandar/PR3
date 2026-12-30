use codec::{Error, Value, decode, encode};

fn sum(bytes: &[u8]) -> [u8; 4] {
    let mut sum = 1u32;
    for byte in bytes {
        sum = sum.wrapping_mul(31).wrapping_add(u32::from(*byte));
    }
    sum.to_le_bytes()
}

/// A whole message around the bytes of a value.
fn message(value: &[u8]) -> Vec<u8> {
    let mut bytes = b"PR3V\x02".to_vec();
    bytes.extend(value);
    let sum = sum(&bytes);
    bytes.extend(sum);
    bytes
}

fn both_ways(value: Value, bytes: &[u8]) {
    assert_eq!(encode(&value), message(bytes), "{value:?}");
    assert_eq!(decode(&message(bytes)), Ok(value));
}

fn refused(bytes: &[u8], want: Error) {
    assert_eq!(decode(&message(bytes)), Err(want), "{bytes:?}");
}

#[test]
fn numbers() {
    both_ways(Value::Int(0), &[3, 0]);
    both_ways(Value::Int(-1), &[3, 1]);
    both_ways(Value::Int(63), &[3, 126]);
    both_ways(Value::Int(-64), &[3, 127]);
    both_ways(Value::Int(64), &[3, 128, 1]);
    both_ways(Value::Int(8192), &[3, 128, 128, 1]);
    let most = [255; 9];
    both_ways(Value::Int(i64::MIN), &[&[3], &most[..], &[1]].concat());
    both_ways(
        Value::Int(i64::MAX),
        &[&[3, 254], &most[1..], &[1]].concat(),
    );
}

#[test]
fn texts_and_lists() {
    both_ways(Value::Text(String::new()), &[4, 0]);
    both_ways(
        Value::Text("é€".into()),
        &[4, 5, 0xc3, 0xa9, 0xe2, 0x82, 0xac],
    );
    both_ways(Value::List(vec![]), &[5, 0]);
    both_ways(
        Value::List(vec![
            Value::Bool(false),
            Value::Bool(true),
            Value::List(vec![Value::Null]),
        ]),
        &[5, 3, 1, 2, 5, 1, 0],
    );
    let long = "x".repeat(300);
    both_ways(
        Value::Text(long.clone()),
        &[&[4, 0xac, 2], long.as_bytes()].concat(),
    );
}

#[test]
fn maps() {
    both_ways(Value::Map(vec![]), &[6, 0]);
    let one = |k: &str, n| (k.to_string(), Value::Int(n));
    both_ways(
        Value::Map(vec![
            one("", 1),
            one("Z", 2),
            one("a", 3),
            one("ab", 4),
            one("é", 5),
        ]),
        &[
            6, 5, 0, 3, 2, 1, b'Z', 3, 4, 1, b'a', 3, 6, 2, b'a', b'b', 3, 8, 2, 0xc3, 0xa9, 3, 10,
        ],
    );
    let mixed = Value::Map(vec![one("b", 1), one("a", 2), one("b", 3), one("a", 4)]);
    assert_eq!(
        encode(&mixed),
        message(&[6, 2, 1, b'a', 3, 8, 1, b'b', 3, 6])
    );
    refused(&[6, 2, 1, b'b', 0, 1, b'a', 0], Error::Broken);
    refused(&[6, 2, 1, b'a', 0, 1, b'a', 0], Error::Broken);
    refused(&[6, 1, 1, 0xff, 0], Error::Broken);
    // The key is read before its value.
    refused(&[6, 2, 1, b'b', 0, 1, b'a', 9], Error::Broken);
}

#[test]
fn the_front() {
    for bytes in [&b""[..], b"P", b"PR3", b"PR3X\x02", b"pr3v\x02"] {
        assert_eq!(decode(bytes), Err(Error::NotOurs), "{bytes:?}");
    }
    assert_eq!(decode(b"PR3V"), Err(Error::Short));
    assert_eq!(decode(b"PR3V\x02"), Err(Error::Short));
    assert_eq!(decode(b"PR3V\x01"), Err(Error::Version(1)));
    assert_eq!(decode(b"PR3V\xff\x09\x09"), Err(Error::Version(255)));
}

#[test]
fn the_end() {
    let whole = message(&[5, 2, 0, 4, 2, b'h', b'i']);
    for length in 4..whole.len() {
        assert_eq!(
            decode(&whole[..length]),
            Err(Error::Short),
            "{length} bytes"
        );
    }
    let mut longer = whole.clone();
    longer.push(0);
    assert_eq!(decode(&longer), Err(Error::Extra));
    let mut wrong = whole.clone();
    *wrong.last_mut().unwrap() ^= 1;
    assert_eq!(decode(&wrong), Err(Error::Checksum));
    wrong.push(0);
    assert_eq!(decode(&wrong), Err(Error::Checksum));
}

#[test]
fn counts() {
    refused(&[3, 128, 0], Error::Broken);
    refused(&[3, 129, 128, 0], Error::Broken);
    refused(&[&[3], &[255; 9][..], &[2]].concat(), Error::Broken);
    refused(&[&[3], &[255; 9][..], &[129, 1]].concat(), Error::Broken);
    refused(&[&[3], &[128; 30][..]].concat(), Error::Broken);
    refused(&[4, 128, 0], Error::Broken);
    assert_eq!(decode(b"PR3V\x02\x03\x80"), Err(Error::Short));
}

#[test]
fn lengths_that_cannot_be() {
    let huge = [255, 255, 255, 255, 255, 255, 255, 255, 255, 1];
    for kind in [4, 5, 6] {
        refused(&[&[kind], &huge[..]].concat(), Error::Short);
        refused(&[&[kind], &huge[..], &[9, 9, 9]].concat(), Error::Short);
    }
    // Four bytes of checksum follow, so 5 is too many and 4 is not.
    refused(&[5, 5], Error::Short);
    refused(&[5, 6, 9], Error::Short);
    refused(&[5, 5, 9], Error::Broken);
    refused(&[4, 5, b'a'], Error::Short);
    refused(&[6, 1, 200, 1], Error::Short);
}

#[test]
fn what_is_broken() {
    for bytes in [
        &[7][..],
        &[255],
        &[5, 1, 9],
        &[4, 1, 0x80],
        &[4, 2, 0xc3, 0x28],
        &[4, 3, 0xed, 0xa0, 0x80],
    ] {
        refused(bytes, Error::Broken);
    }
}

#[test]
fn depth() {
    let nested = |n: usize, inner: &[u8]| [&[5, 1].repeat(n)[..], inner].concat();
    assert!(decode(&message(&nested(64, &[0]))).is_ok());
    assert!(decode(&message(&nested(63, &[6, 0]))).is_ok());
    refused(&nested(64, &[5, 0]), Error::Deep);
    refused(&nested(64, &[6, 0]), Error::Deep);
    refused(&nested(64, &[5, 128, 0]), Error::Deep);
    refused(&nested(64, &[9]), Error::Broken);
    refused(&nested(2_000_000, &[0]), Error::Deep);
    refused(&[6, 1, 0].repeat(500_000), Error::Deep);
    refused(
        &[&[5, 2, 5, 0][..], &nested(63, &[5, 0])].concat(),
        Error::Deep,
    );
}

#[test]
fn any_bytes_at_all() {
    // A simple generator, so that every run is the same.
    let mut state = 7u64;
    let mut next = |below: u64| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) % below
    };
    let good = message(&[5, 3, 6, 1, 1, b'k', 4, 2, b'h', b'i', 3, 200, 1, 5, 2, 0, 2]);
    assert!(decode(&good).is_ok());
    for _ in 0..200_000 {
        let mut bytes = good.clone();
        for _ in 0..=next(3) {
            let at = next(bytes.len() as u64) as usize;
            bytes[at] = next(256) as u8;
        }
        bytes.truncate(1 + next(bytes.len() as u64) as usize);
        if let Ok(value) = decode(&bytes) {
            assert_eq!(encode(&value), bytes);
        }
    }
}
