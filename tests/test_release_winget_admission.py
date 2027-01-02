import importlib.util
import json
from pathlib import Path
import tempfile
import sys
import unittest
import urllib.error
from unittest.mock import Mock, patch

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

    def test_annotated_release_tag_resolves_exact_commit(self):
        tag_sha = "d" * 40
        self.tag["object"] = {"type": "tag", "sha": tag_sha}
        original_api = self.api
        requests = []
        def read_api(path, **kwargs):
            requests.append(path)
            if path == f"repos/{self.repo}/git/tags/{tag_sha}":
                return {"sha": tag_sha, "tag": "v1.2.3",
                        "object": {"type": "commit", "sha": self.commit}}
            return original_api(path, **kwargs)
        self.api = read_api
        self.assertEqual(self.admit()["commit"], self.commit)
        self.assertEqual(requests.count(f"repos/{self.repo}/git/tags/{tag_sha}"), 1)

    def test_invalid_annotated_release_tag_rejected(self):
        tag_sha = "d" * 40
        self.tag["object"] = {"type": "tag", "sha": tag_sha}
        original_api = self.api
        valid = {"sha": tag_sha, "tag": "v1.2.3",
                 "object": {"type": "commit", "sha": self.commit}}
        for field, value in (("sha", "e" * 40), ("tag", "v1.2.4"),
                             ("object", {"type": "tag", "sha": self.commit}),
                             ("object", {"type": "commit", "sha": "e" * 40}),
                             ("object", None)):
            with self.subTest(field=field, value=value):
                def read_api(path, **kwargs):
                    if path == f"repos/{self.repo}/git/tags/{tag_sha}":
                        return {**valid, field: value}
                    return original_api(path, **kwargs)
                self.api = read_api
                with self.assertRaises(module.Rejected):
                    self.admit()

    def test_malformed_annotated_tag_ref_rejected_without_fetch(self):
        self.tag["object"] = {"type": "tag", "sha": "../bad"}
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
                    common + "Publisher: morozhenko\nPackageName: RepoTicker\nMoniker: repoticker\n"
                    + "PrivacyUrl: https://morozhenko.com/repoticker/privacy-policy\n")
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


    def privacy_manifests(self, root, package="morozhenko.RepoTicker", *, policy=None, default=True):
        product = package.split(".")[1]
        state = {"package": package, "version": "1.2.3", "previous": "1.2.2",
                 "url": f"https://download.morozhenko.com/dist/{product}/windows/{product}-Setup-1.2.3-win-x64.exe",
                 "sha256": "B" * 64}
        for path, version in ((root / "baseline", state["previous"]), (root / "candidate", state["version"])):
            path.mkdir()
            common = f"PackageIdentifier: {package}\nPackageVersion: {version}\n"
            (path / (package + ".yaml")).write_text(common)
            (path / (package + ".installer.yaml")).write_text(common + "InstallerType: nullsoft\nScope: user\nArchitecture: x64\n"
                + f"InstallerUrl: {state['url'].replace('1.2.3',version)}\nInstallerSha256: {'B' * 64}\n")
            value = module.privacy_url(package) if policy is None else policy
            (path / (package + ".locale.en-US.yaml")).write_text(common + "Publisher: Synthetic\nPackageName: Example\nMoniker: synthetic\n"
                + (f"PrivacyUrl: {value}\n" if default else ""))
        return state

    def test_given_four_product_ids_when_manifests_checked_then_exact_stable_policy_required(self):
        for product in ("RepoTicker", "CFVigil", "ArcVault", "Picturix"):
            package = "morozhenko." + product
            with self.subTest(product=product), tempfile.TemporaryDirectory() as temp:
                root = Path(temp)
                state = self.privacy_manifests(root, package)
                expected = f"https://morozhenko.com/{product.lower()}/privacy-policy"
                self.assertEqual(module.privacy_url(package), expected)
                state["baseline_fingerprint"] = module.check_manifests(root / "baseline", state, "nullsoft", "user", baseline=True)
                self.assertEqual(len(module.compare_candidate(root / "candidate", root / "baseline", state, "nullsoft", "user")), 64)
                for invalid in ("", "http://morozhenko.com/" + product.lower() + "/privacy-policy",
                    expected + "/", expected + "?source=winget", "https://example.invalid/privacy-policy",
                    "https://morozhenko.com/other/privacy-policy", "https://morozhenko.com/en/" + product.lower() + "/privacy-policy"):
                    locale = root / "candidate" / (package + ".locale.en-US.yaml")
                    original = locale.read_text()
                    locale.write_text(original.replace(expected, invalid))
                    with self.assertRaises(module.Rejected, msg=invalid):
                        module.compare_candidate(root / "candidate", root / "baseline", state, "nullsoft", "user")
                    locale.write_text(original)
                locale.write_text(original + f"PrivacyUrl: {expected}\n")
                with self.assertRaises(module.Rejected):
                    module.compare_candidate(root / "candidate", root / "baseline", state, "nullsoft", "user")
                locale.write_text(original.replace(f"PrivacyUrl: {expected}\n", ""))
                with self.assertRaises(module.Rejected):
                    module.compare_candidate(root / "candidate", root / "baseline", state, "nullsoft", "user")

    def test_given_missing_or_wrong_catalog_policy_when_admitted_then_fail_closed(self):
        for policy, default in ((None, False), ("https://example.invalid/privacy", True)):
            with self.subTest(policy=policy, default=default), tempfile.TemporaryDirectory() as temp:
                root = Path(temp)
                state = self.privacy_manifests(root, policy=policy, default=default)
                with self.assertRaises(module.Rejected):
                    module.check_manifests(root / "baseline", state, "nullsoft", "user", baseline=True)
        for bad in (None, "other.Tool", "morozhenko../etc", "morozhenko.RepoTicker/evil", "morozhenko."):
            with self.subTest(bad=bad), self.assertRaises(module.Rejected):
                module.privacy_url(bad)

    def test_given_optional_localized_policy_when_generated_then_preserve_presence_and_value(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            state = self.privacy_manifests(root)
            package = state["package"]
            expected = module.privacy_url(package)
            for path, version in ((root / "baseline", state["previous"]), (root / "candidate", state["version"])):
                (path / (package + ".locale.de-DE.yaml")).write_text(f"PackageIdentifier: {package}\nPackageVersion: {version}\nPrivacyUrl: {expected}\n")
            state["baseline_fingerprint"] = module.check_manifests(root / "baseline", state, "nullsoft", "user", baseline=True)
            self.assertEqual(len(module.compare_candidate(root / "candidate", root / "baseline", state, "nullsoft", "user")), 64)
            localized = root / "candidate" / (package + ".locale.de-DE.yaml")
            original = localized.read_text()
            localized.write_text(original.replace(f"PrivacyUrl: {expected}\n", ""))
            with self.assertRaisesRegex(module.Rejected, "privacy-url-changed"):
                module.compare_candidate(root / "candidate", root / "baseline", state, "nullsoft", "user")

    def test_given_policy_availability_probe_when_response_invalid_then_reject_without_retry(self):
        expected = module.privacy_url(self.package)
        cases = [(200, expected, "text/html; charset=utf-8", "identity", b"<html>policy</html>", True),
                 (200, expected, "text/html", "identity", b"", False),
                 (200, expected, "text/html", "identity", b"x" * (256 * 1024 + 1), False),
                 (200, expected, "application/json", "identity", b"{}", False),
                 (200, expected, "text/html", "gzip", b"compressed", False),
                 (302, expected, "text/html", "identity", b"redirect", False),
                 (200, "https://example.invalid", "text/html", "identity", b"wrong", False),
                 (403, expected, "text/html", "identity", b"denied", False),
                 (404, expected, "text/html", "identity", b"missing", False),
                 (429, expected, "text/html", "identity", b"rate limited", False),
                 (503, expected, "text/html", "identity", b"unavailable", False)]
        for status, url, ctype, encoding, data, ok in cases:
            with self.subTest(status=status, url=url, ctype=ctype, encoding=encoding, size=len(data)):
                opener = Mock(); response = Mock(); response.status = status; response.geturl.return_value = url
                response.headers = {"Content-Type": ctype, "Content-Encoding": encoding}; response.read.return_value = data
                manager = Mock(); manager.__enter__ = Mock(return_value=response); manager.__exit__ = Mock(return_value=False)
                opener.open.return_value = manager
                if ok:
                    module.verify_privacy_page(self.package, opener=opener)
                    response.read.assert_called_once_with(256 * 1024 + 1)
                else:
                    with self.assertRaises(module.Rejected):
                        module.verify_privacy_page(self.package, opener=opener)
                opener.open.assert_called_once(); req = opener.open.call_args.args[0]
                self.assertEqual(req.full_url, expected)
                self.assertFalse(req.has_header("Authorization"))
                self.assertEqual(opener.open.call_args.kwargs, {"timeout": 30})
        for err in (TimeoutError(), urllib.error.URLError("synthetic DNS failure"), OSError("synthetic offline")):
            opener = Mock(); opener.open.side_effect = err
            with self.assertRaisesRegex(module.Rejected, "privacy-http"):
                module.verify_privacy_page(self.package, opener=opener)
            opener.open.assert_called_once()


if __name__ == "__main__":
    unittest.main()
