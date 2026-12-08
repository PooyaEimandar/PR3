# RFC-003 - Reusing Research Findings Across Tasks

Part of the [PR3 documentation](../README.md).

**Status:** Built, for review (6 December 2026), with the three answers [Sec. 7](#7-decisions) proposed. Checked on Qwen3.5-4B and Qwen3.8-27B through the bench ([Sec. 5](#5-tests)); not yet tried in the app itself. **Purpose:** let a later task use what an earlier research task established, as dated and cited evidence. A web page must still never write what PR3 believes about its owner.

## 1. Context

A research task keeps the passages it read (`research_sources`, at most 384 per task) and its checked report. Both belong to the task ([`research.rs`](../../crate/pr3-memory-sqlite/src/research.rs)) and are erased with it: when the user deletes the task, or 30 days after it finishes (`tasks.keep_days`, [Sec. 4.8](../architecture.md#48-tasks-and-conversation-continuity)). Source references are bound to their task (`source_reference`), and a citation from another task is refused. So a new task that asks a question PR3 has already answered searches and reads the pages again. With Web off, it finds nothing, although the answer sat in an earlier task.

Long-term memory stays closed to research. `remember` refuses once a turn has read untrusted text (`ToolContext::read_untrusted`), and this RFC keeps that rule. The trust order is **the owner > research evidence > model guesses**:

- What the owner says is kept as confirmed memory and reaches every turn as notes (`pr3_tool::notes_for`).
- Questions about people in that memory, or about PR3, are answered from memory and never researched.

## 2. Decision

- **What is kept.** A checked report keeps its web findings in a new table, `research_findings`. The table belongs to the task that established them, so findings live and die with that task. Each finding records:
  - the exact quotation;
  - the passage it came from;
  - the page URL and title;
  - the date PR3 saved the page;
  - the question it answered.
- **How a later task sees them.** A later research task sees matching findings from other tasks as dated, untrusted sources it may cite. They are never shown as facts, never become notes, and never enter a turn that is not research.
- **What is not kept.** PR3 keeps nothing from imported documents, nothing about the owner or the people in the owner's memory, and nothing from a report the owner answered with something PR3 kept in memory.
- **Web off.** No router runs with Web off, and a small model answered "Who is Mira Vale?" without looking. A lookup of a person whom earlier research checked therefore starts research, as every lookup does with Web on, so the finding can be cited ([Sec. 3.3](#33-how-a-later-task-uses-them)).
- **What the user sees.** Under a task's newest report: "Kept for later questions · Forget". In Settings → Web: a list of findings to read and forget.
- **Network.** Nothing new leaves the device. The search provider still receives only the topic the user submitted.

## 3. Design

### 3.1 A finding

There is one row per citation of a checked finding:

| Field | Meaning |
|---|---|
| `task` | The task whose report established it. References `research_runs(task)` with `ON DELETE CASCADE`. |
| `question` | The user's request the report answered (`active_research_request`). |
| `quote` | The exact quotation the report cited, up to 500 bytes. |
| `passage` | The saved source text the quotation came from, up to 3,000 bytes, so a later task can check the context. |
| `url`, `title` | The page. |
| `captured_at` | When PR3 saved the page. This date is not the date of the report. |
| `found_at` | When the report was checked. |

The question, quotation and title are indexed with FTS5, as documents are. The schema change is migration v15, after the v14 spoken flag. `move_research` moves findings with the run when a task is split. Withdrawing a finding deletes its row; nothing keeps a withdrawn finding.

### 3.2 Which findings are kept

When `answer_research` accepts a report, each finding whose citations are all web pages is kept. Nothing is kept when:

- **A citation is an imported document.** Documents are the owner's files and are already searchable. A copy would outlive the document's deletion.
- **A message of the task is about the owner or someone in confirmed memory**, checked with `pr3_tool::memory::about_known_person`: a full name a confirmed memory gives (from its capital letters, found in the question in any case), the person a memory is about, or an English or Persian "Who is X?" lookup of them. Facts about the owner's private life are never stored from the web beyond the task that read them. A one-word name in a memory's text is not told from a place and counts only as the memory's subject.
- **The report has no findings, or its website scope was ambiguous.**

These checks use the owner's own memory and the kind of source cited, so no keyword lists are involved.

### 3.3 How a later task uses them

The first `research_sources` call of a task also searches the findings with the user's request. The words are matched as data (an FTS5 `OR` of quoted words, ranked by `bm25` with the question weighted 4 to 1). It offers up to 3 findings that:

- come from other tasks;
- are allowed by the task's website scope;
- share at least two words with the request (all of them when it has fewer) in their question, quotation or title;
- name the same people: a finding whose question gives a full name is offered only to a request that names it, and a request naming people only meets findings naming the same (`full_names`, and `mentions_named_subject` for a "Who is X?" lookup). Namesakes with capitalized names never meet;
- are not about the owner or someone in confirmed memory, checked again on each finding's own question, as it may predate that memory.

This is word matching, not meaning: an unrelated finding that shares two words may be offered, and the model is told to cite one only when it answers the question.

PR3 copies each match into the new task as one of its own saved sources, with the original URL, title and `captured_at`. The search result lists it under `earlier_findings` with its question and date. The model reads and cites it like any other source.

All existing checks apply unchanged: exact quotation, identity, and current validity against today's date. References stay bound to their task: the new task cites its own copy, never the old task's.

**Labels.** The report labels each reused citation "earlier research, page saved 2026-12-03". The Coverage line counts it: "4 cited source passages, 1 from earlier research". The short answer in the chat adds "From earlier research: page saved 2026-12-03."

**Web on and off:**

- **Web on:** the provider still runs on the user's topic, as today. Earlier findings sit beside the fresh results, so a page that changed shows up. The time saved comes from pages the model no longer needs to read.
- **Web off:** earlier findings are the only web evidence, each shown with its date. In a task with no research yet, a lookup ("Who is X?", `lookup_name`) of a person a finding's question names starts research (`Host::earlier_research`). Nothing else is forced. A statement about the same person ("Mira Vale is my sister.") is the owner's own account and must reach `remember`; shared words are no test, since "What is the capital of Peru?" shares four with "What is the price of the Cobre pass?"; and a forced research turn has no clock or calculator. Other questions reach earlier findings when the model calls `research_sources` itself.

**Untrusted text.** Findings are page text. They arrive only through `research_sources`, whose output is untrusted, so `read_untrusted` is set and `remember` still refuses for the rest of the turn.

### 3.4 The owner comes first

- **Placement.** Confirmed memory reaches every turn as the owner's account, research turns included. Findings reach a turn only as untrusted tool output.
- **Corrections.** When the owner tells PR3 something that is kept with `remember` in a task after its research report, that report's findings are withdrawn. PR3 cannot tell an addition from a correction, and the owner outranks research. Whenever a memory is kept or confirmed (in the chat, with Keep, or in Settings), findings in any task whose question is about the owner or someone they told PR3 about are withdrawn too (`withdraw_findings_about_known_people`).
- **Separation.** A finding is never written to memory, and memory is never written into a finding.

### 3.5 Expiry and superseding

- **Lifetime.** A finding lives as long as the task that established it. Deleting the task, or the task retention period, removes it, so there is no second retention setting. A copy reused by a later task keeps its original `captured_at`, so age is always visible and never refreshed by reuse.
- **Duplicates.** A newer task that cites the same quotation from the same URL in a page it saved withdraws the older row. The newest capture wins. A task that cites a reused copy keeps nothing: the finding stays with the task that established it, so forgetting or withdrawing it there is final.
- **Changed pages.** If a newer task re-reads the same URL and the quotation is no longer on the page (all its parts together), the older finding is deleted.
- **Conflicts.** Findings from different pages that disagree are both offered with their dates. The existing rule applies: a report states a conflict instead of choosing.

### 3.6 What the user sees and controls

- **Under a report.** "Kept for later questions: 2 findings · Forget", under the task's newest report. Nothing is shown when nothing was kept.
- **In Settings → Web.** A "Research findings" list shows each finding's question, quotation, site and date, with "Open task" and "Forget", plus a "Forget all" button.
- **Forgetting.** Forget deletes the row. It does not change the task, whose chat and sources stay until the task goes.

### 3.7 What leaves the device

Nothing new leaves the device:

- Matching runs on the device, in the encrypted SQLCipher database.
- The provider still receives only the topic the user submitted. Findings, their questions and their quotations are never sent.
- With Web off, a reused finding sends nothing.
- A task export includes a reused finding only as that task's cited source, like any other source.

## 4. Changes by crate

- **`pr3-memory-sqlite`:**
  - the migration and the FTS index;
  - `keep_research_findings`, `matching_research_findings`, `withdraw_changed_research_findings`, `forget_research_finding(s)` and `research_findings` (for Settings);
  - moving findings in `move_research`.
- **`pr3-tool` (`research.rs`):**
  - keep findings after a checked report;
  - offer them in the first search;
  - supersede on a re-read;
  - the report and Coverage labels.
- **App host:**
  - withdraw findings after a kept `remember` that follows a report;
  - Tauri commands to list and forget findings;
  - in `main.ts`, the report line and the Settings list.
- **Bench:** a `findings` op in `research_bridge` and one routing replay ([Sec. 5](#5-tests)).

## 5. Tests

**Storage (`pr3-memory-sqlite`):**

- `a_finding_lives_and_dies_with_its_task`: deletion, retention, hostile FTS text, the search index emptied with the task, and never the task's own findings; the split test checks that findings move.
- `a_quotation_is_kept_once_from_its_newest_capture_and_goes_when_its_page_changes`, with forgetting one, a task's, the bounds, the 1,000 cap, and a listed quotation still on a page now split across two parts.

**Research tool (`pr3-tool`):**

- `a_later_task_cites_an_earlier_finding_with_its_date`: task 1 checks a web report. Task 2, with Web off, is offered it with the original date, cites it, and the report labels it, and the finding stays with task 1; the provider only ever receives the user's topic.
- `findings_from_documents_or_about_known_people_are_not_kept_or_offered`: a document finding is not kept; once a confirmed memory names Sam Rivera, a question naming him is offered nothing and keeps nothing, and a finding about him kept earlier is not offered to another question.
- `a_full_name_question_meets_only_findings_about_that_full_name`, also for questions that are not lookups ("What books has Mira Lane written?").
- `a_finding_whose_page_changed_is_withdrawn_when_the_page_is_read_again`.
- `a_reused_finding_is_still_checked_against_today`: an offer valid only in May 2024 cannot establish a current price.
- `a_question_naming_someone_the_user_told_pr3_about_is_theirs` (`about_known_person`).

**Host:**

- `what_the_owner_says_after_a_report_withdraws_that_tasks_findings`; another task's finding about the same person goes, and its other findings stay.
- `with_the_web_off_a_question_earlier_research_answered_starts_research`; another name does not.
- `only_a_lookup_earlier_research_answered_starts_research_with_the_web_off` (tool level): "Who is Mira Vale?" does; "Mira Vale is my sister.", "What is the price of the Cobre pass?" and "Who is Mira Lane?" do not.
- `what_the_owner_says_after_a_report_withdraws_that_tasks_findings` also checks that a statement naming a person earlier research checked still reaches `remember`.
- `remember` stays refused after a finding is read through the existing untrusted-output rule, which this change does not touch.

**UI:** the short answer shows the earlier-research date (`research-answer.test.ts`); the permission test covers the three new commands.

**Real model:** `EarlierFindings` in `bench/research/test_search_routing.py`, through `research_bridge` on the offline page fixtures:

- task 1 asks "Who is Mira Vale?" with Web on and keeps the checked quotation;
- task 2 asks again with Web off, cites it with its date, and makes no provider query;
- task 3 asks "Who is Mira Lane?" and is offered nothing.

It ran on 4B and 27B at seeds 1 and 7, for correctness only; no timing claims are made.

## 6. Not in this version

- Answering an ordinary chat turn from findings without starting research.
- Matching questions by meaning (embeddings). This version uses FTS only.
- Keeping findings from imported documents.
- Sharing findings with `pr3-node` or another device.

## 7. Decisions

The owner accepted the three proposed answers on 6 December 2026:

1. **Lifetime.** Findings live with their task.
2. **Web on.** PR3 still queries the provider when a finding matches.
3. **Off switch.** None, like memory; findings are forgotten in Settings → Web.
