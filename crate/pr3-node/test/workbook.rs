#![allow(clippy::disallowed_macros)]
use std::process::Command;

#[test]
fn offline_workbook_command_needs_no_model_or_node_configuration() {
    let output = Command::new(env!("CARGO_BIN_EXE_pr3-node"))
        .env("PR3_NODE_CONFIG", "no-such-file.toml")
        .args([
            "analyze-excel",
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../pr3-workbook/tests/trades.xlsx"
            ),
            "Total Revenue by Region",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["sheet"], "January");
    assert_eq!(result["rows"][1][1], "240.2");
    assert_eq!(result["row_count"], 4);
}

#[test]
fn explicit_sheet_scopes_edits_and_unknown_sheets_fail() {
    let run = |sheet: &str| {
        Command::new(env!("CARGO_BIN_EXE_pr3-node"))
            .args([
                "analyze-excel",
                concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../pr3-workbook/tests/trades.xlsx"
                ),
                "--sheet",
                sheet,
                "Set A2 to January",
            ])
            .output()
            .unwrap()
    };
    let output = run("February");
    assert!(output.status.success());
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["edits"][0]["sheet"], "February");
    assert_eq!(json["edits"][0]["before"], "SOL");
    assert!(!run("missing").status.success());
}
