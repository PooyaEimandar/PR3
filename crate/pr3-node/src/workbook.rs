//! A local job, separate from the paired model service.
use std::{
    fs::File,
    io::{Read, Write},
    path::Path,
};

pub fn run(args: &[String]) -> Result<(), String> {
    let Some((input, rest)) = args.split_first() else {
        return Err("Expected INPUT.xlsx and an optional question.".into());
    };
    let mut args = rest;
    let mut model = None;
    let mut output = None;
    let mut sheet = None;
    while let [flag, value, tail @ ..] = args {
        match flag.as_str() {
            "--model" => model = Some(value),
            "--output" => output = Some(value),
            "--sheet" => sheet = Some(value.as_str()),
            _ => break,
        }
        args = tail;
    }
    if args.first().is_some_and(|arg| arg.starts_with("--")) {
        return Err(
            "Expected --sheet NAME, --output PATH or --model PATH before the question.".into(),
        );
    }
    let file = File::open(input).map_err(|e| e.to_string())?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("Choose a regular Excel workbook.".into());
    }
    let mut bytes = Vec::new();
    file.take(pr3_workbook::MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    let book = pr3_workbook::read(&bytes)?;
    let question = if args.is_empty() {
        "summary".into()
    } else {
        args.join(" ")
    };
    let mut answer = pr3_workbook::ask(&book, &question, sheet, None, &[])?;
    if let (Some(path), Some(prompt)) = (model, answer.prompt.take()) {
        answer.reply = Some(complete(Path::new(path), &prompt)?);
    }
    if let Some(dest) = output {
        if !input.to_ascii_lowercase().ends_with(".xlsx")
            || !dest.to_ascii_lowercase().ends_with(".xlsx")
        {
            return Err("Revisions require .xlsx files.".into());
        }
        let copy = pr3_workbook::revise(&bytes, &answer.answer.edits)?;
        let mut file = File::create_new(dest).map_err(|e| e.to_string())?;
        file.write_all(&copy).map_err(|e| e.to_string())?;
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&answer).map_err(|e| e.to_string())?
    );
    Ok(())
}

#[cfg(feature = "workbook-model")]
fn complete(path: &Path, prompt: &pr3_workbook::Prompt) -> Result<String, String> {
    let engine = pr3_llamacpp::Engine::load(path, pr3_llamacpp::EngineConfig::default())
        .map_err(|e| e.to_string())?;
    prompt.complete(&engine, &std::sync::atomic::AtomicBool::new(false))
}

#[cfg(not(feature = "workbook-model"))]
fn complete(_: &Path, _: &pr3_workbook::Prompt) -> Result<String, String> {
    Err("Build pr3-node with --features workbook-model to use a local GGUF.".into())
}
