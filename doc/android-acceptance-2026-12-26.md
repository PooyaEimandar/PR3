# Android acceptance run of build 1026

[Checklist](android-acceptance.md) · [Previous run](android-acceptance-2026-12-24.md) · Started 26 December 2026.

This version stays frozen while the checks run. The abilities of [RFC-004](rfc/004-abilities.md) are built on another branch and are not in it. A serious fault found here comes first: lost or changed data, an action nobody asked for, or a call that needs PR3 to be closed.

| Build | Version code | SHA-256 of the signed APK |
|---|---:|---|
| 0.1.1-reviewed | 1026 | `71860571ac902a7cb01f467d7feb3154a4e0d6a793332d11c69dba4844235a40` |

Signed with this Mac's development certificate, like the builds of the previous run, so it installs over them. The source is the working tree on top of `789308c`. Deep work is for computers and does not appear on a phone.

## Changed since build 1024

| Check | Exercise | Pass condition | Result |
|---|---|---|---|
| Several tools in one task | Attach a workbook and ask for three different totals and their sum in one message. | One answer with all four numbers. No error, and no answer cut short. | Pending |
| Save over a longer file | Export a large workbook, then export a small one onto the same file. Open it. | The small workbook opens, with nothing left of the old one. | Pending |
| Names in speech | Say "Call me tomorrow" and "I go by train". | PR3 does not take "tomorrow" or "train" as your name. | Pending |
| Report name | Save a report as "Trip v1.2". | The file keeps the whole name. | Pending |
| Stop while reading | Paste a very long text, ask about it and press **Stop** at once. | It stops within a few seconds, and the next question works. | Pending |
| Long answer | Ask for a very long story. | An answer that reaches the limit ends with "…" and says so. | Pending |
| Changed folder | Add a folder, change one of its files a few times and rescan. | Search finds the newest text only. | Pending |
| Websites for research | With Web on, end a request with "Sources only: example.org." | The full stop is accepted. | Pending |

## Left open by the previous run

| Check | Exercise | Pass condition | Result |
|---|---|---|---|
| Call timing | Ask one short and one two-part question in a call. Time from your last word to the first sound. | Correct answers; note both times. | Pending |
| Interruption | Interrupt a long answer, pause briefly, then finish your correction. | Playback stops, and the correction is one message. | Pending |
| Bluetooth | Start a call with a headset, disconnect it, reconnect it, end the call and call again. | Sound goes where the screen says, and PR3 is not restarted. | Pending |
| Airplane mode | Turn on airplane mode. Ask a question, review [trades.xlsx](../crate/pr3-workbook/tests/trades.xlsx) and export it. | Everything works without a connection. | Pending |
| Attachment while speaking | Remove the workbook while you record a question. | Nothing is sent to the chat or the web. | Pending |
| Excel | Open the repaired [sections.xlsx](../crate/pr3-workbook/tests/sections.xlsx) in Excel and recalculate. | The [expected values](android-acceptance.md#files-and-search) are there. | Pending |
| Another voice | Repeat two questions with a second person or in another room. | PR3 hears the request or asks again. | Pending |

Use test data only, and note the time and what you saw beside each result.
