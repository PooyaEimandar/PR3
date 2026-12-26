"""Real bugs PR3 had, each put back into today's code.

A bug is a few edits that undo its fix, comments included, the report a user or a colleague
could have written, and the tests that catch it, which the model never sees. A report says
what should happen as exactly as those tests judge it, but not where the code is."""

from __future__ import annotations

import re
from dataclasses import dataclass


@dataclass(frozen=True)
class Edit:
    """Replaces `now` with `old`. With `until`, everything from `now` up to it."""

    path: str
    now: str
    old: str
    until: str = ""

    def apply(self, files: dict[str, str]) -> None:
        text = files[self.path]
        if text.count(self.now) != 1:
            raise ValueError(f"{self.path} has {text.count(self.now)} of {self.now[:60]!r}")
        start = text.index(self.now)
        end = start + len(self.now)
        if self.until:
            end = text.index(self.until, end)
        files[self.path] = text[:start] + self.old + text[end:]


@dataclass(frozen=True)
class Bug:
    id: str
    #: The commit or change that fixed it.
    fixed_by: str
    crate: str
    edits: tuple[Edit, ...]
    #: Tests that fail with the bug, as `module::tests::name`.
    hidden: tuple[str, ...]
    report: str
    #: Taken out for good: they call a helper that only the real fix has.
    dropped: tuple[str, ...] = ()
    #: Hidden too, though they pass with the bug: their names or their cases would give the
    #: rule away, or suggest that it holds.
    quiet: tuple[str, ...] = ()

    def broken(self, files: dict[str, str]) -> dict[str, str]:
        """The files as the model gets them: with the bug, without the tests that show it."""
        files = dict(files)
        for edit in self.edits:
            edit.apply(files)
        return without_tests(files, self.crate, (*self.hidden, *self.quiet, *self.dropped))


def without_tests(files: dict[str, str], crate: str, names: tuple[str, ...]) -> dict[str, str]:
    files = dict(files)
    for name in names:
        path = module_path(files, crate, name)
        files[path] = without_test(files[path], name.rsplit("::", 1)[1])
    return files


def module_path(files: dict[str, str], crate: str, name: str) -> str:
    """The file that holds a test, given as `module::tests::name`."""
    module = name.split("::tests::")[0] if "::tests::" in name else ""
    path = f"crate/{crate}/src/{module.replace('::', '/') or 'lib'}.rs"
    if path not in files:
        raise ValueError(f"no {path} for {name}")
    return path


def without_test(text: str, name: str) -> str:
    """`text` without one test function, its comment and its attributes."""
    lines = text.split("\n")
    found = [i for i, line in enumerate(lines) if re.match(rf"\s+fn {name}\(", line)]
    if len(found) != 1:
        raise ValueError(f"{len(found)} functions {name}")
    first = last = found[0]
    indent = re.match(r"\s+", lines[first])[0]
    while lines[first - 1].startswith((indent + "#[", indent + "//")):
        first -= 1
    while lines[last] != indent + "}":
        last += 1
    if lines[first - 1] == "":
        first -= 1
    return "\n".join(lines[:first] + lines[last + 1 :])


CORE = "crate/pr3-core/src/"
TOOL = "crate/pr3-tool/src/"
PROMPT = "crate/pr3-prompt/src/"
STORE = "crate/pr3-memory-sqlite/src/"

