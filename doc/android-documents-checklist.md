# Android document acceptance

Record the phone model, Android version, PR3 build, chosen model, and whether inference uses a paired computer. Desktop automated tests do not establish physical-device acceptance.

1. Open History → Saved files. Check that Contacts is absent and Android no longer lists Contacts as a requested app permission.
2. Choose a local UTF-8 text or Markdown file with `The permit code is JN-371.`. Cancel once, then import. No broad storage permission should be requested; folder scanning stays off until a folder is chosen.
3. Search `permit code` with no model loaded. Inspect the exact passage. Unsupported/binary/oversized files must show an error without corrupting the library.
4. Load the local model. Enable airplane mode. Ask PR3 for the permit code; it must quote the source and display its name/lines. Tap View source.
5. Force-stop and restart PR3. Reopen the task and its source. Try a question whose answer is absent: an unsupported answer must not be presented as a verified quote.
6. Choose Remove, then Cancel; the source must remain. Confirm Remove in red; the snapshot and conversations that used it disappear. Restart and search again; neither the old passage nor its dependent chat should return. The original file stays in the phone's file manager.
7. Repeat while a task is running: removal must wait for Stop/completion. Check an unrelated task remains available after removing a document.
8. Pair with a computer and repeat the question. Tool execution/source storage remain on the phone. Do not assume the document library syncs: source inspection on the computer must report unavailable unless it has the identical snapshot.
9. Measure import time, search time, and time to the **verified final answer** separately. Record warm/cold runs, battery/power state and model/backend. Do not compare desktop timings to phone latency.

Attach [the mixed PDF](../crate/pr3-pdf/tests/mixed.pdf) with Web off. Search for `Asset` and verify that the result shows page 3 and `0.01234567`. Page 1 is blank. Stop a longer scan midway, confirm no partial copy appears and retry it.

Repeat with the PDF and DOCX in `app/pr3-app/test/fixtures/documents/`. Search for “seal” and open page 3. Search for “کهربا” and inspect the Word table text. Import a code file and a Latin-1 text file. Limits are 64 MiB per file, 8 MiB of extracted text, and 2,000 snapshots / 128 MiB of text per library.

In chat, use **Attach → Select folder**. Cancel once, then select a test folder from Android Files. Ask about a nested file and text in a screenshot. On Android 8.1 or later, also search for a unique phrase shown throughout a short local MP4. Verify that an unrelated saved file never appears. Remove the folder chip, edit a file and select the folder again with `/dir`. Check that the change appears. Start a new thread, then restart PR3. Verify that the folder stays detached and its files are absent from **Saved files**.

With desktop Qwen folder search enabled, pair the phone and opt in from **Attach** before selecting the folder. Check the paired chip, search for a photo by description, and confirm a missing ID produces no false match. Disconnect the computer and verify local search still works. Remove the chip and check that a new selection leaves sharing off.


## Research acceptance

1. Import two documents with different prices. In the normal chat, keep Web off and ask “Compare these documents. Which plan costs less?” in airplane mode. Check both quotations, source buttons, gaps and the distinction between model analysis and checked quotations. Ask an ordinary question afterward: it must work in the same task without forcing another research report. There is no separate Research dialog.
2. Stop an active run, restart, and explicitly Retry/Continue. Check task identity and saved sources; New task must not reuse the previous research implicitly.
3. In Settings → Web choose Tavily and add a free-account API key, then research a public topic with the chat's Web switch on. No browser installation should be needed. Check source URLs and snapshots, invalid-key/quota/offline errors, and that no secret is displayed or exported. Confirm the Tavily dashboard records basic-search usage. If a Brave key is available, switch to Brave and repeat. Restart: the selected provider and its key status should persist, while the chat's Web switch resets off. Existing Brave-only installations should retain Brave on upgrade.
4. Remove the selected provider's key using the red confirmation (try Cancel first). Its key should stay removed after restart; another saved provider must not be used automatically. Research a topic containing a public HTTPS link: it should still read that link while showing automatic web search as incomplete. Disable web access: no new fetch should succeed; prior snapshots remain inspectable offline.
5. Delete the research task and restart; its saved web sources must be unavailable. Remove a cited document and confirm its dependent local conversations disappear. Confirm unrelated tasks and original files remain.
6. Record end-to-end time for two-source local and online research, including cold/warm model loads. Try Android ↔ computer continuity and record unavailable source snapshots honestly: automatic document/research-source sync is not implemented.
7. Enable Web, open Sources and enter `sqlite.org` in Only these websites. A full URL, wildcard, IP address or more than four domains must be rejected before creating a task. All cited URLs must stay within the chosen domains/subdomains, including after a redirect or restart; local documents are excluded. Try a narrower scope in a later message, then a broader one: the broader request must not restore excluded sources. Clearing the field or changing the research question must preserve the narrowed restriction. New task resets the controls and starts separate source storage.
8. Ask for WAL's same-host restriction using `https://www.sqlite.org/wal.html`. Inspect its saved timestamp, disable web, force-stop/reopen and correct the question to quote only that restriction. Check that the quotation supports the answer, the timestamp stays unchanged, and there is no fresh search/read or claim of a live check. Record irrelevant extra quotations as failures even when the text exactly matches the source.
9. Stop an online request, turn Web off, then Retry: no new network request may occur. Stop a request that had Web off, enable Web and Retry: retry must stay offline; a new message is required to grant web permission. Check the inline controls fit the phone and remain usable with its keyboard open.

For a multi-part comparison, assess every requested part and its associated quotation separately. A runtime-validated report can still be wrong or incomplete; the current desktop build has known synthesis failures. The [reliability report](../bench/research/evidence/2026-11-17-reliability-report.md) records these separately from source integrity and recovery.
