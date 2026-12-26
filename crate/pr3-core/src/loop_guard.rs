//! Keeps an agent from repeating itself. Grew out of OpenJarvis's `LoopGuard`
//! (rust/crates/openjarvis-agents/src/loop_guard.rs): identical calls and an overall
//! call budget. `no_std`, so calls are compared by name and canonical arguments, where
//! the history keeps them, instead of by a SHA-256 digest.
//!
//! Unlike OpenJarvis's, a repeat does not end the turn: the call is refused and the model
//! goes on from the result it already has. A call that only reads may also run again once
//! another call may have changed what it reads: test, fix, test again is work, not a loop.
//! In a turn long enough for the model to have lost an early result, it may read again too.
//!
//! OpenJarvis's A-B-A-B ping-pong check is left out. Compared by tool name alone it
//! stops legitimate turns such as search, open, search, open; compared with arguments it
//! can never fire, because the repeated call is already caught as identical.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::types::ToolCall;

/// Where a call is: call `.1` of the message numbered `.0`.
pub(crate) type Place = (u64, usize);

/// After this many further calls a read may run again with nothing changed: by then the
/// host may have left its result out of the prompt to make room. More than an ordinary
/// turn may make in all (`Config::max_tool_calls_per_turn`), so only deep work gets there.
const REREAD_AFTER: usize = 16;

/// What becomes of a call.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    Run,
    /// The turn already made this call, and running it again would tell nothing new or
    /// do the same thing twice.
    Repeat,
    /// Why the turn must stop.
    Stop(String),
}

/// A call that ran, by where the history keeps it, so none is copied.
#[derive(Debug)]
struct Seen {
    at: Place,
    /// [`LoopGuard::changes`] when it ran.
    changes: usize,
    /// [`LoopGuard::calls`] before it ran.
    calls: usize,
}

impl Seen {
    /// Whether running it again at `now` would read the same, and the model still has it.
    fn still_holds(&self, now: &Self) -> bool {
        self.changes == now.changes && now.calls.saturating_sub(self.calls) < REREAD_AFTER
    }
}

/// The calls run this turn. A turn holds at most `Config::max_tool_calls_per_turn` of
/// them, so a scan is cheap.
#[derive(Debug, Default)]
pub(crate) struct LoopGuard {
    seen: Vec<Seen>,
    calls: usize,
    budget: usize,
    /// Calls run so far that may have changed something. Counted when a call is let
    /// through, whatever comes of it: a failed action can have done half its work.
    changes: usize,
}

impl LoopGuard {
    #[cfg(test)]
    pub(crate) fn new(budget: usize) -> Self {
        let mut guard = Self::default();
        guard.reset(budget);
        guard
    }

    /// Starts a new turn, keeping the buffer.
    pub(crate) fn reset(&mut self, budget: usize) {
        self.seen.clear();
        self.calls = 0;
        self.budget = budget;
        self.changes = 0;
    }

    /// Judges the call at `at`, whose tool is `read_only` or not, and records it if it
    /// runs; `find` finds any of the turn's calls by its place. The host runs calls in
    /// the order they are judged.
    pub(crate) fn check<'a>(
        &mut self,
        at: Place,
        read_only: bool,
        find: impl Fn(Place) -> Option<&'a ToolCall>,
    ) -> Verdict {
        let now = Seen {
            at,
            changes: self.changes,
            calls: self.calls,
        };
        let earlier = find(at).and_then(|call| {
            let same = |seen: &ToolCall| seen.arguments == call.arguments && seen.name == call.name;
            self.seen
                .iter_mut()
                .find(|seen| find(seen.at).is_some_and(same))
        });
        match earlier {
            Some(seen) if !read_only || seen.still_holds(&now) => return Verdict::Repeat,
            Some(seen) => *seen = now,
            None => self.seen.push(now),
        }
        self.calls += 1;
        if self.calls > self.budget {
            return Verdict::Stop(format!(
                "tool budget exceeded: {} calls (budget {})",
                self.calls, self.budget
            ));
        }
        if !read_only {
            self.changes += 1;
        }
        Verdict::Run
    }
}

