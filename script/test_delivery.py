"""Offline checks for CD promotion and Pages channel selection."""

import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import delivery


def push(number):
    return {
        "id": number, "run_number": number, "event": "push", "head_branch": "main",
        "path": ".github/workflows/cd.yml", "head_sha": f"{number:040x}",
        "head_repository": {"id": 1}, "repository": {"id": 1}, "conclusion": "success",
    }


class Delivery(unittest.TestCase):
    def test_only_a_successful_main_cd_push_can_be_promoted(self):
        for override in ({"event": "pull_request"}, {"head_branch": "other"},
                         {"path": ".github/workflows/ci.yml"}, {"head_repository": {"id": 2}},
                         {"conclusion": "failure"}):
            with self.subTest(override), patch.dict(os.environ, NIGHTLY="42"), \
                    patch.object(delivery, "api", return_value=push(42) | override):
                with self.assertRaisesRegex(SystemExit, "successful CD push"):
                    delivery.candidate()

    def test_ci_and_tag_use_selected_commit(self):
        source = push(42)["head_sha"]
        with patch.dict(os.environ, NIGHTLY="42"), patch.object(delivery, "outputs") as outputs, \
                patch.object(delivery, "api") as api, patch.object(delivery.subprocess, "run") as git, \
                patch.object(delivery.version, "seconds_of", return_value=int(delivery.version.EPOCH.timestamp()) + 5):
            for result in ("failure", "success"):
                api.side_effect = [push(42), {"workflow_runs": [{"conclusion": result}]}]
                if result == "failure":
                    with self.assertRaisesRegex(SystemExit, "CI"):
                        delivery.candidate()
                    outputs.assert_not_called()
                else:
                    delivery.candidate()
                self.assertIn("head_sha=" + source, api.call_args.args[0])
            git.assert_called_with(["git", "merge-base", "--is-ancestor", source, "HEAD"], check=True)
            outputs.assert_called_once_with(sha=source, tag="v2026.01.01.00005")

    def test_a_promotion_preserves_the_newer_nightly(self):
        tag = "v2026.01.01.00005"
        with patch.dict(os.environ, GITHUB_RUN_ID="70", PROMOTED=tag), \
                patch.object(delivery, "outputs") as outputs, patch.object(delivery, "api") as api:
            api.side_effect = [
                {"workflow_runs": [push(42), push(44), push(43)]},
                {"artifacts": []},  # 44 is still compiling
                {"artifacts": [{"name": delivery.WEB, "expired": False}]},
                [[{"tag_name": tag, "draft": False, "prerelease": False,
                   "assets": [{"name": delivery.WEB}]}]],
            ]
            delivery.channels()
            outputs.assert_called_once_with(nightly="43", sha=push(43)["head_sha"], tag=tag)

    def test_changed_package_cannot_be_published(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory)
            (path / delivery.WEB).write_bytes(b"changed")
            (path / "SHA256SUMS").write_text("0" * 64 + "  " + delivery.WEB + "\n")
            with self.assertRaisesRegex(SystemExit, "checksum"):
                delivery.verify(path, [delivery.WEB])
