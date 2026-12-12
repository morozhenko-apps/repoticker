"""Verify the reviewed build-tool inputs and shared installation contract."""
import hashlib
import json
from pathlib import Path
import sys
import tempfile
import unittest
from urllib.parse import urlparse

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
import install_tauri_cli as cli


class BuildToolchainContract(unittest.TestCase):
    def test_patch_matches_reviewed_digest_and_only_changes_lock_entries(self):
        patch = cli.PATCH.read_bytes().replace(b"\r\n", b"\n")
        cli.verify_digest(patch, cli.PATCH_SHA256, "Patch")
        lines = patch.decode().splitlines()
        self.assertEqual(lines[:2], ["--- Cargo.lock", "+++ Cargo.lock"])
        changes = [line for line in lines[2:] if line.startswith(("+", "-"))]
        self.assertEqual(len(changes), 20)
        self.assertTrue(all(line[1:].startswith(("version = ", "checksum = "))
                            for line in changes))

    def test_real_patch_rejects_wrong_input_and_checks_output(self):
        old = b"old\n"
        new = b"new\n"
        patch = b"--- Cargo.lock\n+++ Cargo.lock\n@@ -1 +1 @@\n-old\n+new\n"
        digest = lambda value: hashlib.sha256(value).hexdigest()
        with tempfile.TemporaryDirectory() as directory:
            source = Path(directory)
            lock = source / "Cargo.lock"
            lock.write_bytes(old)
            with self.assertRaisesRegex(ValueError, "Original CLI lock"):
                cli.apply_lock_patch(source, patch, digest(new), digest(new))
            self.assertEqual(lock.read_bytes(), old)
            cli.apply_lock_patch(source, patch, digest(old), digest(new))
            self.assertEqual(lock.read_bytes(), new)
            lock.write_bytes(old)
            with self.assertRaisesRegex(ValueError, "Patched CLI lock"):
                cli.apply_lock_patch(source, patch, digest(old), digest(old))

    def test_both_desktop_workflows_use_same_installer(self):
        for name in ("desktop-acceptance-candidates.yml",
                     "desktop-release-candidates.yml"):
            body = (ROOT / ".github/workflows" / name).read_text()
            self.assertEqual(body.count("scripts/install_tauri_cli.py") -
                             body.count("- 'scripts/install_tauri_cli.py'"), 2)
            self.assertNotIn("cargo install tauri-cli", body)
        acceptance = (ROOT / ".github/workflows/desktop-acceptance-candidates.yml").read_text()
        self.assertIn("- 'scripts/tauri-cli-lock.patch'", acceptance)

    def test_relay_uses_locked_registry_packages(self):
        folder = ROOT / "apps/relay-cloudflare"
        manifest = json.loads((folder / "package.json").read_text())
        lock = json.loads((folder / "package-lock.json").read_text())
        packages = lock["packages"]
        self.assertEqual(manifest["devDependencies"], packages[""]["devDependencies"])
        self.assertEqual(manifest["devDependencies"]["wrangler"], "4.173.1")
        self.assertEqual(packages["node_modules/wrangler"]["version"], "4.173.1")
        self.assertEqual(packages["node_modules/miniflare"]["dependencies"]["ws"], "8.23.1")
        self.assertEqual(packages["node_modules/ws"]["version"], "8.23.1")
        for path, package in packages.items():
            if path:
                self.assertEqual(urlparse(package["resolved"]).scheme, "https")
                self.assertEqual(urlparse(package["resolved"]).netloc, "registry.npmjs.org")
                self.assertRegex(package["integrity"], r"^sha512-[A-Za-z0-9+/]+={0,2}$")
        workflow = (ROOT / ".github/workflows/relay-worker-dry-run.yml").read_text()
        self.assertIn("npm ci --include=dev", workflow)
        self.assertIn("./node_modules/.bin/wrangler deploy --dry-run", workflow)
        self.assertNotIn("npx ", workflow)

    def test_publication_installs_exact_reviewed_python_graph(self):
        requirements = (ROOT / "scripts/requirements-release.txt").read_text().splitlines()
        self.assertEqual(set(requirements), {
            "boto3==1.43.18", "botocore==1.43.127", "jmespath==1.1.0",
            "python-dateutil==2.9.0.post0", "s3transfer==0.18.0",
            "six==1.17.0", "urllib3==2.8.0",
        })
        workflow = (ROOT / ".github/workflows/desktop-release-candidates.yml").read_text()
        self.assertIn("install --no-cache-dir --no-deps", workflow)
        self.assertIn("-m pip check", workflow)
        preflight = (ROOT / ".github/workflows/preflight.yml").read_text()
        self.assertIn("install --no-cache-dir --no-deps -r scripts/requirements-release.txt", preflight)
        self.assertIn('"$RUNNER_TEMP/release-deps/bin/python" -m pip check', preflight)


if __name__ == "__main__":
    unittest.main()
