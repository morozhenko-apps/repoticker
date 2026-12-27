import json
from pathlib import Path
import sys
import tempfile
import subprocess
import struct
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import release_assets as a
import release_version as rv


class NativeMetadataBundleTests(unittest.TestCase):
    def fixture(self, root, *, deb_meta=None, image_meta=None, version=None,
                depends="libgtk-layer-shell0, git", extra_control=""):
        version = version or rv.versions()
        source = root / "source"; source.mkdir()
        package = root / "package"; (package / "DEBIAN").mkdir(parents=True)
        (package / "DEBIAN/control").write_text(
            f"Package: repoticker\nVersion: {version}\nArchitecture: amd64\nMaintainer: Test <test@example.invalid>\nDescription: Synthetic fixture\nDepends: {depends}\n{extra_control}")
        files = {"usr/bin/repoticker": b"fixture", "usr/share/applications/repoticker.desktop":
                 b"[Desktop Entry]\nName=RepoTicker\nExec=repoticker\nIcon=repoticker\n"}
        if deb_meta is not None:
            files[a.METADATA_PATH] = deb_meta
        for name, data in files.items():
            target = package / name; target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(data); target.chmod(0o755 if name.startswith("usr/bin/") else 0o644)
        subprocess.run(["dpkg-deb", "--build", "--root-owner-group", str(package),
                        str(source / f"repoticker_{version}_amd64.deb")], check=True, capture_output=True)
        fs = root / "fs"; fs.mkdir()
        if image_meta is not None:
            target = fs / a.METADATA_PATH; target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(image_meta)
        else:
            (fs / "unrelated").write_bytes(b"not metainfo")
        squash = root / "fs.squash"
        subprocess.run(["mksquashfs", str(fs), str(squash), "-noappend", "-processors", "1", "-quiet", "-no-progress"],
                       check=True, capture_output=True)
        header = bytearray(64); header[:6] = b"\x7fELF\x02\x01"; header[8:11] = b"AI\x02"; header[18:20] = b"\x3e\x00"
        struct.pack_into("<Q", header, 40, 64); struct.pack_into("<HH", header, 58, 64, 1)
        (source / f"RepoTicker-{version}-linux-x64.AppImage").write_bytes(header + bytes(64) + squash.read_bytes())
        return source

    def test_given_exact_native_metadata_when_collecting_then_both_bundle_bytes_admitted(self):
        metadata = a.METADATA_SOURCE.read_bytes()
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            source = self.fixture(root, deb_meta=metadata, image_meta=metadata)
            a.collect(source, root / "out", "linux", rv.versions())
            for ext in (".deb", ".AppImage"):
                name = a.canonical(rv.versions(), "linux", ext)
                self.assertEqual((root / "out" / name).read_bytes(), (source / name).read_bytes())

    def test_given_missing_or_changed_metadata_when_collecting_then_refuse(self):
        metadata = a.METADATA_SOURCE.read_bytes()
        changed = metadata.replace(b"RepoTicker keeps", b"RepoTicker shows")
        for deb_meta, image_meta in ((None, metadata), (changed, metadata), (metadata, None), (metadata, changed)):
            with self.subTest(deb=deb_meta, image=image_meta), tempfile.TemporaryDirectory() as temp:
                root = Path(temp)
                source = self.fixture(root, deb_meta=deb_meta, image_meta=image_meta)
                with self.assertRaises(ValueError):
                    a.collect(source, root / "out", "linux", rv.versions())
                self.assertFalse((root / "out/part.json").exists())

    def test_given_git_not_mandatory_when_collecting_then_refuse(self):
        metadata = a.METADATA_SOURCE.read_bytes()
        for depends, extra in (
            ("libgtk-layer-shell0", ""),
            ("libgtk-layer-shell0, git-man, git-lfs", ""),
            ("libgtk-layer-shell0, git | git-lite", ""),
            ("libgtk-layer-shell0, git-lite | git", ""),
            ("libgtk-layer-shell0", "Recommends: git\n"),
            ("libgtk-layer-shell0", "Provides: git\n"),
            ("git", ""),
        ):
            with self.subTest(depends=depends, extra=extra), tempfile.TemporaryDirectory() as temp:
                root = Path(temp)
                source = self.fixture(root, deb_meta=metadata, image_meta=metadata,
                                      depends=depends, extra_control=extra)
                with self.assertRaisesRegex(ValueError, "Mandatory Linux runtime dependency missing"):
                    a.collect(source, root / "out", "linux", rv.versions())
                self.assertFalse((root / "out/part.json").exists())

    def test_given_versioned_mandatory_git_when_collecting_then_admit(self):
        metadata = a.METADATA_SOURCE.read_bytes()
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            source = self.fixture(root, deb_meta=metadata, image_meta=metadata,
                                  depends="libgtk-layer-shell0 (>= 0.6), git (>= 2.19)")
            a.collect(source, root / "out", "linux", rv.versions())
            self.assertTrue((root / "out/part.json").is_file())

    def test_given_release_version_drift_when_collecting_then_refuse_before_bundle(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            with self.assertRaisesRegex(ValueError, "AppStream release version"):
                a.collect(root, root / "out", "linux", "0.0.0")
            self.assertFalse((root / "out").exists())


class ReleaseAssetsTest(unittest.TestCase):
    def test_artifact_names(self):
        self.assertEqual(a.canonical("1.2.3", "linux", ".deb"), "repoticker_1.2.3_amd64.deb")
        self.assertEqual(a.canonical("1.2.3", "windows", ".exe"), "RepoTicker-Setup-1.2.3-win-x64.exe")

    def test_windows_collection_requires_whole_semver_source_token(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            sources = root / "sources"
            sources.mkdir()
            for wrong in (
                "RepoTicker_11.0.0_x64-setup.exe",
                "RepoTicker_1.0.0.1_x64-setup.exe",
                "RepoTicker_01.0.0_x64-setup.exe",
            ):
                with self.subTest(source=wrong):
                    p = sources / wrong
                    p.write_bytes(b"unrelated Windows build")
                    with self.assertRaisesRegex(ValueError, "Expected one windows"):
                        a.collect(sources, root / "out", "windows", "1.0.0")
                    p.unlink()
            expected = sources / "RepoTicker_1.0.0_x64-setup.exe"
            expected.write_bytes(b"exact accepted Windows 1.0.0 installer")
            a.collect(sources, root / "accepted", "windows", "1.0.0")
            output = root / "accepted" / a.canonical("1.0.0", "windows", ".exe")
            self.assertEqual(output.read_bytes(), expected.read_bytes())
            self.assertEqual(
                (output.parent / (output.name + ".sha256")).read_text().strip(),
                a.digest(output) + "  " + output.name,
            )
            self.assertEqual(
                json.loads((root / "accepted" / "part.json").read_text())["version"],
                "1.0.0",
            )

    def test_windows_collection_rejects_ambiguous_exact_source_versions(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            sources = root / "sources"
            sources.mkdir()
            (sources / "RepoTicker_1.0.0_x64-setup.exe").write_bytes(b"a")
            (sources / "RepoTicker-1.0.0-win-x64.exe").write_bytes(b"b")
            with self.assertRaisesRegex(ValueError, "found 2"):
                a.collect(sources, root / "out", "windows", "1.0.0")
            self.assertFalse((root / "out").exists())

    def test_candidate_collection_rejects_noncanonical_requested_versions(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            for invalid in ("", "v1.0.0", "01.0.0", "1.0.0.1", "1.0.0-rc1"):
                with self.subTest(version=invalid):
                    with self.assertRaisesRegex(ValueError, "Invalid candidate release version"):
                        a.collect(root, root / "out", "windows", invalid)
            self.assertFalse((root / "out").exists())

    def test_forward_release_refuses_unsealed_or_tampered_initial_collection(self):
        for variant in ("missing", "extra", "changed", "wrong-descriptor"):
            with self.subTest(variant=variant), tempfile.TemporaryDirectory() as temp:
                root = Path(temp); output = root / "out"; output.mkdir()
                entries = []
                for ext in a.BUNDLE_TYPES["linux"]:
                    name = a.canonical("1.2.3", "linux", ext)
                    path = output / name; path.write_bytes(b"fixture")
                    sha = a.digest(path)
                    path.with_name(name + ".sha256").write_text(f"{sha}  {name}\n")
                    entries.append({"path": f"linux/{name}", "sha256": sha, "size": path.stat().st_size,
                                    "contentType": a.MIMES[ext]})
                part = {"platform": "linux", "version": "1.2.3", "files": entries}
                deb = output / a.canonical("1.2.3", "linux", ".deb")
                if variant == "missing": deb.unlink()
                elif variant == "extra": (output / "unexpected").touch()
                elif variant == "changed": deb.write_bytes(b"changed")
                else: part["files"][0]["size"] += 1
                (output / "part.json").write_text(json.dumps(part))
                with self.assertRaises(ValueError):
                    a.finalize_linux(output, "1.2.3", root)
                self.assertFalse(any(output.glob("*.rpm")))
                self.assertFalse(any(output.glob("*.tar.gz")))

    def test_merge_validates_all_platforms_and_bytes(self):
        with tempfile.TemporaryDirectory() as dir:
            root = Path(dir)
            parts = []
            for platform, types in a.TYPES.items():
                folder = root / platform
                folder.mkdir()
                files = []
                for ext in types:
                    name = a.canonical("0.1.0", platform, ext)
                    out = folder / name
                    out.write_bytes(("binary:" + name).encode())
                    files.append({"path": f"{platform}/{name}", "sha256": a.digest(out),
                                  "size": out.stat().st_size, "contentType": a.MIMES[ext]})
                part = folder / "part.json"
                part.write_text(json.dumps({"platform": platform, "version": "0.1.0", "files": files}))
                parts.append(part)
            result = root / "latest.json"
            a.merge(parts, result, "0.1.0")
            self.assertEqual(json.loads(result.read_text())["product"], "RepoTicker")
            # Linux/Windows form a complete release while macOS is stubbed.
            a.merge(parts[:2], result, "0.1.0")
            with self.assertRaisesRegex(ValueError, "Missing platforms"):
                a.merge(parts[:1], result, "0.1.0")
            (root / "linux" / a.canonical("0.1.0", "linux", ".deb")).write_bytes(b"wrong")
            with self.assertRaisesRegex(ValueError, "checksum"):
                a.merge(parts, result, "0.1.0")


if __name__ == "__main__":
    unittest.main()
