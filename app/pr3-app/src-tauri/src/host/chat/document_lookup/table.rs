//! Resolve a named row and date column from the imported text layout.
use crate::task::Entry;
use pr3_core::Timestamp;
use pr3_memory_sqlite::{SqliteMemory, documents::Passage};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};

const CLARIFY: &str = "Which column group should I use?";

pub(super) struct Question {
    words: Vec<String>,
    pub query: String,
    group: Option<String>,
}

fn date_heading(label: &str) -> bool {
    label
        .split_whitespace()
        .any(|w| matches!(w, "deadline" | "date" | "due"))
}

// Keep all substantive words, including unknown qualifiers. A missing site or
// track must never turn into a partial match for a similarly named one.
fn words(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter_map(|word| {
            let lower = word.to_lowercase();
            let term = match lower.as_str() {
                "" | "s" | "what" | "whats" | "when" | "which" | "by" | "for" | "in" | "on"
                | "the" | "a" | "an" | "is" | "does" | "do" | "to" | "must" | "need" | "needs"
                | "under" | "track" | "schedule" | "rules" | "last" | "day" | "cutoff" | "due"
                | "deadline" | "date" => return None,
                "file" | "filing" => "file",
                _ => &lower,
            };
            Some(term.to_owned())
        })
        .collect()
}

impl Question {
    pub(super) fn parse(q: &str) -> Option<Self> {
        let q = q.trim();
        if q.len() > 256
            || !(date_heading(q)
                || q.starts_with("when ")
                || q.split_whitespace().any(|w| w == "cutoff")
                || q.contains("last day"))
        {
            return None;
        }
        let words = words(q);
        (!words.is_empty()).then(|| Self {
            query: format!("{} deadline date", words.join(" ")),
            words,
            group: None,
        })
    }

    // The task already persists the original search and its reply. Keep the row
    // and leaf unchanged when the user supplies only the missing parent heading.
    pub(super) fn followup(q: &str, chat: &[(Timestamp, Entry)]) -> Option<Self> {
        if q.is_empty() || q.len() > 256 {
            return None;
        }
        let mut entries = chat.iter().rev().map(|(_, entry)| entry).peekable();
        let Entry::User { text: current } = entries.next()? else {
            return None;
        };
        // Retry appends the failed request again. Only cross failed attempts
        // of this exact message when finding the unanswered clarification.
        while matches!(entries.peek(), Some(Entry::Failed { .. })) {
            let prior = entries.find(|e| matches!(e, Entry::User { .. }))?;
            if !matches!(prior, Entry::User { text } if text == current) {
                return None;
            }
        }
        let Entry::Reply { text } = entries.next()? else {
            return None;
        };
        let options = text.strip_prefix(CLARIFY)?;
        let choice = q.strip_suffix(" please").unwrap_or(q).trim_end_matches(',');
        let bare = choice.strip_prefix("the ").unwrap_or(choice);
        let bare = bare.strip_suffix(" track").unwrap_or(bare);
        // Older chats have the same clarification without the list. Validate
        // those short choices against the actual grouped headings during lookup.
        let labels = || {
            options
                .lines()
                .filter_map(|line| line.strip_prefix("- "))
                .map(str::to_lowercase)
        };
        let group = labels()
            .find(|g| g == choice)
            .or_else(|| labels().find(|g| g == bare))
            .or_else(|| {
                ((options == " More than one lists that deadline." || choice.ends_with(" track"))
                    && !bare.is_empty()
                    && bare.split_whitespace().count() <= 3)
                    .then(|| bare.to_owned())
            })?;
        let Entry::Tool {
            name,
            arguments,
            success: true,
            ..
        } = entries.next()?
        else {
            return None;
        };
        if name != pr3_tool::documents::SEARCH {
            return None;
        }
        let args: Value = serde_json::from_str(arguments).ok()?;
        let query = args["query"].as_str()?;
        let terms = query.strip_suffix(" deadline date")?;
        Some(Self {
            words: terms.split_whitespace().map(str::to_owned).collect(),
            query: query.to_owned(),
            group: Some(group),
        })
    }

