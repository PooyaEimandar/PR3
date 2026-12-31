# Ask about an Excel workbook

Use the paperclip in PR3 on your phone, computer or browser. Attach one **.xlsx** or **.xlsm** file, type **Review this workbook**, and send. The worksheet selector shows the current scope. Expand **Columns** to see the headings PR3 detected. Use **Show rows** to check them against the source.

Keep asking questions in the same chat. The filename above the message box shows which workbook is active. A short question like **What is the average?** can reuse the last numeric column. Each question uses the original data on the selected sheet, so repeat any filters you want to keep. Choose another worksheet to see its summary. Dictation ends after each workbook question.

Remove the filename chip to return to regular chat. The answers stay visible in the current thread. Removing the file or leaving the thread discards the attachment and pending changes. Attach the file again to start a new review.

## Review, discuss and revise

1. Ask **Is it correct?** or **Where is the issue?** PR3 checks the active sheet for Excel errors, broken references, formulas without saved results, possible double counting, mixed columns, gaps in mostly numeric columns and repeated rows. The review gives cell addresses or row numbers. These checks cannot certify the workbook. A repeated transaction or an empty field might be intentional.
2. Ask **What does the formula in I2 do?** or **Why might these totals be misleading?** With a local GGUF model loaded, PR3 can explain the results and handle open-ended follow-ups. The model sees a bounded selection of evidence and up to five recent exchanges, with the newest exchange first. Review prompts use the computed findings. Other prompts prioritize relevant rows on the selected sheet. A reference check rejects unrecognized cell addresses, but a model can still misinterpret the data. Check its explanation against the actual cells.
3. Ask **Fix the issues** to preview missing formulas. PR3 can fill gaps between matching row formulas and recognize repeated sections with labelled subtotals. It shows the exact formulas and flags references into earlier sections for you to check. Review the assumptions in each proposed calculation. PR3 leaves existing formulas alone and asks for values it cannot infer.
4. For an exact correction, type **Set E4 to 10**, **Fill missing Cost with 10**, **Clear E4** or **Change B3 to 3**. Separate multiple changes with a new line or a semicolon. Check the worksheet, addresses, current values and replacements under **Pending changes**. Remove a proposal or set that cell back to its original value to undo it. Keep the inputs for any totals you want to save.
5. Type **Export the revised file** or choose **Save revised copy**. After a review has shown every proposed formula, **Fix it and export the revised file** can go directly to saving the copy. This keeps your pending edits and leaves out any formulas you removed. If a pending edit removes a required input or changes it to text, resolve the conflict before saving. To enter an exact replacement, send it separately from the export request. On Android, choose a local destination in the system file picker. On iOS, pick a destination from the share sheet. The browser downloads the file and desktop opens a save dialog. Use a new filename.
6. Open the copy in Excel to recalculate and save it. To check the new results in PR3, remove the original attachment and attach the saved copy.

**Revisions** support up to 32 changes to data cells on existing rows of an unprotected, unsigned .xlsx file. For larger reviews, narrow the request with **Fix issues in column D**. PR3 applies the limit to the selected column. Save a macro-free .xlsx copy of an .xlsm file before editing. The copy keeps the other sheets, formatting and original formulas. PR3 clears stale cached results and requests a full recalculation. PR3 follows same-sheet dependencies, including later cells and absolute references. It previews arithmetic between two numeric cells and `SUM`, `AVERAGE`, `MIN` and `MAX` over a single numeric range. Unsupported formulas, cycles, division by zero and calculations beyond the preview limits have no saved value. Open the copy in Excel to recalculate and inspect errors. Simple decimals of up to 15 digits become numbers. Padded codes and formula-like text you type stay literal. Only formulas independently derived from the original workbook can be inserted. Model replies cannot supply formulas or apply changes. Only the top-left cell of a merged range can be edited. PR3 declines revisions to workbooks containing multi-cell array formulas or Excel data tables because some calculated results can look like ordinary input cells.

## Try it

Use the [sample workbook](../crate/pr3-workbook/tests/trades.xlsx). The January sheet deliberately contains a duplicate row and a missing cost.

| Question | What to check |
| --- | --- |
| Multiply Revenue by Amount | Multiplies the named fields on complete rows. The January total is 685.55. |
| Total revenue by region | January totals 502.7. East contributes 240.2 and 12.3 has no region. |
| Average Revenue where Amount >= 2 | Only the qualifying row contributes, giving 250.2. |
| How many rows where Cost > 80? | One January row matches. |
| Revenue by month | Excel dates or ISO dates group into calendar months. |
| Top 2 by Revenue | The result includes original Excel row numbers. |
| Find 000100 | Padded identifiers retain their zeros. |
| Find duplicate rows | Rows 2 and 5 match. Both count in totals. |
| Which rows have missing Cost? | Row 4 has no cost. |
| Calculate profit and loss | Uses a recognized profit column, or subtracts Cost from Revenue for complete rows. |
| What is this portfolio worth? | Uses a stored value column, or multiplies quantity by price. Prices come from the file. |
| Compare January and February | Compares matching numeric totals. February revenue is 103 higher. |

