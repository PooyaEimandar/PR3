"""Fast checks of the repair suite's own code. Whether the bugs are fair is `prove.py`'s."""

from __future__ import annotations

import shutil
import socket
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))

import build
import work
from bug import BUGS, Bug, Edit, without_test

CODE = '''\
//! Sums.

pub fn add(a: u32, b: u32) -> u32 {
    a.saturating_add(b)
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::panic
)]
mod tests {
    use super::*;

    #[test]
    fn small() {
        assert_eq!(add(1, 2), 3);
    }

    /// Never wraps.
    #[test]
    fn large() {
        for a in [1, 2] {
            assert_eq!(add(u32::MAX, a), u32::MAX);
        }
    }

    proptest! {
        #[test]
        fn any(a in 0..9u32) {
            assert_eq!(add(a, 0), a);
        }
    }
}
'''
SUM = "crate/pr3-core/src/sum.rs"
BUG = Bug(
    "sum",
    "abc",
    "pr3-core",
    (Edit(SUM, "a.saturating_add(b)", "a.wrapping_add(b)"),),
    ("sum::tests::large",),
    "report",
)


class Bugs(unittest.TestCase):
    def test_a_bug_changes_the_code_and_hides_only_its_tests(self):
        broken = BUG.broken({SUM: CODE})[SUM]
        self.assertIn("a.wrapping_add(b)", broken)
        self.assertNotIn("fn large", broken)
        self.assertNotIn("Never wraps", broken)
        self.assertIn("fn small", broken)
        self.assertIn("fn any", broken)
        self.assertEqual(broken.count("#[test]"), 2)
        self.assertNotIn("\n\n\n", broken)

    def test_a_test_inside_a_macro_can_go_too(self):
        self.assertNotIn("fn any", without_test(CODE, "any"))
        with self.assertRaises(ValueError):
            without_test(CODE, "missing")

    def test_an_edit_that_no_longer_fits_is_an_error(self):
        with self.assertRaises(ValueError):
            Edit(SUM, "a.checked_add(b)", "").apply({SUM: CODE})
        files = {SUM: CODE}
        Edit(SUM, "pub fn add", "", until="#[cfg(test)]").apply(files)
        self.assertTrue(files[SUM].startswith("//! Sums.\n\n#[cfg(test)]"))

    def test_the_bugs_are_well_formed(self):
        self.assertEqual(len({b.id for b in BUGS}), len(BUGS))
        for bug in BUGS:
            self.assertTrue(bug.hidden and bug.edits, bug.id)
            self.assertEqual({e.path.split("/")[1] for e in bug.edits}, {bug.crate}, bug.id)
            # A report must not say where the code is.
            for edit in bug.edits:
                self.assertNotIn(edit.path.rsplit("/", 1)[1], bug.report, bug.id)
            for name in (*bug.hidden, *bug.quiet, *bug.dropped):
                self.assertNotIn(name.rsplit("::", 1)[1], bug.report, bug.id)


class Judge(unittest.TestCase):
    def test_the_real_tests_replace_the_models(self):
        left = BUG.broken({SUM: CODE})[SUM].replace("assert_eq!(add(1, 2), 3);", "")
        final = work.with_real_tests({SUM: left}, {SUM: CODE})[SUM]
        self.assertIn("a.wrapping_add(b)", final)
        self.assertIn("assert_eq!(add(1, 2), 3);", final)
        self.assertIn("fn large", final)
        self.assertEqual(final.count("mod tests {"), 1)

    def test_a_file_the_model_added_or_emptied_is_judged_as_it_is(self):
        final = work.with_real_tests({"crate/pr3-core/src/new.rs": "// new\n"}, {SUM: CODE})
        self.assertEqual(final["crate/pr3-core/src/new.rs"], "// new\n")
        self.assertIn("fn large", final[SUM])