    pub(super) fn lookup(
        &self,
        db: &SqliteMemory,
        hits: &[Passage],
    ) -> Option<Result<Vec<Value>, String>> {
        const MISSING: &str =
            "I couldn't find a unique populated cell for those headings in the retrieved tables.";
        let mut table_seen = false;
        let mut flattened = false;
        let mut matched = HashSet::new();
        let mut possible_groups = BTreeMap::new();
        let mut asked = self.words.clone();
        asked.sort_unstable();
        let mut blank = false;
        let mut answer = None;
        for hit in hits {
            let passages = db.preceding_passages(hit).ok()?;
            let mut lines = passages
                .iter()
                .flat_map(|p| {
                    p.text
                        .lines()
                        .enumerate()
                        .map(move |(i, s)| (p, p.first_line + i, s))
                })
                .peekable();
            let mut header = None;
            let mut last_line = 0;
            let mut standalone = HashSet::new();
            while let Some((p, line, text)) = lines.next() {
                let pipes = text.contains('|');
                // A blank line ends a Markdown table. PDF extracts often put
                // blank lines between every pair of printed rows.
                if pipes && line != last_line + 1 {
                    header = None;
                }
                last_line = line;
                let row = cells(text, pipes);
                let Some(&(_, label)) = row.first() else {
                    header = None;
                    continue;
                };
                // An older snapshot may have stored only one cell per line. Repeated
                // adjacent leaf headings alone cannot establish their parent groups.
                let normalized = label.to_lowercase();
                if row.len() == 1
                    && normalized.split_whitespace().count() <= 6
                    && normalized
                        .split_whitespace()
                        .last()
                        .is_some_and(|w| matches!(w, "deadline" | "date"))
                {
                    flattened |= !standalone.insert(normalized);
                } else {
                    standalone.clear();
                }
                let label_words = words(label);
                let named_row = !label_words.is_empty()
                    && self
                        .words
                        .windows(label_words.len())
                        .any(|w| w == label_words);
                table_seen |= row.len() > 1 && named_row;
                let date_columns = row
                    .iter()
                    .skip(1)
                    .any(|(_, s)| date_heading(&s.to_lowercase()));
                let is_header = if pipes {
                    lines.peek().is_some_and(|(_, n, next)| {
                        let separators = cells(next, true);
                        *n == line + 1
                            && separators.len() == row.len()
                            && separators.iter().all(|(_, s)| {
                                let s = s.trim_matches(':');
                                s.len() >= 3 && s.bytes().all(|c| c == b'-')
                            })
                    })
                } else {
                    date_columns
                        && row
                            .iter()
                            .skip(1)
                            .all(|(_, s)| s.starts_with(char::is_alphabetic))
                };
                if row.len() > 1 && is_header {
                    if pipes {
                        lines.next();
                        last_line += 1;
                    }
                    table_seen |= date_columns;
                    header = date_columns.then_some((pipes, row, p, line));
                    continue;
                }
                let Some((kind, columns, heading, heading_line)) = &header else {
                    continue;
                };
                if *kind != pipes || row[0].0 != columns[0].0 {
                    header = None;
                    continue;
                }
                if !named_row {
                    if row.len() == 1 {
                        header = None;
                    }
                    continue;
                }
                for (pos, title) in columns.iter().skip(1) {
                    let names = |heading: &str| {
                        let mut expected = label_words.clone();
                        expected.extend(words(heading));
                        expected.sort_unstable();
                        expected == asked
                    };
                    let mut requested = self.group.is_none() && names(title);
                    if let Some((group, leaf)) = title.split_once(" / ")
                        && names(leaf)
                    {
                        let key = group.to_lowercase();
                        requested |= self.group.as_ref() == Some(&key);
                        possible_groups.insert(key, group.to_owned());
                    }
                    if !requested || !matched.insert((p.source.clone(), line, *pos)) {
                        continue;
                    }
                    let aligned = row
                        .iter()
                        .all(|(x, _)| columns.iter().any(|(col, _)| x == col));
                    let cell = row.iter().find(|(x, _)| x == pos);
                    blank = aligned && cell.is_none_or(|(_, v)| v.is_empty());
                    answer = cell.filter(|(_, value)| !value.is_empty() && aligned)
                        .map(|(_, value)| vec![
                            json!({"source":p.source, "line":line, "quote":value}),
                            json!({"source":p.source, "line":line, "quote":label}),
                            json!({"source":heading.source, "line":heading_line, "quote":title}),
                        ]);
                }
            }
        }
        (table_seen || flattened || self.group.is_some()).then(|| match matched.len() {
            0 if possible_groups.len() > 1 => Err(format!("{CLARIFY}\n\n- {}", possible_groups.into_values().collect::<Vec<_>>().join("\n- "))),
            1 if blank => Err("The requested deadline cell is blank.".into()),
            1 => answer.ok_or_else(|| MISSING.to_owned()),
            _ if flattened && !table_seen => Err("I couldn't verify which dates belong to the merged headings. If this is an older import, reimport the original file.".into()),
            _ => Err(MISSING.into()),
        })
    }
}