Exact calculations use a local English question parser and decimal arithmetic. Use one measure and one optional filter at a time. The form **Total Revenue by Region where Asset = BTC** makes the scope explicit. For unnamed columns, try **Average column C**. If a question is unclear, check the detected column names, sheet, measure and number of rows used. The reader does not fetch prices or convert currencies. In a summary, **Other** counts nonblank entries excluded from each numeric column. Some long averages are abbreviated with ≈ on screen. The report preserves the computed decimal values.

**Export report** saves a separate analysis report with the current answer, displayed rows and notes as literal text in a new workbook. It leaves the original unchanged. Large answers display at most 30 results and previews show up to 12 columns. Previews shorten long values. Totals use all eligible rows, including rows outside the preview.

## Reading rules and privacy

- Use one rectangular table per worksheet, preferably with text headings. PR3 skips title rows above the headings, such as a list’s name and date, and excludes a final numeric footer labelled Total, Subtotal or Grand Total in the first data column. PR3 also recognizes sections whose labelled totals contain at least two matching SUM ranges. Calculations skip a subtotal when it duplicates amounts in the rows above. You can still inspect individual totals and calculate with values that appear only on those rows. Review the notes before relying on the results.
- [Photos to Excel](photos-to-excel.md) exports work with either text or number cells. PR3 compares titles and headings even when a photo has no data rows. It checks each photo for a totals footer when combining matching tables. Check the OCR values before doing calculations.
- Hidden tabs are skipped. Hidden and filtered rows on visible sheets are included. Empty rows are dropped. Missing values and errors do not contribute to numeric totals. Repeated rows count each time.
- Formulas use their saved results, which may be stale or absent. Recalculate and save in Excel to refresh them. Macros are never run, and external links are never followed.
- Fractional Excel numbers use 15 significant digits. Decimal text uses a dot for the decimal separator and supports comma thousands separators. Percentages are fractions in calculations. Keep identifiers as text. Separate different units and currencies before summing.
- Choose an unencrypted file up to 16 MiB. Older .xls and binary .xlsb files need to be saved as .xlsx. The reader limits visible tables to 32, data columns to 256, allocated cells to 200,000 and decoded cell text to 8 MiB. It reads at most 32 MiB of XML with a 16 MiB limit per part. Save smaller tables separately if needed.

The app reads the file locally on each question. Workbook messages appear in the current conversation only. Removing the workbook clears the unsent workbook question so it cannot be sent to ordinary chat accidentally. PR3 keeps the file and results out of saved task history, the document index, memory, paired inference and web search. Calculations, reviews and edits work without a model. For explanations, PR3 runs the loaded chat model on this device with no tools, web search or paired inference. Browser assets must already be loaded or served locally. An exported file is unencrypted. The mobile share sheet uses a temporary copy until the next export or app startup. Android writes revisions directly to the new file you choose. Check the sync settings of any destination you select.

## Server and embedded hosts

Run the local command on the machine holding the workbook. The optional question defaults to a summary. Output is JSON. This command runs without a node configuration, paired device or model. Shell history may retain commands.

```sh
cargo run --locked --offline -p pr3-node -- analyze-excel \
  crate/pr3-workbook/tests/trades.xlsx "Total revenue by region"
```

Use `--sheet January` after the input to choose a worksheet. Edits use this tab or, by default, the first visible nonempty table. A replacement value that happens to name another tab stays on the chosen sheet. Preview an edit with the same command and the question **Set E4 to 10**. Add `--output revised.xlsx` after the input path to save the change. The CLI refuses to overwrite an existing file. On Unix, Excel and photo exports are readable and writable only by their owner by default. For an open-ended answer, build with `--features workbook-model` and pass `--model path/to/local.gguf` after the input. This loads the local file directly without calling the model server.

In Rust, `pr3_workbook::ask` takes a slice of recent exchanges in addition to the calculation inputs. It returns a checked result and an optional prompt for a local engine. Only approved changes should be passed to `pr3_workbook::revise` along with the original bytes.

For exact calculations, call `pr3_workbook::read(bytes)` and pass the returned sheets to `pr3_workbook::analyze(&sheets, question, selected_sheet, previous_metric)`. The last two arguments are optional strings. The [tests](../crate/pr3-workbook/tests/workbook.rs) include a follow-up example.

For a bare-metal host with an allocator, disable default features and use [Sheet::from_rows](../crate/pr3-workbook/tests/embedded.rs) with host-supplied cell strings and source row numbers. The arithmetic and question parser run with `no_std + alloc`. Decoding the ZIP/XML file requires the default `xlsx` feature and a standard library.
