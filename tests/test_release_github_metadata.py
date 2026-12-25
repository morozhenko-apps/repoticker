"""Offline release notes and GitHub release reconciliation contracts."""
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from github_release import load_notes, reconcile, release_body

VERSION = "1.2.3"
REVISION = "a" * 40
NOTES = "Corrected desktop layout."
BASE = "https://download.morozhenko.com/dist/RepoTicker/"
BODY = (NOTES + "\n\n## Downloads\n\n"
        f"- [Linux DEB (amd64)]({BASE}linux/repoticker_1.2.3_amd64.deb) ([SHA-256]({BASE}linux/repoticker_1.2.3_amd64.deb.sha256))\n"
        f"- [Linux AppImage (x64)]({BASE}linux/RepoTicker-1.2.3-linux-x64.AppImage) ([SHA-256]({BASE}linux/RepoTicker-1.2.3-linux-x64.AppImage.sha256))\n"
        f"- [Linux TAR.GZ (x64)]({BASE}linux/RepoTicker-1.2.3-linux-x64.tar.gz) ([SHA-256]({BASE}linux/RepoTicker-1.2.3-linux-x64.tar.gz.sha256))\n"
        f"- [Linux RPM (x86_64)]({BASE}linux/repoticker-1.2.3-1.x86_64.rpm) ([SHA-256]({BASE}linux/repoticker-1.2.3-1.x86_64.rpm.sha256))\n"
        f"- [Windows installer (x64, unsigned)]({BASE}windows/RepoTicker-Setup-1.2.3-win-x64.exe) ([SHA-256]({BASE}windows/RepoTicker-Setup-1.2.3-win-x64.exe.sha256))\n\n"
        "Verify the SHA-256 checksum before installing. "
        "[Installation and updates](https://morozhenko.com/en/repoticker/).")


def release(**changes):
    return dict(tag_name="v1.2.3", name="RepoTicker v1.2.3", body=BODY,
                draft=False, prerelease=False, assets=[], published_at="2026-01-01T00:00:00Z",
                **{}) | changes


class GitHubReleaseContract(unittest.TestCase):
    def test_release_body_exact_versioned_downloads(self):
        self.assertEqual(release_body(VERSION, NOTES), BODY)
        self.assertNotIn("macos", BODY.lower())
        self.assertNotIn("latest.json", BODY)
        self.assertTrue(release_body(VERSION, "界" * 500).startswith("界" * 500 + "\n\n"))
        with self.assertRaises(ValueError):
            release_body("../other", NOTES)

    def test_prior_notes_only_release_conflicts_without_mutation(self):
        calls = []
        def request(method, endpoint, payload=None):
            calls.append(method)
            return release(body=NOTES)
        with self.assertRaises(ValueError):
            reconcile(VERSION, REVISION, NOTES, request)
        self.assertEqual(calls, ["GET"])

    def test_exact_notes_version_and_unicode_length(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "notes.json"
            path.write_text(json.dumps({"version": VERSION, "notes": "界" * 500}), encoding="utf-8")
            self.assertEqual(len(load_notes(path, VERSION)), 500)
            with self.assertRaises(ValueError):
                load_notes(path, "1.2.4")

    def test_notes_reject_wrong_shape_and_unusable_text(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "notes.json"
            for bad in ("", " x", "x ", "界" * 501, "a\x00b", 1, None):
                path.write_text(json.dumps({"version": VERSION, "notes": bad}), encoding="utf-8")
                with self.subTest(bad=bad), self.assertRaises(ValueError):
                    load_notes(path, VERSION)
            for raw in ('{"version":"1.2.3","notes":"a","notes":"b"}',
                        '{"version":"1.2.3","notes":"a","extra":true}'):
                path.write_text(raw)
                with self.assertRaises(ValueError):
                    load_notes(path, VERSION)
            path.unlink()
            with self.assertRaises(ValueError):
                load_notes(path, VERSION)

    def test_existing_exact_release_does_not_mutate(self):
        calls = []
        def request(method, endpoint, payload=None):
            calls.append((method, endpoint))
            return release()
        self.assertEqual(reconcile(VERSION, REVISION, NOTES, request), "existing")
        self.assertEqual(calls, [("GET", "/releases/tags/v1.2.3")])

    def test_absent_release_created_once_then_verified(self):
        calls = []
        def request(method, endpoint, payload=None):
            calls.append((method, endpoint, payload))
            return None if len(calls) == 1 else release()
        self.assertEqual(reconcile(VERSION, REVISION, NOTES, request), "created")
        self.assertEqual([x[0] for x in calls], ["GET", "POST", "GET"])
        self.assertEqual(calls[1][2], {"tag_name": "v1.2.3", "target_commitish": REVISION,
                         "name": "RepoTicker v1.2.3", "body": BODY, "draft": False,
                         "prerelease": False, "generate_release_notes": False})

    def test_conflicting_existing_release_never_mutated(self):
        for changes in ({"body": "Other"}, {"name": "Other"}, {"tag_name": "v1.2.4"},
                        {"draft": True}, {"prerelease": True}, {"assets": [{"name": "binary"}]},
                        {"published_at": None}):
            calls = []
            def request(method, endpoint, payload=None):
                calls.append(method)
                return release(**changes)
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                reconcile(VERSION, REVISION, NOTES, request)
            self.assertEqual(calls, ["GET"])

    def test_uncertain_create_is_reconciled_without_replay(self):
        calls = []
        def request(method, endpoint, payload=None):
            calls.append(method)
            if method == "POST":
                raise ValueError("Ambiguous response")
            return release() if len(calls) == 4 else None
        with patch("github_release.time.sleep") as sleep:
            self.assertEqual(reconcile(VERSION, REVISION, NOTES, request), "created")
        self.assertEqual(calls, ["GET", "POST", "GET", "GET"])
        sleep.assert_called_once_with(3)

    def test_missing_readback_is_bounded(self):
        calls = []
        def request(method, endpoint, payload=None):
            calls.append(method)
            return None
        with patch("github_release.time.sleep") as sleep:
            with self.assertRaisesRegex(ValueError, "readback not confirmed"):
                reconcile(VERSION, REVISION, NOTES, request)
        self.assertEqual(calls, ["GET", "POST"] + ["GET"] * 5)
        self.assertEqual(sleep.call_count, 4)

    def test_conflicting_readback_fails_immediately(self):
        replies = iter([None, release(), release(body="Different")])
        with patch("github_release.time.sleep") as sleep:
            with self.assertRaises(ValueError):
                reconcile(VERSION, REVISION, NOTES, lambda *args: next(replies))
        sleep.assert_not_called()

    def test_invalid_frozen_identity_cannot_call_provider(self):
        def forbidden(*args):
            self.fail("Provider should not be called")
        for version, revision in (("bad", REVISION), (VERSION, "bad")):
            with self.assertRaises(ValueError):
                reconcile(version, revision, NOTES, forbidden)


if __name__ == "__main__":
    unittest.main()
