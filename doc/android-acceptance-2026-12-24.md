# Android acceptance run on 24 December 2026

[Checklist](android-acceptance.md) · Samsung SM-S938B · Android 17 (API 37) · ARM64 · AC power · USB test connection.

The phone retained its user profile and models across in-place upgrades. Settings showed Qwen3.5-4B-Q4_K_M in use, British English selected for dictation and the separate dictation pack available to download. Calls use LFM3-Omni. PR3 was unpaired and had microphone permission. No contact or broad storage permission appeared in the installed package. The Web switch stayed off by request. Wi-Fi and cellular connectivity remained available, so the run cannot demonstrate airplane-mode isolation. No changes were made to stored search credentials or device pairings.

| Build | Version code | SHA-256 of the signed APK |
|---|---:|---|
| 0.1.1-offline-eval | 1013 | `8ea46be08e594f0017fc2feee1f35e026573d7fef7e48e80d30bac5c1dda6c48` |
| 0.1.1-composer | 1015 | `8a3bc8e09670e71caf93c256cd54b90647668ee04082f670113480d9474e19b2` |
| 0.1.1-compact | 1016 | `6d0de83dfb6b1dfc50921ef7d0e1265b492ec8e1cd4be144e628ffba11d7d654` |

The releases used the local installation's existing development certificate. The final installed APK matched the local build byte for byte. The source was a modified working tree based on `d093259`. The certificate is for local use.

## Observations

| Case | Result | Evidence and limits |
|---|---|---|
| Call, build 1013 | Partial | The caller's arithmetic and two-part technical request were transcribed correctly. The arithmetic answer was correct but took about a minute. The technical answer recommended an inference runtime and an initial prototype. The app displayed 76.4 seconds. The timer measures the written answer only. |
| Interrupt during playback, build 1013 | Issue | The caller confirmed playback stopped. The two clauses of a correction appeared as separate messages. The interval was not measured. Build 1015 allows a 1.6 second pause after an interruption. A regression test keeps a 1.4 second pause inside one turn. |
| Text arithmetic, build 1015 | Pass | The same arithmetic question went through the calculator, returned 56 and displayed 39 ms in the app. The typed question returned 56 again in 40 ms on build 1016. Neither result includes speech. |
| Composer, build 1015 | Pass | At 1080 × 2340 the empty field was 118 px high. With the keyboard open a 298-character draft grew to 400 px and scrolled to the last line. Return kept the draft. Shortening the text reduced its height. Send cleared the field and returned it to the original row. |
| Review trades, build 1013 | Pass | The January total was 502.7. The review identified rows 2 and 5 and the missing value at E4. The preview set E4 to 10.25. No change was applied to the original. |
| Repair stock, build 1013 | Pass in PR3 | The review proposed four repairs. The new XLSX opened in the same phone app and cell G9 showed 50. An independent read of the exported worksheet XML matched every expected formula and cached value for H3, E9, F9, G9 and G5. The original matched byte for byte. External recalculation in Excel remains open. |
| JPEG, build 1013 | Issue | All six raw cells matched, including both long identifiers. The export opened the share sheet without a reliable route to save a local copy. The fix uses Android's local document picker for all workbook saves. |
| JPEG, build 1015 | Pass | All six cells matched again. A local XLSX created in the test folder preserved both long identifiers, the first decimal and a manual correction to the second decimal as literal strings. |
| PNG, build 1015 | Pass in number mode | All nine raw cells matched. The local copy stored the four amount and price cells as numbers with the expected values. The original photo was unchanged. |
| Background and return, build 1015 | Pass, slow | One longer answer kept the foreground service active across Home. On return the same turn had a working Stop control. Final history contained one reply with 149.7 seconds reported. No closure warning. |
| Stop, build 1015 | Pass | A second request remained controllable after Home and return. Stop progressed to a stopped result, the service released and Call and Send became available again. |
| Renamed workbook, build 1015 | Pass | A derivative of the trade fixture with renamed sheets and new region labels produced 502.7 over four rows on Northern and grouped by West and East. This exercises a variation of the same structure. |
| Very short mic tap, build 1015 | Pass | No message was sent. Send and Call stayed enabled. |
| Imported document, build 1015 | Pass, slow | A question about the synthetic permit returned the exact code with a link to line 1 in 28.3 seconds. The source opened and survived a restart. For a missing fee, PR3 reported that the document supplied no fee. The app recorded 195.0 seconds for this follow-up. |
| Remove document, build 1015 | Pass | Cancel kept the test file listed. Confirm removed the snapshot. Its conversation disappeared from the current view and searching again after restarting found no file. The original file hash matched. |
| Invalid text, build 1015 | Pass | Android reported an unsupported binary file for a synthetic text file containing binary data. Call and Send remained available. |
| PDF and Word, build 1015 | Pass for import and retrieval | The picker reopened after cancellation. The synthetic PDF passage appeared with page 3 and line 1. Searching in English returned the Word table’s Persian and English text and lines 1–2. Both imports were removed after verification. |
| Upgrade, build 1016 | Pass | Android installed and launched the ARM64 release in place. The release check found no debug flag or cleartext permission. The installed SHA-256 matched the build. |
| Settings, build 1016 | Pass for Voice, Models and Memory | Call language and voice fit side by side above the fold. Help expanded on request. The active model came first and three unavailable models were grouped together. No empty review section appeared in Memory. Automated tests covered the Web panel. Automatic approval review blocked a handset tap near the Web switch because of the risk of enabling it. |
| Composer, build 1016 | Pass | A 182-character draft used the full available width and five visible lines with the keyboard open. Return added a line. The field reached 973 × 400 px, with the controls still available. Clearing restored the single row. |
| Call controls, build 1016 | Partial | The call reached Listening on the earpiece. After muting the microphone the output chooser showed In phone, Speaker and Mute. Setting output to Mute and restoring In phone left the mic muted. Ending the call re-enabled Call and Send. A second call opened and ended without restarting PR3. These checks cover control states only. There was no confirmed spoken arithmetic or interruption retest on this build. |

## Isolated checks on this handset

Separate Android ARM64 release test executables ran under the shell user in a fresh temporary directory. All 67 SQLite tests and 25 speech tests passed. These include confirmation, supersession, deletion, continuity replay, document lookup and interruption. They exercised synthetic fixtures outside the installed account. Forgetting a confirmed test memory inside a live account can clear summaries across unrelated tasks, so those tests used disposable databases.

## Automated checks

The Mac workspace run passed 874 Rust tests. Its standard configuration ignored 45 opt-in tests. The offline development evaluation passed 36 of 36 tasks. Android JVM tests passed 18 of 18. After the last UI changes the app and research tests, browser worker and native workflows passed 102 of 102, and the browser app passed 18 of 18 including the local model tests. These counts cover overlapping behaviors.

## Coverage limits

- These are individual observations. The timers are PR3’s displayed completion times. There are too few samples for cold and warm latency distributions.
- The voice checks still need timed playback, a second speaker, a second room and actual Bluetooth disconnect and reconnect. No Bluetooth audio route was connected.
- Connectivity stayed on with PR3 Web off. Live provider tests, airplane mode, paired inference and cross-device transfer remain open.
- Confirming the exported formulas in Excel, unfamiliar camera captures, broader workbook layouts, live attachment removal during dictation and timed folder rescans remain open on Android.
- The synthetic memory checks were isolated. No existing account memories, paired devices or provider credentials were changed.
