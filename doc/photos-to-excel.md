# Photos to Excel

Use the usual message box on a phone, computer or browser. Attach pictures with the paperclip, type **Convert these photos to Excel** and send. You can also type `/excel` first and choose photos when prompted. Select photos separately from documents. A message with photos stays local even if PR3 does not understand the command. Remove the photos to resume chat.

1. Choose up to 12 upright, clear photos or screenshots in reading order. Crop out unrelated data, especially private wallet information. JPEG and PNG are the most portable inputs. WebP also works, and the interface accepts HEIC or HEIF where the device decoder supports them.
2. Check the preview. Tap a cell to see its full value and source pixels. Tap **Whole photo** to check for missed rows. For multiple pictures, tap a photo number to switch the preview. The workbook uses the order of the selected photos.
3. Edit text, remove rows or add a missing row or column. Review the highlighted values. An amber input indicates an ambiguous character pattern, such as a digit next to an O. A repeated row is highlighted separately. PR3 retains duplicates until you remove them. Scroll horizontally for wide tables. A skipped image is identified by its selection number, including after export. The workbook marks duplicates and ambiguous characters in the Review column. Oversized pasted values block export until corrected.
4. Choose **Export .xlsx**. On Android, choose a local folder and confirm **Save**. On iOS, use the share sheet. On a computer, use the save dialog. In the browser, the file downloads locally. Close the dialog to discard the review.

**Check every digit before using the workbook.** OCR can miss decimal points, signs, letters or whole rows. The highlights are hints, not confidence scores. This release targets printed Western digits and Latin labels. Handwriting, unusual scripts, perspective distortion and overlapping text may need manual correction.

Attach the saved file to [ask questions about your workbook](excel-analysis.md). Try **Total Amount by Asset** or **Find duplicate rows**.

## Workbook

The worksheet includes a source column, the detected cells and a review column. It preserves header rows from the image and freezes the worksheet headings. The source column contains photo numbers only. Images, locations and original file names are omitted.

Cells default to literal text. Leading zeros, long identifiers, trailing decimal zeros and formula-like strings survive. Enable **Use numbers** only for arithmetic. This option accepts plain integers and decimals with an optional minus sign and up to 15 digits. Padded identifiers, group separators, exponential notation and longer values stay text. Excel may hide trailing zeros in numeric cells. A numeric code with no leading zeros is indistinguishable from an amount, so keep text mode for lists of codes.

## Privacy and limits

Conversion runs inside the app. A [bundled pair of OCR models](../crate/pr3-photos/models/README.md) reads the image. Rust aligns rows and columns by position. No chat model, provider key, pairing, server, model download or internet connection is required. The browser needs the static app assets to load first. A local static server can serve the built site offline.

The conversion does not add images, text or workbooks to chat, history, memory, search, the document library, traces or continuity. During review, PR3 keeps scaled pixels and text in memory. Export makes a normal, unencrypted file. Android writes directly to the file you create in the local picker. On iOS, each shared workbook has a separate private cache path that PR3 clears at the next export or app startup. Desktop removes the staging files after the save dialog. Destinations chosen in the system picker may have their own sync policies.

Each photo is limited to 32 MiB and 24 megapixels before scaling. The review works with grayscale images up to 1,600 pixels per side and 2 megapixels. Crop very tall screenshots into sections for better results. Workbooks support 2,000 rows, 32 data columns, 16,000 data cells, 1,024 UTF-8 bytes per cell and 1 MiB of cell text.

## Headless computers and servers

Run the local job on the machine that has the photos. The command uses the same bundled recognizer and workbook writer. It bypasses node configuration, pairing and inference. It creates a new file and refuses an existing output. Unsupported or unreadable images fail the batch before creating the workbook.

```sh
pr3-node photos-to-excel balances.xlsx first.png second.jpg
pr3-node photos-to-excel --numbers amounts.xlsx input.webp
```

To exercise the full path from the repository after building dependencies, run

```sh
cargo run --locked --offline -p pr3-node -- photos-to-excel sample.xlsx \
  crate/pr3-photos/tests/portfolio.png crate/pr3-photos/tests/codes.jpg
```

## Embedded hosts

The [pr3-photos crate](../crate/pr3-photos/src/lib.rs) has a `no_std + alloc` default. Supply an upright, tightly cropped, high-contrast grayscale image with separated printed digits. The compact recognizer uses row and glyph projections and 5×7 digit templates. A question mark marks an ambiguous glyph. This path is intended for simple numeric grids. For richer input, use the device's OCR and pass its word boxes to `layout`. With Rust std, the `ocr` feature enables the bundled recognizer and `decode` also enables JPEG, PNG and WebP decoding.

```rust
extern crate alloc;
use alloc::vec::Vec;
use pr3_photos::{rows, scan_digits, workbook};

fn export(gray: &[u8], width: u32, height: u32) -> Result<Vec<u8>, &'static str> {
    let grid = scan_digits(gray, width, height)?;
    let table: Vec<_> = rows(1, grid).collect();
    // Let the host present the rows for correction before saving the bytes.
    workbook(&table, false)
}
```

The embedded host supplies the image buffer, user interface, allocator and file destination. Use small crops on memory-constrained hardware. Budget for the complete workbook and intermediate XML in RAM.

## Acceptance checks

- Disconnect from the network after loading the app. Attach the PNG and JPEG fixtures together and send `Convert these pictures to Excel`. Check `0.01234567`, `001234567890123456` and `0.00001234` against the image. Export and reopen in a spreadsheet reader.
- Repeat with the same photo twice. Check the duplicate marks. Edit one amount to a long code and verify both copies remain with the correct source. Enter `=1+1` and verify it opens as text.
- Cancel during recognition, then reopen the dialog. Verify the grid is empty and a fresh selection works. Check that History and Files are unchanged.
- On Android and iOS test the on-device file destination and an installed spreadsheet app. Check rotation, denied access, storage lock and dark mode on physical hardware.
