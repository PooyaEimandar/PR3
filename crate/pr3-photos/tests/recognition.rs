#![cfg(feature = "decode")]
#![allow(clippy::disallowed_macros)]
#[test]
fn reads_portfolio_offline() {
    let scanner = pr3_photos::Scanner::new().unwrap();
    let grid = scanner.scan_file(include_bytes!("portfolio.png")).unwrap();
    let cells: Vec<_> = grid
        .iter()
        .map(|row| {
            row.iter()
                .map(|cell| cell.text.as_str())
                .collect::<Vec<_>>()
        })
        .collect();
    assert_eq!(
        cells,
        [
            ["Asset", "Amount", "Price"],
            ["BTC", "0.01234567", "43210.50"],
            ["ETH", "2.7500", "2168.99"]
        ]
    );
}

#[test]
fn dark_jpeg_keeps_leading_zeros_and_tiny_balances() {
    let scanner = pr3_photos::Scanner::new().unwrap();
    let grid = scanner.scan_file(include_bytes!("codes.jpg")).unwrap();
    assert_eq!(grid[1][0].text, "001234567890123456");
    assert_eq!(grid[1][1].text, "0.00001234");
    assert_eq!(grid[2][0].text, "054321098765432110");
    assert_eq!(grid[2][1].text, "145.0020");
    assert!(scanner.scan_file(b"Not a photo").is_err());
    assert!(scanner.scan(&[0; 4], 100, 80).is_err());
}

#[test]
fn transparent_background_keeps_black_digits_visible() -> Result<(), Box<dyn std::error::Error>> {
    let source = image::load_from_memory(include_bytes!("portfolio.png"))?.into_luma8();
    let transparent = image::GrayAlphaImage::from_fn(source.width(), source.height(), |x, y| {
        image::LumaA([0, 255 - source.get_pixel(x, y).0[0]])
    });
    let mut png = std::io::Cursor::new(Vec::new());
    transparent.write_to(&mut png, image::ImageFormat::Png)?;
    let grid = pr3_photos::Scanner::new()?.scan_file(png.get_ref())?;
    assert_eq!(grid[1][1].text, "0.01234567");
    Ok(())
}
