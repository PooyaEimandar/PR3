"""Offline checks for CD promotion and Pages channel selection."""

from contextlib import chdir
import json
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
                {"workflow_runs": [push(42), push(44) | {"conclusion": None}, push(43)]},
                {"artifacts": [{"name": delivery.WEB, "expired": False}]},  # apps still building
                {"artifacts": [{"name": delivery.WEB, "expired": False}]},
                [[{"tag_name": tag, "draft": False, "prerelease": False,
                   "assets": [{"name": delivery.WEB}]}]],
            ]
            delivery.channels()
            outputs.assert_called_once_with(nightly="43", sha=push(43)["head_sha"], tag=tag)

    def test_site_links_only_matching_and_available_packages_from_each_channel(self):
        tag, name = "v2026.01.01.00005", "2026.01.02.00010"
        stable = {"sha": push(41)["head_sha"], "run_id": "41", "version": tag[1:]}
        nightly = {"sha": push(42)["head_sha"], "run_id": "42", "version": name}
        repo = "owner/PR3"
        apk = f"pr3-{tag[1:]}-aarch64.apk"
        assets = [{"name": apk, "state": "uploaded", "size": 12},
                  {"name": f"pr3-{tag[1:]}-x86_64.exe", "state": "starter"}]
        files = [dict(name=f"pr3-{name}-{suffix}", id=i, expired=False, size_in_bytes=123,
                      expires_at="2027-01-01T12:00:00Z")
                 for i, suffix in enumerate(delivery.PACKAGES.values(), 1)]
        files += [{"name": apk}, {"name": f"pr3-{name}-aarch64-unsigned.apk"},
                  {"name": f"pr3-{name}-aarch64-debug-key.apk"}, {"name": delivery.WEB}]

        def unpack(archive, destination):
            destination.mkdir(exist_ok=True)
            return stable if archive.parent.name == "stable" else nightly

        with tempfile.TemporaryDirectory() as directory, chdir(directory), \
                patch.dict(os.environ, TAG=tag, NIGHTLY="42", SOURCE=nightly["sha"]), \
                patch.object(delivery, "REPO", repo), patch.object(delivery.subprocess, "run"), \
                patch.object(delivery, "verify"), patch.object(delivery, "api") as api, \
                patch.object(delivery, "unpack", side_effect=unpack):
            api.side_effect = {f"commits/{tag}": stable, f"releases/tags/{tag}": {"assets": assets},
                               "actions/runs/42/artifacts?per_page=100": {"artifacts": files}}.__getitem__
            delivery.site()
            release = json.loads(Path("site/downloads.json").read_text())
            self.assertEqual(release, dict(channel="release", version=tag[1:], packages=[
                dict(platform="android", size=12, url=f"https://github.com/{repo}/releases/download/{tag}/{apk}")]))
            catalog = json.loads(Path("site/nightly/downloads.json").read_text())
            self.assertEqual((catalog["channel"], catalog["version"]), ("nightly", name))
            self.assertEqual(catalog["run_id"], "42")
            self.assertEqual([p["platform"] for p in catalog["packages"]],
                             ["android", "macos", "windows", "appimage", "deb", "ios-simulator"])
            for i, package in enumerate(catalog["packages"], 1):
                self.assertEqual(package["url"], f"https://github.com/{repo}/actions/runs/42/artifacts/{i}")
                self.assertEqual(package["expires"], files[i - 1]["expires_at"])
            files[0]["expired"] = True
            delivery.downloads(Path("."), name, files, "42")
            self.assertEqual(json.loads(Path("downloads.json").read_text())["packages"], catalog["packages"][1:])

    def test_changed_package_cannot_be_published(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory)
            (path / delivery.WEB).write_bytes(b"changed")
            (path / "SHA256SUMS").write_text("0" * 64 + "  " + delivery.WEB + "\n")
            with self.assertRaisesRegex(SystemExit, "checksum"):
                delivery.verify(path, [delivery.WEB])
