//! Standalone local batch job. Does not load the node config, contact a model,
//! open a socket, or accept paths from paired devices.
use pr3_photos::{MAX_PHOTOS, Scanner};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;

const MAX_FILE: u64 = 32 * 1024 * 1024;
pub fn convert(args: &[String]) -> Result<(), String> {
    let numbers = args.first().is_some_and(|a| a == "--numbers");
    let [target, photos @ ..] = &args[usize::from(numbers)..] else {
        return Err("Expected OUTPUT.xlsx and at least one input photo.".into());
    };
    let path = Path::new(target);
    if !path
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("xlsx"))
        || !(1..=MAX_PHOTOS).contains(&photos.len())
    {
        return Err("Choose a new .xlsx file and 1–12 PNG, JPEG or WebP photos.".into());
    }
    let engine = Scanner::new()?;
    let mut rows = Vec::new();
    for (i, file) in photos.iter().enumerate() {
        let mut data = Vec::new();
        let input = File::open(file).map_err(|e| format!("Photo {}: {e}", i + 1))?;
        if !input.metadata().map_err(|e| e.to_string())?.is_file() {
            return Err("Choose regular image files.".into());
        }
        input
            .take(MAX_FILE + 1)
            .read_to_end(&mut data)
            .map_err(|e| e.to_string())?;
        if data.len() as u64 > MAX_FILE {
            return Err("Maximum photo size is 32 MiB.".into());
        }
        let grid = engine
            .scan_file(&data)
            .map_err(|e| format!("Photo {}: {e}", i + 1))?;
        rows.extend(pr3_photos::rows((i + 1) as u16, grid));
        if rows.len() > pr3_photos::MAX_ROWS {
            return Err("Split the table into smaller workbooks.".into());
        }
    }
    let result = pr3_photos::workbook(&rows, numbers)?;
    let mut options = OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(path)
        .map_err(|e| format!("Cannot create output: {e}"))?;
    if let Err(e) = file.write_all(&result).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(e.to_string());
    }
    println!(
        "Wrote {} rows from {} photos. Check all digits against the originals.",
        rows.len(),
        photos.len()
    );
    Ok(())
}