type Cell<'a> = (usize, &'a str);

// Pipes encode a column ordinal, including empty cells. In aligned text the
// printed character position preserves an empty column between two dates.
fn cells(line: &str, pipes: bool) -> Vec<Cell<'_>> {
    if pipes {
        let line = line.trim();
        let line = line.strip_prefix('|').unwrap_or(line);
        return line
            .strip_suffix('|')
            .unwrap_or(line)
            .split('|')
            .map(str::trim)
            .enumerate()
            .collect();
    }
    let mut offset = 0;
    line.split("  ")
        .filter_map(|part| {
            let trimmed = part.trim_start();
            let start = offset + part.chars().count() - trimmed.chars().count();
            offset += part.chars().count() + 2;
            (!trimmed.is_empty()).then_some((start, trimmed.trim_end()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lookup(
        name: &str,
        text: &str,
        question: &str,
        keywords: &str,
    ) -> Option<Result<Vec<Value>, String>> {
        let mut db = SqliteMemory::open_in_memory().unwrap();
        db.import_document(name, text).unwrap();
        let hits = db.search_documents(keywords).unwrap();
        Question::parse(question).unwrap().lookup(&db, &hits)
    }

    #[test]
    fn sparse_pdf_keeps_column_offsets_and_reads_header_outside_search_hits() {
        let row = |a, b, c| format!("{a:<16}{b:<18}{c}");
        let page = format!(
            "{}\n\n{}",
            row("Site", "Start date", "End date"),
            row("North Point", "", "7 June 2031")
        );
        let dates = lookup(
            "s.pdf",
            &page,
            "for north point, what is the end date",
            "North",
        )
        .unwrap()
        .unwrap();
        assert_eq!(dates[0]["quote"], "7 June 2031");
        assert_eq!(dates[0]["line"], 3);
        assert_eq!(dates[2]["quote"], "End date");
        assert_eq!(dates[2]["line"], 1);
        assert!(
            lookup(
                "s.pdf",
                &page,
                "when is the start date for north point",
                "North"
            )
            .unwrap()
            .is_err()
        );
        let unheaded = page.replace("\n\n", "\x0c");
        assert!(
            lookup(
                "s.pdf",
                &unheaded,
                "when is the end date for north point",
                "North"
            )
            .unwrap()
            .is_err()
        );
    }

    #[test]
    fn grouped_deadlines_require_the_named_site_and_track() {
        let table = "| Depot | Mail / Filing deadline | Desk / Filing deadline |\n| --- | --- | --- |\n| Pine | Monday | Tuesday |\n| Pine Hill | Friday | |";
        let run = |q| lookup("dates.md", table, q, "Pine filing").unwrap();
        assert_eq!(
            run("by what date must pine hill file under the mail track").unwrap()[0]["quote"],
            "Friday"
        );
        assert!(
            run("when is pine hill's filing deadline")
                .unwrap_err()
                .contains("Which column group")
        );
        assert!(
            run("when is the desk filing deadline for pine hill")
                .unwrap_err()
                .contains("blank")
        );
        assert!(run("when is the mail filing deadline for pine west").is_err());
        assert!(run("when is the express filing deadline for pine hill").is_err());
        let old = "Mail\nDesk\nFiling deadline\nFiling deadline\nPine Hill\nMonday\nTuesday";
        assert!(
            lookup(
                "old.docx",
                old,
                "when is the mail filing deadline for pine hill",
                "Pine"
            )
            .unwrap()
            .unwrap_err()
            .contains("reimport")
        );
    }
    #[test]
    fn a_retried_choice_from_an_older_chat_keeps_the_original_row() {
        let user = |s: &str| Entry::User { text: s.into() };
        let mut history = [
            user("When is Pine's filing deadline?"),
            Entry::Tool {
                name: pr3_tool::documents::SEARCH.into(),
                arguments: r#"{"query":"pine file deadline date"}"#.into(),
                success: true,
                output: String::new(),
                sources: None,
            },
            Entry::Reply {
                text: format!("{CLARIFY} More than one lists that deadline."),
            },
            user("Hill"),
            Entry::Failed {
                reason: "Stopped".into(),
            },
            user("Hill"),
        ]
        .map(|e| (Timestamp(0), e));
        let question = Question::followup("hill", &history).unwrap();
        let mut db = SqliteMemory::open_in_memory().unwrap();
        db.import_document("schedule.md", "| Site | Hill / Filing deadline | Coast / Filing deadline |\n|---|---|---|\n| Pine | Monday | Tuesday |\n\n| Site | Filing deadline |\n|---|---|\n| Pine Hill | Saturday |").unwrap();
        let hits = db.search_documents(&question.query).unwrap();
        let answer = question.lookup(&db, &hits).unwrap().unwrap();
        assert_eq!(answer[0]["quote"], "Monday");
        assert_eq!(answer[1]["quote"], "Pine");
        history[3].1 = user("Some other question");
        assert!(Question::followup("hill", &history).is_none());
    }

    #[test]
    fn conflicting_file_selections_do_not_resolve_to_the_first_search_hit() {
        let mut db = SqliteMemory::open_in_memory().unwrap();
        let mut ids = Vec::new();
        for (name, date) in [("one.md", "2038-03-02"), ("two.md", "2038-03-07")] {
            let table = format!("|Site|Mail / Due date|\n|---|---|\n|Pine|{date}|");
            ids.push(db.import_document(name, &table).unwrap().id);
        }
        let q = Question::parse("when is the mail due date for pine").unwrap();
        let hits = db.search_documents_in(&q.query, &ids).unwrap();
        assert!(q.lookup(&db, &hits).unwrap().is_err());
        let one = db.search_documents_in(&q.query, &ids[1..]).unwrap();
        assert_eq!(
            q.lookup(&db, &one).unwrap().unwrap()[0]["quote"],
            "2038-03-07"
        );
    }
    #[test]
    fn ambiguous_headings_and_detached_rows_do_not_yield_dates() {
        let question = "what is the due date for north";
        for table in [
            "| Site | Due date | Due date |\n| --- | --- | --- |\n| North | Mon | Tue |",
            "| Site | Due date |\n| --- | --- |\n| North | Mon |\n| North | Tue |",
            "| Site | Due date |\n| --- | --- |\n| South | Mon |\n\n| North | Tue |",
        ] {
            assert!(
                lookup("s.md", table, question, "date North")
                    .unwrap()
                    .is_err()
            );
        }
        assert!(
            lookup(
                "s.txt",
                "The due date for North is Monday.",
                question,
                "North"
            )
            .is_none()
        );
    }
}