#[cfg(test)]
#[allow(clippy::indexing_slicing)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    fn call(name: &str, arguments: &str) -> ToolCall {
        ToolCall {
            id: "c".to_string(),
            name: name.to_string(),
            arguments: arguments.to_string(),
        }
    }

    /// Checks one message's calls in order and says which run. `write` and `send` may
    /// change something; every other tool only reads.
    fn runs(g: &mut LoopGuard, calls: &[ToolCall]) -> Vec<bool> {
        let find = |(_, index): Place| calls.get(index);
        (0..calls.len())
            .map(|index| {
                let read_only = !matches!(calls[index].name.as_str(), "write" | "send");
                g.check((0, index), read_only, find) == Verdict::Run
            })
            .collect()
    }

    #[test]
    fn a_repeat_with_nothing_changed_is_caught() {
        let mut g = LoopGuard::new(16);
        let calls = [
            call("calc", r#"{"e":"2+2"}"#),
            call("calc", r#"{"e":"2+2"}"#),
            call("calc", r#"{"e":"2+2"}"#),
        ];
        assert_eq!(runs(&mut g, &calls), [true, false, false]);
    }

    #[test]
    fn a_read_runs_again_once_after_each_change() {
        let mut g = LoopGuard::new(16);
        let calls = [
            call("test", "{}"),
            call("write", "a"),
            call("test", "{}"),
            call("test", "{}"),
            call("write", "b"),
            call("test", "{}"),
        ];
        assert_eq!(runs(&mut g, &calls), [true, true, true, false, true, true]);
    }

    /// Sending the same thing twice is never what a change in between makes right, and a
    /// refused action is no change that lets a read go round again.
    #[test]
    fn an_action_never_runs_twice() {
        let mut g = LoopGuard::new(16);
        let calls = [
            call("send", "x"),
            call("write", "a"),
            call("send", "x"),
            call("test", "{}"),
            call("send", "x"),
            call("test", "{}"),
        ];
        assert_eq!(
            runs(&mut g, &calls),
            [true, true, false, true, false, false]
        );
    }

    /// Only a turn with far more calls than an ordinary one gets this far.
    #[test]
    fn a_read_may_run_again_once_many_others_have() {
        assert!(crate::Config::default().max_tool_calls_per_turn < REREAD_AFTER);
        let mut g = LoopGuard::new(200);
        let mut calls = vec![call("open", "first"), call("send", "x")];
        calls.extend((0..REREAD_AFTER - 2).map(|n| call("open", &n.to_string())));
        // Too soon, one more, then late enough, and not twice in a row.
        calls.extend([
            call("open", "first"),
            call("open", "more"),
            call("open", "first"),
            call("open", "first"),
            call("send", "x"),
        ]);
        let ran = runs(&mut g, &calls);
        assert!(ran[..REREAD_AFTER].iter().all(|&ran| ran));
        // The action after the first read counts as a change, so that read runs again.
        assert_eq!(ran[REREAD_AFTER..], [true, true, false, false, false]);
    }

    #[test]
    fn alternating_tools_with_new_arguments_pass() {
        let mut g = LoopGuard::new(16);
        let calls = [
            call("search", "a"),
            call("open", "x"),
            call("search", "b"),
            call("open", "y"),
        ];
        assert_eq!(runs(&mut g, &calls), [true; 4]);
    }

    /// Repeats are not counted: they cost nothing.
    #[test]
    fn budget_is_enforced_on_the_calls_that_run() {
        let mut g = LoopGuard::new(2);
        let calls = [
            call("a", "1"),
            call("a", "1"),
            call("a", "2"),
            call("a", "3"),
        ];
        let find = |(_, index): Place| calls.get(index);
        let verdicts: Vec<_> = (0..4).map(|i| g.check((0, i), true, find)).collect();
        assert_eq!(verdicts[..3], [Verdict::Run, Verdict::Repeat, Verdict::Run]);
        assert!(matches!(&verdicts[3], Verdict::Stop(why) if why.contains("tool budget")));
    }

    /// A call is compared with those of earlier messages too, each found at its own
    /// place; the same name with other arguments, or other name with the same, is new.
    #[test]
    fn calls_of_earlier_messages_are_found_by_place() {
        let mut g = LoopGuard::new(16);
        let messages = [
            [call("calc", "{}"), call("open", "x")],
            [call("calc", "{\"e\":1}"), call("search", "x")],
            [call("open", "y"), call("open", "x")],
        ];
        let find = |(seq, index): Place| messages.get(seq as usize)?.get(index);
        let mut verdicts = Vec::new();
        for seq in 0..3 {
            for index in 0..2 {
                verdicts.push(g.check((seq, index), true, find) == Verdict::Repeat);
            }
        }
        assert_eq!(verdicts, [false, false, false, false, false, true]);
    }

    #[test]
    fn a_reset_forgets_the_last_turn() {
        let mut g = LoopGuard::new(16);
        let calls = [call("calc", "{}")];
        assert_eq!(runs(&mut g, &calls), [true]);
        g.reset(16);
        assert_eq!(runs(&mut g, &calls), [true]);
    }
}
