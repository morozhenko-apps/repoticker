"""Offline public-safe manifest and strict package transfer tests."""
import hashlib
import json
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from release_assets import TYPES, MIMES, canonical
from release_manifest import create, verify, platform_descriptor

VERSION = "1.2.3"
REVISION = "a" * 40
COMMON = (VERSION, REVISION, "100", "101", "102", "Corrected layout.")


class ReleaseManifestContract(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.path = self.root / "manifest.json"
        for platform in ("linux", "windows"):
            folder = self.root / platform
            folder.mkdir()
            entries = []
            for ext in TYPES[platform]:
                name = canonical(VERSION, platform, ext)
                raw = ("fixture " + name).encode()
                (folder / name).write_bytes(raw)
                sha = hashlib.sha256(raw).hexdigest()
                (folder / (name + ".sha256")).write_text(sha + "  " + name + "\n")
                entries.append({"path": f"{platform}/{name}", "sha256": sha,
                                "size": len(raw), "contentType": MIMES[ext]})
            (folder / "part.json").write_text(json.dumps(
                {"platform": platform, "version": VERSION, "files": entries}))

    def seal(self, state):
        self.path.write_text(json.dumps(state), encoding="utf-8")
        return hashlib.sha256(self.path.read_bytes()).hexdigest()

    def test_exact_frozen_manifest_validates_in_both_delivery_jobs(self):
        state = create(self.root, *COMMON)
        sha = self.seal(state)
        self.assertEqual(verify(self.path, sha, *COMMON, root=self.root), state)
        self.assertEqual(verify(self.path, sha, *COMMON), state)
        self.assertEqual(state["disabled_platforms"], ["macos"])
        self.assertEqual(state["destinations"]["distribution"]["metadata_delivery"], "pending")
        self.assertEqual(state["notes"], {"en": "Corrected layout."})

    def test_tampered_manifest_digest_fails(self):
        sha = self.seal(create(self.root, *COMMON))
        self.path.write_text("{}")
        with self.assertRaises(ValueError):
            verify(self.path, sha, *COMMON)

    def test_wrong_run_source_version_ids_or_notes_fail(self):
        sha = self.seal(create(self.root, *COMMON))
        for index, replacement in enumerate(("1.2.4", "b" * 40, "200", "103", "104", "Other")):
            args = list(COMMON)
            args[index] = replacement
            with self.subTest(index=index), self.assertRaises(ValueError):
                verify(self.path, sha, *args)

    def test_extra_fields_cannot_become_public_metadata(self):
        path = self.root / "linux/part.json"
        data = json.loads(path.read_text())
        data["unexpected"] = "fixture"
        path.write_text(json.dumps(data))
        with self.assertRaises(ValueError):
            create(self.root, *COMMON)

    def test_extra_files_cannot_enter_package_transport(self):
        (self.root / "windows/unexpected.txt").write_text("fixture")
        with self.assertRaises(ValueError):
            create(self.root, *COMMON)

    def test_changed_binary_or_checksum_refuses_delivery(self):
        state = create(self.root, *COMMON)
        sha = self.seal(state)
        (self.root / "windows" / canonical(VERSION, "windows", ".exe")).write_bytes(b"changed")
        with self.assertRaises(ValueError):
            verify(self.path, sha, *COMMON, root=self.root)

    def test_duplicate_transfer_identity_rejected(self):
        with self.assertRaises(ValueError):
            create(self.root, VERSION, REVISION, "100", "101", "101", COMMON[-1])

    def test_unknown_or_forged_manifest_fields_rejected(self):
        for field, value in (("notes", {"en": "Other"}), ("disabled_platforms", []),
                             ("unexpected", True), ("schema", True)):
            state = create(self.root, *COMMON)
            state[field] = value
            sha = self.seal(state)
            with self.subTest(field=field), self.assertRaises(ValueError):
                verify(self.path, sha, *COMMON)

    def test_symlink_or_unexpected_platform_rejected(self):
        with self.assertRaises(ValueError):
            platform_descriptor(self.root, "macos", VERSION, REVISION)
        target = self.root / "outside.json"
        target.write_text("{}")
        path = self.root / "linux/part.json"
        path.unlink()
        path.symlink_to(target)
        with self.assertRaises(ValueError):
            create(self.root, *COMMON)


if __name__ == "__main__":
    unittest.main()
