import importlib.util
import json
from pathlib import Path
import tempfile
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
spec = importlib.util.spec_from_file_location("winget_admission", Path(__file__).resolve().parents[1] / "scripts" / "winget_admission.py")
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)


class AdmissionTests(unittest.TestCase):
    def setUp(self):
        self.repo = "morozhenko-apps/repoticker"
        self.package = "morozhenko.RepoTicker"
        self.workflow = ".github/workflows/desktop-release-candidates.yml"
        self.commit = "a" * 40
        self.url = "https://download.morozhenko.com/dist/RepoTicker/windows/RepoTicker-Setup-1.2.3-win-x64.exe"
        self.run = {"id": 123, "status": "completed", "conclusion": "success", "event": "push",
                    "head_repository": {"full_name": self.repo}, "path": self.workflow, "head_sha": self.commit}
        self.tag = {"ref": "refs/tags/v1.2.3", "object": {"type": "commit", "sha": self.commit}}
        self.pointer = {"schema": 1, "product": "RepoTicker", "version": "1.2.3", "tag": "v1.2.3",
                        "commit": self.commit, "files": {"windows": {"installer": {
                            "url": self.url, "sha256": "b" * 64, "size": 12}}}}

    def api(self, path, **kwargs):
        if "/actions/runs/" in path:
            return self.run
        if "/git/ref/tags/" in path:
            return self.tag
        raise AssertionError(path)

    def public(self, url, limit):
        if url.endswith("/latest.json"):
            return json.dumps(self.pointer).encode()
        if url == self.url + ".sha256":
            return ("b" * 64 + "  RepoTicker-Setup-1.2.3-win-x64.exe\n").encode()
        raise AssertionError(url)

    def admit(self, style="hashed"):
        return module.release_state(self.package, self.repo, self.workflow, "123", style, self.api, self.public)

    def test_exact_published_release(self):
        result = self.admit()
        self.assertEqual(result["url"], self.url)
        self.assertEqual(result["sha256"], "B" * 64)

    def test_v2_exact_installer_requires_correct_product_and_format(self):
        from test_release_public_manifest import fixture
        for product, style, format_ in (("RepoTicker","hashed","nsis"), ("CFVigil","hashed","nsis"),
                                        ("ArcVault","versioned","inno"), ("Picturix","alias","inno")):
            with self.subTest(product=product):
                self.package = "morozhenko." + product
                self.repo = "morozhenko-apps/" + product.lower()
                self.run["head_repository"]["full_name"] = self.repo
                self.pointer = fixture(product)
                self.pointer["commit"] = self.commit
                windows = next(x for x in self.pointer["files"] if x["platform"] == "windows")
                self.url = windows["url"]
                state = self.admit(style)
                self.assertEqual(state["url"], self.url)
                self.assertEqual(state["sha256"], windows["sha256"].upper())
                self.assertEqual(state["size"], windows["size"])
                windows["format"] = "nsis" if format_ == "inno" else "inno"
                with self.assertRaises(module.Rejected):
                    self.admit(style)

    def test_reusable_checkout_includes_pinned_validator(self):
        text = (Path(__file__).resolve().parents[1] / ".github/workflows/winget-update-reusable.yml").read_text()
        self.assertEqual(text.count("scripts/public_release_manifest.py"), 2)
        self.assertEqual(text.count("ref: ${{ inputs.implementation_ref }}"), 2)

    def test_failed_release_rejected(self):
        self.run["conclusion"] = "failure"
        with self.assertRaises(module.Rejected):
            self.admit()

    def test_nonrelease_event_rejected(self):
        self.run["event"] = "pull_request"
        with self.assertRaises(module.Rejected):
            self.admit()

    def test_mismatched_release_commit_rejected(self):
        self.pointer["commit"] = "c" * 40
        with self.assertRaises(module.Rejected):
            self.admit()

    def test_moved_tag_rejected(self):
        self.tag["object"]["sha"] = "c" * 40
        with self.assertRaises(module.Rejected):
            self.admit()

    def test_mutable_installer_rejected(self):
        self.pointer["files"]["windows"]["installer"]["url"] = self.url.replace("1.2.3", "latest")
        with self.assertRaises(module.Rejected):
            self.admit()

    def test_sidecar_for_alias_pointer(self):
        self.pointer["schema_version"] = 1
        self.pointer["files"]["windows"] = {"desktop": self.url.replace("1.2.3", "latest")}
        self.assertEqual(self.admit("alias")["sha256"], "B" * 64)

    def test_catalog_pending_no_writes(self):
        state = self.admit()
        def missing(path, **kwargs):
            if "/git/ref/" in path:
                return {"object": {"sha": "c" * 40}}
            return None
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "baseline"
            self.assertEqual(module.catalog_baseline(state, path, "nullsoft", "user", missing),
                             "initial-submission-pending")
            self.assertFalse(path.exists())

    def test_version_order_numeric(self):
        self.assertGreater(module.version_key("1.10.0"), module.version_key("1.9.9"))
        with self.assertRaises(module.Rejected):
            module.version_key("1.2.3-beta")

    def test_duplicate_identity_rejected(self):
        with self.assertRaises(module.Rejected):
            module.scalar("InstallerUrl: one\nInstallerUrl: two\n", "InstallerUrl")
        with self.assertRaises(module.Rejected):
            module.decode_json(b'{"version":"1","version":"2"}')

    def test_repeated_identical_product_code_and_conflicting_codes(self):
        same = "ProductCode: '{TEST}_is1'\n  ProductCode: '{TEST}_is1'\n"
        self.assertEqual(module.scalar(same, "ProductCode", allow_identical=True), "{TEST}_is1")
        with self.assertRaises(module.Rejected):
            module.scalar(same.replace("  ProductCode: '{TEST}_is1'", "  ProductCode: '{OTHER}_is1'"),
                          "ProductCode", allow_identical=True)

    def test_manifest_digest_and_identity(self):
        state = self.admit()
        state["previous"] = "1.2.2"
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            baseline = root / "baseline"
            candidate = root / "candidate"
            for path, version in ((baseline, state["previous"]), (candidate, state["version"])):
                path.mkdir()
                common = f"PackageIdentifier: {self.package}\nPackageVersion: {version}\n"
                (path / (self.package + ".yaml")).write_text(common)
                (path / (self.package + ".locale.en-US.yaml")).write_text(
                    common + "Publisher: morozhenko\nPackageName: RepoTicker\nMoniker: repoticker\n")
                (path / (self.package + ".installer.yaml")).write_text(common
                    + "InstallerType: nullsoft\nScope: user\nInstallers:\n- Architecture: x64\n"
                    + f"  InstallerUrl: {self.url.replace('1.2.3', version)}\n"
                    + "  InstallerSha256: " + "B" * 64 + "\n")
            state["baseline_fingerprint"] = module.check_manifests(baseline, state, "nullsoft", "user", baseline=True)
            fingerprint = module.compare_candidate(candidate, baseline, state, "nullsoft", "user")
            self.assertEqual(len(fingerprint), 64)
            installer = candidate / (self.package + ".installer.yaml")
            installer.write_text(installer.read_text().replace("B" * 64, "C" * 64))
            with self.assertRaises(module.Rejected):
                module.compare_candidate(candidate, baseline, state, "nullsoft", "user")


if __name__ == "__main__":
    unittest.main()