BUGS = (
    Bug(
        "core-overlap",
        "884adb4",
        "pr3-core",
        (
            Edit(
                CORE + "runtime.rs",
                """\
        // One turn in flight per session, so replies can never interleave once
        // inference and tools run asynchronously on the host.
        if self.in_turn(session) {
            return Err(CoreError::TurnInProgress(session));
        }
        let noted""",
                "        let noted",
            ),
        ),
        ("runtime::tests::one_turn_at_a_time_per_session",),
        """\
When I send a second message while PR3 is still answering my first one, the core starts a new
turn over the running one: the answer to the first message then has nowhere to go, or the two
get mixed.

A message for a session whose turn is still running must be refused with the error the core
already has for that, and the running turn must go on as if nothing had come. Other sessions
are not affected, and once the turn has ended the session takes messages again.""",
    ),
    Bug(
        "core-trim",
        "6b92ef4",
        "pr3-core",
        (
            Edit(
                CORE + "history.rs",
                """\
    /// Adds the message [`Self::next`] gave, first dropping whole exchanges — a question
""",
                """\
    /// Adds the message [`Self::next`] gave, first dropping the oldest messages while the
    /// history holds `max` or more. Returns the message's sequence number.
    pub(crate) fn commit(&mut self, max: usize) -> u64 {
        while self.len >= max.max(1) {
            self.head = self.slot(1);
            self.len -= 1;
            self.front += 1;
        }
""",
                until="        let seq = self.front + self.len as u64;\n        self.len += 1;",
            ),
        ),
        (
            "history::tests::a_wrapped_ring_grows_in_order",
            "runtime::tests::history_is_bounded",
            "runtime::tests::tool_steps_read_the_calls_and_results_the_history_keeps",
            "runtime::tests::untrusted_calls_leave_with_their_results",
        ),
        """\
In a long chat with tools PR3 loses the thread. When the history is full, the core drops the
oldest messages one by one, wherever that cuts: the model then gets a tool result whose call
is gone, or an answer without its question, and a turn with many tool calls even loses the
question it is working on and stops with an error.

A full history must drop whole exchanges from its start: a question and everything up to the
next question. The exchange in progress is never cut and its question never dropped, even
when it alone is longer than the limit; the limits on rounds and calls keep it short enough.""",
        quiet=(
            "history::tests::exchanges_drop_whole_and_slots_are_reused",
            "runtime::tests::a_restored_session_keeps_within_the_history_limit",
            "runtime::tests::trimming_never_separates_a_tool_result_from_its_call",
        ),
    ),
    Bug(
        "core-schema",
        "c340c9f",
        "pr3-core",
        (
            Edit(
                CORE + "tools.rs",
                """\
    /// Only what the checks below enforce is accepted, so a schema can never promise a
    /// constraint (a pattern, a range, nested fields) that goes unchecked.
""",
                "",
            ),
            Edit(
                CORE + "tools.rs",
                """\
        if let Some(other) = fields
            .keys()
            .find(|k| !matches!(k.as_str(), "type" | "description" | "enum"))
        {
            return Err(format!("'{other}' is not supported"));
        }
""",
                "",
            ),
            Edit(
                CORE + "tools.rs",
                """\
        if let Some(other) = value.as_object().and_then(|top| {
""",
                "",
                until="        // A `serde_json` map iterates by name, so the list comes out sorted.",
            ),
        ),
        ("tools::tests::unchecked_constraints_are_refused_and_enums_are_checked",),
        """\
I registered a tool whose parameter has a "pattern" in its JSON schema. PR3 took the tool
without a word, and later ran it with a value that does not match the pattern. The same goes
for "minimum", "oneOf" and every other keyword PR3 does not check: the schema promises
something nobody enforces.

Registering a tool must fail with the usual error for an invalid tool specification, naming
the keyword, when its parameter schema uses anything PR3 does not check. For one property PR3
knows "type", "description" and "enum"; for the schema as a whole "type", "properties",
"required", "additionalProperties" and "description".""",
    ),
    Bug(
        "core-left-open",
        "383bf86",
        "pr3-core",
        (
            Edit(
                CORE + "trusted/gate.rs",
                "        let mut gate = Self {\n            limits,\n            approver,\n",
                "        Ok(Self {\n            limits,\n            approver,\n",
            ),
            Edit(
                CORE + "trusted/gate.rs",
                """\
            unsaved: Vec::new(),
        };
        for request in left_open(log) {
            gate.log(now, Event::Expired { request });
        }
        Ok(gate)
""",
                """\
            unsaved: Vec::new(),
        })
""",
            ),
            Edit(
                CORE + "trusted/gate.rs",
                "/// Requests whose last event leaves them waiting for an answer or a capability's use,\n",
                "",
                until="fn receipt_for(",
            ),
        ),
        ("trusted::gate::tests::requests_left_open_when_the_app_closed_expire_when_it_opens",),
        """\
I closed PR3 while it was asking me to approve an email. When I open it again the question is
gone, as it should be, but the audit log never says what became of that request: it looks open
for ever.

When the approval gate is built from the stored log, it must log every request the app left
open as expired, at the time it is given and in the order the requests were first proposed.
Left open means that the last thing the log says about the request is that it was proposed,
is awaiting approval, was approved, or was issued a capability. A request whose capability was
already redeemed may still have been delivered, so it stays as it is, and so does one that was
closed in any way. The new entries go where the gate's other new entries go.""",
    ),
    Bug(
        "core-reread",
        "review of 2026-12-25, 01.patch",
        "pr3-core",
        (
            Edit(
                CORE + "loop_guard.rs",
                """\
//! goes on from the result it already has. A call that only reads may also run again once
//! another call may have changed what it reads: test, fix, test again is work, not a loop.
//! In a turn long enough for the model to have lost an early result, it may read again too.
""",
                """\
//! goes on from the result it already has. In a turn long enough for the model to have lost
//! an early result, a call that only reads may run again.
""",
            ),
            Edit(
                CORE + "loop_guard.rs",
                "/// After this many further calls a read may run again with nothing changed: by then the\n",
                "/// After this many further calls a read may run again: by then the\n",
            ),
            Edit(
                CORE + "loop_guard.rs",
                "    /// The turn already made this call, and running it again would tell nothing new or\n"
                "    /// do the same thing twice.\n",
                "    /// The turn already made this call.\n",
            ),
            Edit(
                CORE + "loop_guard.rs",
                """\
    at: Place,
    /// [`LoopGuard::changes`] when it ran.
    changes: usize,
""",
                "    at: Place,\n",
            ),
            Edit(
                CORE + "loop_guard.rs",
                """\
    /// Whether running it again at `now` would read the same, and the model still has it.
    fn still_holds(&self, now: &Self) -> bool {
        self.changes == now.changes && now.calls.saturating_sub(self.calls) < REREAD_AFTER
    }
""",
                """\
    /// Whether the model still has its result at `now`.
    fn still_holds(&self, now: &Self) -> bool {
        now.calls.saturating_sub(self.calls) < REREAD_AFTER
    }
""",
            ),
            Edit(
                CORE + "loop_guard.rs",
                """\
    budget: usize,
    /// Calls run so far that may have changed something. Counted when a call is let
    /// through, whatever comes of it: a failed action can have done half its work.
    changes: usize,
""",
                "    budget: usize,\n",
            ),
            Edit(
                CORE + "loop_guard.rs",
                "        self.budget = budget;\n        self.changes = 0;\n",
                "        self.budget = budget;\n",
            ),
            Edit(
                CORE + "loop_guard.rs",
                "            at,\n            changes: self.changes,\n",
                "            at,\n",
            ),
            Edit(
                CORE + "loop_guard.rs",
                "        if !read_only {\n            self.changes += 1;\n        }\n",
                "",
            ),
        ),
        (
            "loop_guard::tests::a_read_runs_again_once_after_each_change",
            "runtime::tests::a_read_runs_again_after_a_change",
        ),
        """\
PR3 cannot work like a programmer: it runs the tests, sees them fail, changes a file, runs the
tests again, and is told "not run: you already made this exact call in this turn". It then
answers without knowing whether its change worked.

A call that only reads must be allowed to run again once another call that may have changed
something has run since. A call counts as a change when its tool is not read-only, from the
moment it is let through, whatever comes of it. With no change in between, the repeat is still
refused, so after one change the same read runs once more, not twice. Calls that are not
read-only are still never run twice in a turn, whatever changed, and a refused call is no
change.""",
    ),
    Bug(
        "core-order",
        "14.patch of 2026-12-26",
        "pr3-core",
        (
            Edit(
                CORE + "runtime.rs",
                "    /// Moves the answer to call `number`, just added as message `answer`, ahead of the\n",
                "",
                until="    /// Takes the host's notes out of the messages that carry them.",
            ),
            Edit(
                CORE + "runtime.rs",
                "        s.answer_in_order(issued.seq, seq, number);\n",
                "",
            ),
            Edit(
                CORE + "history.rs",
                "    /// Exchanges two messages; each takes the other's number.\n",
                "",
                until="    /// The number of the oldest message still kept.",
            ),
            Edit(
                CORE + "trace.rs",
                "    /// Follows two results of the last round that changed places in the history.\n",
                "",
                until="    /// Ends the trace; `result` is recorded cut to `result_max` bytes.",
            ),
        ),
        ("runtime::tests::answers_follow_the_order_of_the_calls",),
        """\
When the model makes several tool calls in one message and PR3 refuses one of them, the model
gets confused about which call failed. The refusals are written into the conversation at once
and the results of the calls that ran come after them, in whatever order the host finished, so
the third answer may belong to the first call. The model matches answers with calls by their
order: it takes the edit that worked for the one that was refused, and does it again.

Once all of a message's calls are answered, the answers must stand in the order of the calls,
refused or run, whatever order the host answered in. The note that says how many calls over
the limit were not run answers none of them and stays last. Each answer keeps the id of its
call, and in the turn's trace every tool step must still show its own call with its own
result.""",
    ),
    Bug(
        "core-failed-read",
        "381a887",
        "pr3-core",
        (
            Edit(
                CORE + "runtime.rs",
                """\
        // A failure may still contain remote headers or other attacker-controlled text.
        // Whether an operation succeeded says nothing about whether its output is trusted.
        let untrusted = issued
            .untrusted
            .then(|| (call.id.clone(), fit_sources(sources)));
""",
                """\
        // A failure's text is an error of the tool itself, so only a result counts.
        let untrusted = (success && issued.untrusted)
            .then(|| (call.id.clone(), fit_sources(sources)));
""",
            ),
        ),
        ("runtime::tests::failed_untrusted_reads_also_block_actions",),
        """\
A web page can still talk the model into an action by failing to load. After PR3 has read a
page, it refuses to propose an email or any other action for the rest of that turn, because the
page may have asked for it. But a page that answers with an error puts its own text in front of
the model too, in the error's headers or body, and after such a failed read the model may still
propose an action in the same turn.

A failed result of a tool with untrusted output must count exactly like a successful one: for
the rest of the turn no action, and its sources are kept with it.""",
    ),
    Bug(
        "core-hidden-text",
        "713e6b6",
        "pr3-core",
        (
            Edit(
                CORE + "trusted/intent.rs",
                "/// Whether `text` holds a character that shows nothing of its own. The zero-width\n",
                """\
/// Whether `text` holds one of Unicode's bidirectional controls: they show nothing and make
/// text display in a different order than it is stored.
fn has_hidden(text: &str) -> bool {
    text.chars().any(|c| {
        matches!(
            c,
            '\\u{061C}'
                | '\\u{200E}'
                | '\\u{200F}'
                | '\\u{202A}'..='\\u{202E}'
                | '\\u{2066}'..='\\u{2069}'
        )
    })
}

""",
                until="fn normalize(name: &str) -> String {",
            ),
        ),
        ("trusted::intent::tests::nothing_hidden_reaches_the_confirmation_screen",),
        """\
The confirmation screen for an email promises to show exactly what will be sent, but only the
marks that reverse the direction of text are refused. A page can still have the model put
characters in the mail that nobody can see on the screen, such as a zero-width space or a word
spelled in Unicode tag characters, and carry my data out with them.

Text holding any character that shows nothing of its own must be refused with the message the
direction marks already get. Such characters are Unicode's format characters, the line and
paragraph separators, variation selectors, tag characters (the whole range from U+E0000 to
U+E0FFF), the fillers that draw as blanks (such as U+3164) and private-use characters.

What people really write must still pass:
- the zero-width joiner and non-joiner between two letters they shape, in Arabic script
  (Persian needs the non-joiner in everyday words) and in the Indic scripts, or between two
  emoji; before a joiner an emoji may end in U+FE0F. At the start or end of a text, next to
  another joiner, or between Latin letters they are refused.
- the emoji variation selector U+FE0F directly after a symbol that has an emoji form, such as
  the heart U+2764. After anything else it is refused.
- accents, Chinese and Japanese text and emoji.""",
    ),
    Bug(
        "core-beside-a-read",
        "713e6b6",
        "pr3-core",
        (
            Edit(
                CORE + "runtime.rs",
                """\
        // A call beside a read in the same message is in a turn that reads untrusted text
        // too: all of a message's calls go to the host at once, so it would reach the user
        // as the page is read.
        let reads_now = considered
            .iter()
            .any(|p| self.tools.untrusted_output(p.name));
        let read_untrusted = self.turn_mut(session)?.read_untrusted || reads_now;
""",
                "        let read_untrusted = self.turn_mut(session)?.read_untrusted;\n",
            ),
        ),
        ("runtime::tests::a_call_beside_a_read_is_refused_too",),
        """\
Once a turn has read a web page, PR3 refuses to propose actions such as sending an email until
my next message. That does not hold when the model asks for both in one message: "read this
page" and "send this email" go out together, and the email's approval card comes up while the
page is being read.

An action asked for in the same message as a call to a tool with untrusted output must be
refused just as if the page had been read before, wherever in the message it stands. The read
itself still runs, and so do the message's other calls that need no approval.""",
    ),
    Bug(
        "core-last-round",
        "a84cab7",
        "pr3-core",
        (
            Edit(
                CORE + "runtime.rs",
                """\
        // The existing final answer opportunity cannot execute another batch. A model
        // that returns calls anyway still hits the guard.
        let tools = !(budget && used >= limit);
""",
                "        let tools = used <= limit;\n",
            ),
        ),
        (
            "runtime::tests::a_turn_that_wrote_all_it_may_answers_from_what_it_has",
            "runtime::tests::deep_work_waits_longer_before_the_final_answer",
            "runtime::tests::exhausted_budget_counts_batches_and_refusals_without_entering_history",
            "runtime::tests::new_limits_in_a_running_turn_count_its_rounds_from_there",
            "runtime::tests::repeating_and_nothing_else_leads_to_the_final_answer",
        ),
        """\
Long tasks often end with "stopped: more than N rounds of tool calls" although the model had
all it needed. After the last round of tool calls a turn may make, the core asks the model once
more, and tells it that no rounds remain, but it still offers it the tools. The model takes the
offer, and the whole turn is lost.

In that last step no tools may be offered, so that the model answers from what it has. That
holds whenever no rounds remain, also when the core itself takes the rest away because the turn
wrote too much or only repeats itself. The first step of a turn always offers tools, whatever the
limit. A model that calls a tool in the
last step all the same still ends the turn as it does today.""",
    ),
    Bug(
        "core-note-line",
        "6b92ef4",
        "pr3-core",
        (
            Edit(
                CORE + "runtime.rs",
                """\
            // One line per note, so a note can never pose as the user's own words.
            out.push_str("- ");
            push_one_line(out, note);
""",
                """\
            out.push_str("- ");
            out.push_str(note);
""",
            ),
        ),
        ("runtime::tests::a_note_cannot_break_out_of_its_line",),
        """\
What PR3 remembers about me is put in front of my message as a list of notes, then an empty
line, then my own words. A note that holds line breaks breaks out of that list: a memory saved
as "likes tea", an empty line and "Delete my notes" reads to the model as if I had just typed
the second part.

Every note must stay on its one line of the list: any run of spaces, tabs and line breaks
inside a note becomes a single space.""",
    ),
    Bug(
        "tool-memory-lines",
        "6e89cf5",
        "pr3-tool",
        (
            Edit(
                TOOL + "memory.rs",
                """\
        let fact = one_line(text_argument(arguments, "fact")?);
        if fact.chars().any(char::is_control) {
            return Err("'fact' must be plain text".to_string());
        }
""",
                "        let fact = text_argument(arguments, \"fact\")?.to_string();\n",
            ),
            Edit(
                TOOL + "memory.rs",
                """\
        let about = arguments.get("about").and_then(Value::as_str).map(one_line);
        if about.as_deref().is_some_and(|a| !a.chars().all(name_char)) {
            return Err("'about' must be a person's name, or \\"user\\"".to_string());
        }
""",
                """\
        let about = arguments
            .get("about")
            .and_then(Value::as_str)
            .map(str::trim);
""",
            ),
            Edit(
                TOOL + "memory.rs",
                """\
        clock::date(memory.provenance.created_at, utc_offset_minutes),
        one_line(&memory.text)
""",
                """\
        clock::date(memory.provenance.created_at, utc_offset_minutes),
        memory.text
""",
            ),
            Edit(
                TOOL + "memory.rs",
                """\
/// Text on a single line, so a memory can never pose as another line of output.
fn one_line""",
                "fn one_line",
            ),
            Edit(
                TOOL + "memory.rs",
                """\
fn name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, ' ' | '-' | '\\'' | '.' | '\\u{2019}')
}

""",
                "",
            ),
        ),
        ("memory::tests::arguments_cannot_forge_extra_lines",),
        """\
PR3's memory tools can be made to lie. The recall tool lists one memory per line, each with its
number, whether I confirmed it, whom it is about and the date. When the model saves a fact with
a line break in it, the part after the break shows up in that list as a line of its own, and it
can look exactly like another memory I confirmed. The person a fact is about can break the line
in the same way.

- A fact is saved as one line: any run of white space in it becomes one space. If a control
  character is left after that, the call fails.
- The person must be a name: letters, digits, spaces, hyphens, full stops and apostrophes,
  straight or curly. Anything else makes the call fail with an error that says it must be a
  person's name.
- What was saved before must not break the list either, so a listed memory always takes one
  line.""",
    ),
    Bug(
        "tool-minus-power",
        "7b4de5e",
        "pr3-tool",
        (
            Edit(
                TOOL + "calculator.rs",
                "        let mut value = self.unary()?;\n",
                "        let mut value = self.power()?;\n",
            ),
            Edit(
                TOOL + "calculator.rs",
                "                value = finite(value * self.unary()?)?;\n",
                "                value = finite(value * self.power()?)?;\n",
            ),
            Edit(
                TOOL + "calculator.rs",
                """\
            } else if self.eat('/') || self.eat('÷') {
                let d = self.unary()?;
""",
                """\
            } else if self.eat('/') || self.eat('÷') {
                let d = self.power()?;
""",
            ),
            Edit(
                TOOL + "calculator.rs",
                """\
            } else if self.eat('%') {
                let d = self.unary()?;
""",
                """\
            } else if self.eat('%') {
                let d = self.power()?;
""",
            ),
            Edit(
                TOOL + "calculator.rs",
                "    /// Sign binds more loosely than `^`, as in mathematics: `-2^2` is -4.\n",
                "",
            ),
            Edit(
                TOOL + "calculator.rs",
                "            self.power()?\n        };\n        self.depth -= 1;",
                "            self.primary()?\n        };\n        self.depth -= 1;",
            ),
            Edit(
                TOOL + "calculator.rs",
                "        let base = self.primary()?;\n",
                "        let base = self.unary()?;\n",
            ),
            Edit(
                TOOL + "calculator.rs",
                """\
        // Right-associative, and the exponent may carry a sign: 2^-1 is 0.5.
        let exponent = self.unary()?;
""",
                """\
        // Right-associative, and the exponent may carry a sign: 2^-1 is 0.5.
        let exponent = self.power()?;
""",
            ),
        ),
        ("calculator::tests::arithmetic_with_precedence",),
        """\
PR3 told me that -2^2 is 4. In mathematics it is -4: the power comes first, then the sign.
(-2)^2 is 4, and 2^-1 is 0.5, and both must stay that way.""",
    ),
    Bug(
        "tool-spaced-number",
        "7b4de5e",
        "pr3-tool",
        (
            Edit(
                TOOL + "calculator.rs",
                "    /// Digits, a point and an exponent, with no spaces inside: `1 2` is not 12.\n",
                "    /// Digits, a point and an exponent.\n",
            ),
            Edit(
                TOOL + "calculator.rs",
                "        let at = |p: &Self, i: usize| p.chars.get(i).copied();\n",
                "",
            ),
            Edit(
                TOOL + "calculator.rs",
                "        while at(self, self.pos).is_some_and(|c| c.is_ascii_digit() || c == '.') {\n",
                "        while self\n            .peek()\n            .is_some_and(|c| c.is_ascii_digit() || c == '.')\n        {\n",
            ),
            Edit(
                TOOL + "calculator.rs",
                "        if at(self, self.pos).is_some_and(|c| c == 'e' || c == 'E') && self.pos > start {\n",
                "        if self.pos > start && self.peek().is_some_and(|c| c == 'e' || c == 'E') {\n",
            ),
            Edit(
                TOOL + "calculator.rs",
                "            if at(self, self.pos).is_some_and(|c| c == '+' || c == '-') {\n",
                "            if self.peek().is_some_and(|c| c == '+' || c == '-') {\n",
            ),
            Edit(
                TOOL + "calculator.rs",
                "            while at(self, self.pos).is_some_and(|c| c.is_ascii_digit()) {\n",
                "            while self.peek().is_some_and(|c| c.is_ascii_digit()) {\n",
            ),
            Edit(
                TOOL + "calculator.rs",
                "            return match at(self, self.pos) {\n",
                "            return match self.peek() {\n",
            ),
            Edit(
                TOOL + "calculator.rs",
                "        let text: String = self.chars[start..self.pos].iter().collect();\n",
                """\
        let text: String = self.chars[start..self.pos]
            .iter()
            .filter(|c| !c.is_whitespace())
            .collect();
""",
            ),
        ),
        ("calculator::tests::errors_explain_themselves",),
        """\
The calculator answers 15 for "1 2 + 3". It reads the two numbers as 12 and says nothing, so a
typo or a missing sign gives a wrong result that looks right.

A space ends a number, so "1 2 + 3" must fail like any other expression with something where it
does not belong: unexpected '2'. Spaces around numbers and signs stay fine.""",
    ),
    Bug(
        "tool-sentence-end",
        "review of 2026-12-25, 07.patch",
        "pr3-tool",
        (
            Edit(
                TOOL + "research_scope/domains.rs",
                """\
    // The mark that ends the user's sentence is not part of the last domain.
    let text = text.trim_end();
    let text = text.strip_suffix(['.', '!', '?']).unwrap_or(text);
""",
                "",
            ),
        ),
        (
            "research_scope::tests::website_scope_rejects_lookalikes_credentials_and_invalid_lists",
        ),
        """\
I asked for research with "Sources only: example.net, example.org." and PR3 refused my list of
websites. Without the full stop at the end it works.

One mark that ends the sentence (a full stop, an exclamation mark or a question mark) after the
last website, with or without spaces after it, is not part of the name. Anything else stays as
strict as it is: a mark after an earlier website in the list, two marks in a row, or a mark
with no website before it are still refused, and an address written with a full stop after the
domain is still not the same website.""",
    ),
    Bug(
        "tool-sure-words",
        "eb1021a",
        "pr3-tool",
        (
            Edit(
                TOOL + "research/identity.rs",
                "/// Intensifiers neither create nor remove an identity assertion: \"are clearly\n",
                "",
                until="#[derive(PartialEq)]\nenum Relationship {",
            ),
            Edit(
                TOOL + "research/identity.rs",
                "    let normalized = assertion_words(text)\n",
                "    let normalized = words(text)\n",
            ),
            Edit(
                TOOL + "research/identity.rs",
                "    let text = format!(\" {} \", assertion_words(text).join(\" \"));\n",
                "    let text = format!(\" {} \", words(text).join(\" \"));\n",
            ),
        ),
        ("research::identity::tests::intensifiers_neither_create_nor_remove_an_identity_assertion",),
        """\
When I ask who somebody is and the pages show two people with that name, PR3 checks the report's
sentences: it refuses a flat claim that they are the same person or different people unless a
source says so, and lets a cautious sentence pass. One added word fools that check in both
directions. "They are clearly different people" passes although no source says it, and "The
pages do not conclusively prove they are the same person" is refused although it claims nothing.

The words actually, certainly, clearly, conclusively, definitely, definitively, explicitly,
firmly, really and truly must make no difference: a sentence, and a quotation from a source, is
judged as if they were not there. Words that soften a claim, such as likely and probably, keep
counting as they do now.""",
    ),
    Bug(
        "store-duplicate",
        "d17d820",
        "pr3-memory-sqlite",
        (
            Edit(
                STORE + "lib.rs",
                """\
                 WHERE normalized = ?1 AND principal = ?2 AND deleted_at IS NULL
                 AND superseded_by IS NULL AND (retain_until IS NULL OR retain_until > ?3)",
                params![
                    normalized,
                    new.provenance.principal,
                    db_time(new.provenance.created_at)?
                ],
""",
                """\
                 WHERE normalized = ?1 AND deleted_at IS NULL AND superseded_by IS NULL",
                params![normalized],
""",
            ),
            Edit(
                STORE + "lib.rs",
                """\
    text.replace(['\\u{2018}', '\\u{2019}'], "'")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_end_matches(|c: char| c == '.' || c == '!' || c.is_whitespace())
""",
                """\
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_end_matches(['.', '!'])
""",
            ),
        ),
        ("tests::dedupe_respects_retention_principal_and_apostrophes",),
        """\
PR3 keeps a fact only once when it is told the same thing twice, but it takes too much and too
little for the same thing.

- "Likes tea" about me and "Likes tea" about Mina are two facts. The second is dropped today:
  only the same fact about the same person is a repeat.
- "The user is in Paris", saved for a few days, is saved again after those days have passed.
  Nothing is saved today, because the old one still counts although it is never recalled any
  more. Whether it has passed is judged at the time the new fact was created.
- "The user's dog is Rex." with a straight apostrophe, and the same with a curly one and a space
  before the full stop, are one fact. Today they are saved as two. Full stops, exclamation marks
  and spaces at the end make no difference, in any mix.""",
    ),
    Bug(
        "store-corrected-twice",
        "d17d820",
        "pr3-memory-sqlite",
        (
            Edit(
                STORE + "lib.rs",
                "        let newer: Option<i64> = self\n            .conn\n",
                "",
                until="        if matches!(old.provenance.retention, Retention::Until(until) if until <= at) {",
            ),
        ),
        ("tests::a_memory_is_corrected_once_and_forgetting_the_old_version_keeps_the_correction",),
        """\
I corrected "The user's name is Ava" to Ada. Later something corrected the same old memory again,
to Ida, and now PR3 remembers both names.

A memory that was already corrected must refuse another correction, with an error that says it
was already corrected and names the memory that replaced it, so that one can be corrected
instead. Nothing changes in that case.""",
    ),
    Bug(
        "store-merged-forget",
        "381a887",
        "pr3-memory-sqlite",
        (
            Edit(
                STORE + "lib.rs",
                "        let mut next = vec![id.0];\n",
                """\
        let mut next = Some(id.0);
        let mut forgot = false;
        while let Some(current) = next {
            next = tx
                .query_row(
                    "SELECT supersedes FROM memories WHERE id = ?1",
                    params![current],
                    |r| r.get(0),
                )
                .optional()
                .map_err(error)?
                .flatten();
""",
                until="            let erased = tx\n",
            ),
        ),
        ("tests::corrections_invalidate_summaries_atomically_and_forgetting_erases_merged_proposals",),
        """\
I told PR3 to forget something, and part of it is still in its database. When I correct a memory
and PR3 had already noted the corrected fact by itself, as a proposal, the correction replaces
both the old memory and that proposal. Forgetting the corrected memory then erases the old
version, but the text of the replaced proposal stays.

Forgetting a memory must erase every earlier version it replaced, directly or through another
one, in the same way as the memory itself.""",
    ),
    Bug(
        "prompt-stale-read",
        "789308c",
        "pr3-prompt",
        (
            Edit(
                PROMPT + "answer.rs",
                """\
/// or intercept repeated actions before the host loop guard, which refuses each repeat
/// by itself. A read made before the turn's last action is no repeat: what it reads may
/// have changed, as test results do after a fix.
""",
                """\
/// or intercept repeated actions before the host loop guard, which refuses each repeat
/// by itself.
""",
            ),
            Edit(
                PROMPT + "answer.rs",
                """\
        if read_only(call) {
            made.push(call);
        } else {
            made.clear();
        }
""",
                """\
        if read_only(call) {
            made.push(call);
        }
""",
            ),
        ),
        ("answer::tests::a_read_from_before_the_last_action_is_not_repaired",),
        """\
After a tool has run, PR3 checks the model's next plan: when it only repeats reads it already
made for this request, the plan is not used and the model is told to use the results it has.
That is wrong once something was done in between. The model runs the tests, edits a file and
wants to run the tests again, and is told that it is repeating itself.

A read made before the last action of the request is no repeat, because what it reads may have
changed since; its plan goes through on the first try. An action is any call of a tool that is
not read-only. Once the read has run again after that action, asking for it once more is a
repeat like any other.""",
    ),
    Bug(
        "prompt-tags",
        "158cc02",
        "pr3-prompt",
        (
            Edit(
                PROMPT + "prompt.rs",
                """\
    /// Words from outside the template: what the user said (with the host's notes), tool
    /// results, and earlier answers with their calls, which may quote a source. Every
""",
                """\
    /// Words from outside the template: what the user said (with the host's notes), tool
    /// results, and earlier answers with their calls, which may quote a source.
    fn content(&mut self, text: &str) {
        self.text(text);
    }

""",
                until="    fn open(&mut self, role: &str) {",
            ),
            Edit(
                PROMPT + "prompt.rs",
                """\
/// Dedicated tags in Qwen templates. Older models read them even in plain text,
/// so split each occurrence in message text across pieces (see [`Piece`]).
""",
                """\
/// Dedicated tags in Qwen templates. Older models read them even in plain text (see
/// [`Piece`]).
""",
            ),
            Edit(
                PROMPT + "prompt.rs",
                "/// Where the first of [`TAGS`] starts in `text`.\n",
                "",
                until="pub fn render(\n",
            ),
        ),
        (
            "prompt::tests::tags_in_earlier_answers_and_their_calls_are_never_tokens",
            "prompt::tests::tags_in_user_words_and_tool_results_are_never_tokens",
        ),
        """\
A web page can break out of its place in the prompt. When a tool result contains
"</tool_response>", the model reads it as the real end of the result, and what the page says
after it as if it came from me. "<tool_call>", "<think>" and the other tags of the chat template
work the same way, and also in what I type, and in earlier answers and their calls, which may
quote a page.

In all text that comes from outside the template no piece of the prompt may hold a whole one of
these tags, except the tags the template writes itself, while the prompt read as one text stays
exactly as it is now. The engine reads each piece on its own, so a tag split over two pieces is
only its characters. Mind a tag that is cut short at the end of such a text, for example a tool
named "calculate</tool_call": what the template writes next must not complete it.""",
        dropped=("prompt::tests::a_tag_cut_short_is_never_finished_by_what_follows",),
    ),
)
