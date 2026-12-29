#![allow(clippy::disallowed_macros)]
use std::{fs, process::Command};

#[test]
fn offline_without_config_and_never_overwrites_an_existing_file() {
    let dir = std::env::temp_dir().join(format!("pr3-xlsx-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let input = dir.join("photo.png");
    let out = dir.join("data.xlsx");
    fs::write(
        &input,
        include_bytes!("../../pr3-photos/tests/portfolio.png"),
    )
    .unwrap();
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_pr3-node"))
            .current_dir(&dir)
            .env("PR3_NODE_CONFIG", dir.join("missing.toml"))
            .arg("photos-to-excel")
            .arg(&out)
            .arg(&input)
            .output()
            .unwrap()
    };
    assert!(run().status.success());
    let bytes = fs::read(&out).unwrap();
    assert!(bytes.starts_with(b"PK\x03\x04"));
    assert!(bytes.windows(10).any(|chunk| chunk == b"0.01234567"));
    assert!(!run().status.success());
    assert_eq!(fs::read(&out).unwrap(), bytes);
    fs::remove_file(&out).unwrap();
    fs::write(&input, b"invalid").unwrap();
    assert!(!run().status.success());
    assert!(!out.exists());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn pdf_cli_reports_physical_pages_without_a_config() {
    let result = Command::new(env!("CARGO_BIN_EXE_pr3-node"))
        .env("PR3_NODE_CONFIG", "missing.toml")
        .args(["read-pdf", "../pr3-pdf/tests/mixed.pdf"])
        .output()
        .unwrap();
    assert!(result.status.success());
    let document: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(document["ocr_pages"], serde_json::json!([3]));
    assert_eq!(document["pages"][1], "Sample holdings");
    assert!(
        document["pages"][2]
            .as_str()
            .unwrap()
            .contains("0.01234567")
    );
}