class Tools(unittest.TestCase):
    def setUp(self):
        self.repair = work.Repair.__new__(work.Repair)
        self.repair.given = {SUM: CODE, "crate/pr3-core/Cargo.toml": "[package]\n"}
        self.repair.files = dict(self.repair.given)
        self.repair.copy = mock.Mock()

    def test_search_names_the_line_and_can_be_narrowed(self):
        self.assertEqual(
            self.repair.call("search", {"text": "saturating"}),
            (True, f"{SUM}:4: a.saturating_add(b)"),
        )
        self.assertEqual(self.repair.call("search", {"text": "add", "path": "toml"})[1], "Nothing found.")
        self.assertFalse(self.repair.call("search", {"text": "a\nb"})[0])

    def test_only_rust_files_of_the_crates_can_change(self):
        change = {"path": SUM, "old": "a.saturating_add(b)", "new": "a + b"}
        self.assertTrue(self.repair.call("replace_text", change)[0])
        self.assertEqual(set(self.repair.changed()), {SUM})
        for path in ("crate/pr3-core/build.rs", "crate/other/src/a.rs", "../a.rs", "crate/pr3-core/src/../../a.rs"):
            self.assertFalse(self.repair.call("write_file", {"path": path, "content": ""})[0], path)
        toml = {"path": "crate/pr3-core/Cargo.toml", "old": "[package]", "new": ""}
        self.assertFalse(self.repair.call("replace_text", toml)[0])
        self.assertTrue(self.repair.call("write_file", {"path": "crate/pr3-core/src/a/b.rs", "content": ""})[0])

    def test_a_test_run_is_told_shortly(self):
        ran = self.repair.copy.test
        ran.return_value = (True, "test result: ok. 92 passed; 0 failed;")
        self.assertEqual(self.repair.call("run_tests", {"crate": "pr3-core"}), (True, "All 92 tests pass."))
        ran.assert_called_with(("pr3-core",), "")
        ran.return_value = (True, "test result: ok. 0 passed; 0 failed;")
        self.assertIn("No test", self.repair.call("run_tests", {"crate": "pr3-core", "name": "x"})[1])
        ran.return_value = (None, "   Compiling pr3-core\nerror[E0382]: use of moved value\n --> a.rs:1:1")
        told = self.repair.call("run_tests", {"crate": "pr3-core"})[1]
        self.assertTrue(told.startswith("It does not build.\nerror[E0382]"), told)
        ran.return_value = (
            False,
            "test sum::tests::large ... FAILED\ntest sum::tests::small ... ok\n\nfailures:\n\n"
            "---- sum::tests::large stdout ----\nthread 'x' panicked at a.rs:1:1:\nleft: 1\n\n\n"
            "failures:\n    sum::tests::large\n\ntest result: FAILED. 1 passed; 1 failed;",
        )
        told = self.repair.call("run_tests", {"crate": "pr3-core"})[1]
        self.assertEqual(
            told,
            "1 tests fail, 1 pass.\n\nsum::tests::large:\nthread 'x' panicked at a.rs:1:1:\nleft: 1",
        )
        self.assertFalse(self.repair.call("run_tests", {"crate": "pr3-app"})[0])
        self.assertFalse(self.repair.call("run_tests", {"crate": "pr3-core", "name": "--exact"})[0])


@unittest.skipUnless(shutil.which("sandbox-exec"), "model-written code only runs in sandbox-exec")
class Sandbox(unittest.TestCase):
    def test_a_program_writes_only_its_folder_and_reads_none_of_the_users(self):
        with tempfile.TemporaryDirectory(dir="/private/tmp") as name, tempfile.TemporaryDirectory(dir="/private/tmp") as other:
            root = Path(name).resolve()

            def run(script: str, seconds: int = 10, **more: object) -> tuple[int | None, str]:
                return build.sandboxed(["/bin/sh", "-c", script], root, seconds, **more)[:2]

            self.assertEqual(run("echo ok > mine && cat mine"), (0, "ok\n"))
            self.assertNotEqual(run(f"echo no > {other}/theirs")[0], 0)
            own = Path(build.__file__).resolve()
            if own.is_relative_to("/Users"):
                self.assertEqual(run(f"cat {own}")[1], "")
                self.assertTrue(run(f"cat {own}", reads=(own.parent,))[1])
            with socket.create_server(("127.0.0.1", 0)) as server:
                reach = f"nc -z -w 2 127.0.0.1 {server.getsockname()[1]}"
                self.assertEqual(subprocess.run(reach.split(), capture_output=True).returncode, 0)
                self.assertNotEqual(run(reach)[0], 0)
            self.assertIsNone(run("sleep 5", seconds=1)[0])


if __name__ == "__main__":
    unittest.main()
