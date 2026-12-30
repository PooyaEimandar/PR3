#![allow(clippy::disallowed_macros, clippy::unwrap_used)]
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

type Image<'a> = (u32, u32, &'a str, Vec<u8>);

/// The first page has words, every other page draws what `draw` says.
fn pdf(images: &[Image], drawings: &[String]) -> Vec<u8> {
    let stream = |dict: &str, data: &[u8]| {
        let mut object = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
        object.extend(data);
        object.extend(b"\nendstream");
        object
    };
    // Enough words that the page needs no scan.
    let words = format!(
        "BT /F1 11 Tf 14 TL 50 780 Td (Words of its own) Tj {} ET",
        "T* (and more of them on every line) Tj ".repeat(5)
    );
    let mut objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        Vec::new(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        stream("", words.as_bytes()),
    ];
    let mut names = String::new();
    for (n, (w, h, more, data)) in images.iter().enumerate() {
        objects.push(stream(
            &format!("/Type /XObject /Subtype /Image /Width {w} /Height {h} {more}"),
            data,
        ));
        names += &format!("/Im{n} {} 0 R ", objects.len());
    }
    // As many scanners do, every page lists the images of all pages.
    let resources = format!("<< /Font << /F1 3 0 R >> /XObject << {names} >> >>");
    let mut contents = vec![4];
    for drawing in drawings {
        objects.push(stream("", drawing.as_bytes()));
        contents.push(objects.len());
    }
    let mut kids = String::new();
    for content in &contents {
        objects.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents {content} 0 R >>"
            )
            .into_bytes(),
        );
        kids += &format!("{} 0 R ", objects.len());
    }
    objects[1] = format!(
        "<< /Type /Pages /Resources {resources} /Count {} /Kids [{kids}] >>",
        contents.len()
    )
    .into_bytes();
    let mut file = b"%PDF-1.5\n".to_vec();
    let mut offsets = Vec::new();
    for (n, object) in objects.iter().enumerate() {
        offsets.push(file.len());
        file.extend(format!("{} 0 obj\n", n + 1).as_bytes());
        file.extend(object);
        file.extend(b"\nendobj\n");
    }
    let table = file.len();
    file.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
    for offset in offsets {
        file.extend(format!("{offset:010} 00000 n \n").as_bytes());
    }
    file.extend(
        format!(
            "trailer << /Size {} /Root 1 0 R >>\nstartxref\n{table}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    file
}

fn draw(n: usize) -> String {
    format!("q 595 0 0 842 0 0 cm /Im{n} Do Q\n")
}

fn deflated(length: usize) -> Vec<u8> {
    use std::io::Write;
    let mut packed = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    let block = vec![0x55; 1 << 20];
    let mut left = length;
    while left > 0 {
        let now = left.min(block.len());
        packed.write_all(&block[..now]).unwrap();
        left -= now;
    }
    packed.finish().unwrap()
}

/// The pages that would be recognized, without recognizing them.
fn scanned(file: &[u8]) -> Result<(Vec<u32>, pr3_pdf::Document), String> {
    let mut reader = pr3_pdf::Reader::new(file)?;
    let mut pages = Vec::new();
    while let Some(page) = reader.next_scan() {
        reader.scan_next_with(|_, _, _| {
            pages.push(page);
            Ok(format!("Scan of page {page}"))
        })?;
    }
    Ok((pages, reader.finish()?))
}

const GRAY: &str = "/ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /FlateDecode";
const BLACK: &str = "/ColorSpace /DeviceGray /BitsPerComponent 1 /Filter /FlateDecode";

#[test]
fn a_page_that_cannot_be_scanned_does_not_cost_the_text_of_the_file() -> Result<(), String> {
    // A broken size, in the fixture's only scan.
    let mut bytes = MIXED.to_vec();
    let height = bytes
        .windows(11)
        .position(|p| p == b"/Height 238")
        .ok_or("fixture")?;
    bytes[height..height + 11].copy_from_slice(b"/Height -10");
    let (pages, document) = scanned(&bytes)?;
    assert!(pages.is_empty());
    assert_eq!(document.pages[1], "Sample holdings");
    assert_eq!(document.skipped_pages, [3]);

    let bomb = deflated(129 << 20);
    let named = |more: &'static str| (1000, 1000, more, bomb.clone());
    let images = [
        // A4 at 600 dpi is an ordinary scan; four times that is not.
        (4960, 7016, BLACK, deflated(620 * 7016)),
        (9920, 14032, BLACK, deflated(1240 * 14032)),
        // Small by their own account, whatever way they are packed.
        named(GRAY),
        named("/ColorSpace /DeviceGray /BitsPerComponent 8 /F /Fl"),
        // Without the header the data still unpacks.
        (1000, 1000, GRAY, bomb[2..].to_vec()),
        (
            60_000,
            1,
            "/ColorSpace /DeviceGray /BitsPerComponent 8",
            vec![7; 60_000],
        ),
    ];
    let drawings: Vec<_> = (0..images.len())
        .map(draw)
        // One large image is fine once or twice, not many times.
        .chain([draw(0).repeat(2), draw(0).repeat(10)])
        .collect();
    let (pages, document) = scanned(&pdf(&images, &drawings))?;
    assert_eq!(pages, [2, 8]);
    assert_eq!(document.skipped_pages, [3, 4, 5, 6, 7, 9]);
    assert!(document.pages[0].starts_with("Words of its own"));
    assert_eq!(document.pages[1], "Scan of page 2");
    assert_eq!(
        document.notice().ok_or("notice")?,
        "Pages 3–7, 9 were not scanned, so text in their images can’t be found."
    );
    // Nothing else in the file: say what helps.
    let mut alone = pdf(&images[1..2], &[draw(0)]);
    let words = alone.windows(3).position(|w| w == b"BT ").ok_or("words")?;
    let end = alone
        .windows(4)
        .position(|w| w == b" ET\n")
        .ok_or("words")?;
    alone[words..end + 3].fill(b' ');
    assert!(matches!(scanned(&alone), Err(e) if e.contains("300 dpi")));
    Ok(())
}

#[test]
fn a_long_file_keeps_its_text_and_scans_its_first_pages() -> Result<(), String> {
    let images: Vec<Image> = (0..70)
        .map(|_| (1240, 1754, BLACK, deflated(155 * 1754)))
        .collect();
    let drawings: Vec<_> = (0..70).map(draw).collect();
    let (pages, document) = scanned(&pdf(&images, &drawings))?;
    assert_eq!(pages, (2..=65).collect::<Vec<_>>());
    assert_eq!(document.skipped_pages, (66..=71).collect::<Vec<_>>());
    assert_eq!(document.pages.len(), 71);
    assert!(document.pages[0].starts_with("Words of its own"));
    assert_eq!(
        document.notice().ok_or("notice")?,
        "Pages 66–71 were not scanned, so text in their images can’t be found."
    );
    // Nothing missing, nothing to say.
    assert!(
        scanned(&pdf(&images[..1], &drawings[..1]))?
            .1
            .notice()
            .is_none()
    );
    Ok(())
}
