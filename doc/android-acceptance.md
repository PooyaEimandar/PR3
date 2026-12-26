# Android acceptance

Use this checklist for the [next PR3 milestone](roadmap.md#delivery-order). It describes tests to run. Keep each result open until a physical handset has completed it. A Mac can provide a comparison for shared features.

The [24 December handset run](android-acceptance-2026-12-24.md) records observed results and open checks by build. The [run of build 1026](android-acceptance-2026-12-26.md) is open.

Use synthetic data, a test thread and a new local destination for each export. Download the models you intend to test before going offline. For a local run, disconnect the paired computer. Test car audio only while parked.

### Conversation

| Check | Exercise | Pass condition |
|---|---|---|
| Same request across modes | Ask the same short question by text, push-to-talk and Call in comparable fresh threads. Repeat with a multi-step task. | A simple reply is direct. The longer answer addresses every requested part. There is no spoken filler or visible private reasoning. |
| Recognition and correction | Use unfamiliar names, technical terms and a naturally spoken correction. Repeat with a different speaker or room. Compare the words heard with the answer. | PR3 preserves the intended request or asks for clarification. It uses the correction in the follow-up. Log transcription errors separately from wrong answers. |
| Release and cancel | Hold through a pause, release, then speak again. Repeat with cancellation and a brief tap. | Release sends one message including the final word and excludes subsequent speech. Cancellation and a tap send nothing. The microphone is available again. |
| Interruption and controls | Interrupt a long answer, pause briefly and finish. Try **Mute mic**, then mute output independently. | Playback stops for the interruption. PR3 waits for the complete follow-up. Muting input excludes speech. Muting output keeps the written answer. |
| Audio route | Start a call while Bluetooth is connected. Disconnect and reconnect during the session. End it and call again. | Confirm actual input and output, including fallback. The displayed route agrees with what is audible. A failed connection leaves Call usable without restarting PR3. |
| Background | Start a long text request. Switch apps before completion. Return during generation and repeat after completion. Test Stop on a separate run. | The same request remains controllable or has exactly one saved result. No duplicate reply or false closure notice. Record OS process termination separately from ordinary backgrounding. |
| Drafts | With the keyboard open, type several lines, press Return, paste a long paragraph, edit its middle and trim back to one line. | The field grows and then scrolls. Return adds a line. The cursor and Send remain reachable. Sending clears the draft and restores the compact row. |
| Settings | Open Voice, Models, Memory and Web. Expand the help and return to chat. | Primary controls and warnings remain visible. Optional details are available on demand. Opening help changes no preferences. |
| Memory | Confirm a synthetic preference, start another thread, correct it, then forget it. Check again after restarting. | The confirmed correction supersedes the old value. Recall no longer retrieves the forgotten fact in a fresh thread. |

For each voice sample time from the last spoken word to the first **audible** answer. Also record first visible answer and any playback gaps. Where available, [native call timing](development.md#calls) separates recognition, answer generation and time to first queued audio. It excludes the silence detector's waiting period and hardware playback. Never substitute the chat timer or a fixed-reply benchmark for the complete call.

### Files and search

1. **Review.** In airplane mode, attach [trades.xlsx](../crate/pr3-workbook/tests/trades.xlsx). On January ask for revenue by region, then ask where the issues are. Expect total revenue of 502.7, repeated rows 2 and 5, and missing cost at E4. Propose setting E4 to 10.25. Remove the attachment while recording a follow-up. Nothing should go to ordinary chat or web search.
2. **Repair and reopen.** Attach [sections.xlsx](../crate/pr3-workbook/tests/sections.xlsx). Ask “Find issues”, inspect the four proposed repairs, then ask “Fix it and export the revised file”. Save a new file. Reattach the copy, inspect the cells below and check again after recalculation in Excel. The original must remain unchanged. A text report does not complete this test.
3. **Photos.** Convert [the sample table](../crate/pr3-photos/tests/portfolio.png) and [the dark JPEG](../crate/pr3-photos/tests/codes.jpg) separately. In text mode verify `0.01234567`, `001234567890123456` and `145.0020` against the [expected cells](../crate/pr3-photos/tests/recognition.rs). Count wrong cells and missing or extra rows before correcting the preview. Reopen the export and compare it to the corrected grid. Repeat with unfamiliar photos and test numeric conversion separately.
4. **Evidence and Web.** Run the [document and research checks](android-documents-checklist.md). Repeat a public lookup by voice with Web enabled and an authorized provider, then disable Web. Check the cited passage, date and answer. Verify that retry cannot expand permissions and no fresh lookup occurs offline.
5. **Paired runs.** Repeat representative non-private questions with a paired computer. Record which engine actually answered. Run the [continuity checklist](continuity-checklist.md) separately for task transfers.

| Stock cell | Expected formula | Result |
|---|---|---:|
| H3 | `=C3+E3` | 14 |
| E9 | `=SUM(E7:E8)` | 5 |
| F9 | `=C9-D9` | 45 |
| G9 | `=F9+E9` | 50 |
| G5 (existing) | `=F5+E5` | 27 |

The [workbook regression](../crate/pr3-workbook/tests/workbook.rs) exercises the same repair. Include an unfamiliar workbook in the device run. Record unsupported cases separately and follow the [workbook limits](excel-analysis.md#reading-rules-and-privacy).

## Record a run

Record the date, build and commit or artifact hash, handset and OS, chat and speech models, network, audio route, inference location and relevant permissions. Keep private files, names, transcripts, credentials and audio out of the shared report.

| Case and conditions | Attempts / passes | Time to first visible or audible answer | Time to completion | Failure, evidence and retest |
|---|---|---|---|---|
| Pending | — | — | — | — |

For repeated runs split cold and warm starts, local and paired inference, and fixed and live sources. Report counts, median and p95 with the unit and timing endpoint. Keep timeouts and incomplete replies in the totals. The [proposed lookup targets](openjarvis-parity.md#decision-before-openapi) apply only to warm, phone-local, single-fact live searches. Establish a separate voice baseline.
