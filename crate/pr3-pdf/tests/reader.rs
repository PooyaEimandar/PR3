#![allow(clippy::disallowed_macros)]
// Blank page, selectable title, then the same printed table used by pr3-photos.
const MIXED: &[u8] = include_bytes!("mixed.pdf");

#[test]
fn mixed_pages_keep_original_positions_and_numbers() -> Result<(), String> {
    let mut progress = vec![];
    let document = pr3_pdf::read(MIXED, |page, total| {
        progress.push((page, total));
        Ok(())
    })?;
    assert_eq!(progress, [(3, 3)]);
    assert_eq!(document.pages.len(), 3);
    assert!(document.pages[0].is_empty());
    assert_eq!(document.pages[1], "Sample holdings");
    assert!(document.pages[2].contains("0.01234567"));
    assert!(document.pages[2].contains("2168.99"));
    assert_eq!(document.ocr_pages, [3]);
    Ok(())
}

#[test]
fn cancelled_scan_never_returns_a_partial_document() -> Result<(), String> {
    assert!(matches!(pr3_pdf::read(MIXED, |_,_| Err("stopped".into())), Err(e) if e == "stopped"));
    assert!(pr3_pdf::Reader::new(MIXED)?.finish().is_err());
    assert!(pr3_pdf::Reader::new(b"not a PDF").is_err());
    Ok(())
}

#[test]
fn invalid_source_image_is_rejected_before_render() -> Result<(), String> {
    let mut bytes = MIXED.to_vec();
    let height = bytes
        .windows(11)
        .position(|p| p == b"/Height 238")
        .ok_or("fixture")?;
    bytes[height..height + 11].copy_from_slice(b"/Height -10");
    assert!(matches!(pr3_pdf::Reader::new(&bytes), Err(e) if e.contains("invalid image")));
    Ok(())
}
