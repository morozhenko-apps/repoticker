#!/usr/bin/env python3
"""Validate and canonicalize platform bundles; no remote writes."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
import stat
import tempfile
from xml.etree import ElementTree

from linux_package_conformance import appstream_path, verify_appimage_metadata, verify_appstream

METADATA_PATH = appstream_path("RepoTicker")
METADATA_SOURCE = Path(__file__).resolve().parents[1] / "apps/desktop/src-tauri/metainfo/com.morozhenko.repoticker.metainfo.xml"

TYPES = {
    "linux": [".deb", ".AppImage", ".tar.gz", ".rpm"],
    "windows": [".exe"],
    "macos": [".dmg"],
}
BUNDLE_TYPES = {**TYPES, "linux": [".deb", ".AppImage"]}
MIMES = {
    ".deb": "application/vnd.debian.binary-package",
    ".AppImage": "application/octet-stream",
    ".tar.gz": "application/gzip",
    ".rpm": "application/x-rpm",
    ".exe": "application/octet-stream",
    ".dmg": "application/x-apple-diskimage",
}


def digest(path):
    h = hashlib.sha256()
    with path.open("rb") as f:
        for buf in iter(lambda: f.read(1024 * 1024), b""):
            h.update(buf)
    return h.hexdigest()


def canonical(version, platform, ext):
    if ext == ".deb":
        return f"repoticker_{version}_amd64.deb"
    if ext == ".AppImage":
        return f"RepoTicker-{version}-linux-x64.AppImage"
    if ext == ".tar.gz":
        return f"RepoTicker-{version}-linux-x64.tar.gz"
    if ext == ".rpm":
        return f"repoticker-{version}-1.x86_64.rpm"
    if ext == ".exe":
        return f"RepoTicker-Setup-{version}-win-x64.exe"
    if ext == ".dmg":
        return f"RepoTicker-{version}-macos-arm64.dmg"
    raise ValueError("Unexpected suffix")


SEMVER = re.compile(r"(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\Z")


def source_has_version(filename, version):
    # A substring match would silently relabel v11.0.0 as v1.0.0,
    # or v1.0.0.1 as v1.0.0. Require a whole numeric version token.
    return re.search(r"(?<![0-9.])" + re.escape(version) +
                     r"(?![0-9.])", filename) is not None


def collect(source, target, platform, version):
    if not SEMVER.fullmatch(version):
        raise ValueError("Invalid candidate release version")
    if target.exists() and any(target.iterdir()):
        raise ValueError("Refusing non-empty output directory")
    results = []
    metadata = None
    if platform == "linux":
        metadata = METADATA_SOURCE.read_bytes()
        verify_appstream(metadata, "RepoTicker")
        releases = ElementTree.fromstring(metadata).findall("releases/release")
        if not releases or releases[0].get("version") != version:
            raise ValueError("AppStream release version differs from candidate")
        subprocess.run(["appstreamcli", "validate", "--no-net", "--strict", "--pedantic", str(METADATA_SOURCE)], check=True)
    for ext in BUNDLE_TYPES[platform]:
        choices = [
            p for p in source.rglob("*") if p.is_file() and not p.is_symlink()
            and p.name.endswith(ext) and source_has_version(p.name, version)
            and "debug" not in p.parts
        ]
        if len(choices) != 1:
            raise ValueError(f"Expected one {platform} {ext} bundle, found {len(choices)}")
        file = choices[0]
        if not 0 < file.stat().st_size < 350 * 1024 * 1024:
            raise ValueError("Invalid artifact size")
        if ext == ".deb":
            for key, expected in [("Package", "repoticker"), ("Version", version),
                                  ("Architecture", "amd64")]:
                value = subprocess.check_output(["dpkg-deb", "-f", str(file), key], text=True).strip()
                if value != expected:
                    raise ValueError(f"Invalid Debian {key}: {value}")
            deps = subprocess.check_output(["dpkg-deb", "-f", str(file), "Depends"], text=True)
            # A package mentioned only within an alternative or as a
            # substring (e.g. git-man) does not require the Git executable.
            for dependency in ("libgtk-layer-shell0", "git"):
                pattern = rf"{re.escape(dependency)}(?:\s*\([^()]+\))?"
                if not any(re.fullmatch(pattern, item.strip()) for item in deps.split(",")):
                    raise ValueError(f"Mandatory Linux runtime dependency missing from .deb: {dependency}")
            # Package metadata alone does not prove the desktop launcher
            # or executable is canonical. Inspect only an untrusted archive
            # in a fresh temporary directory; never execute its contents.
            with tempfile.TemporaryDirectory(prefix="repoticker-deb-audit-") as folder:
                subprocess.run(["dpkg-deb", "--extract", str(file), folder],
                               check=True, capture_output=True)
                root = Path(folder)
                executable = root / "usr/bin/repoticker"
                launcher = root / "usr/share/applications/repoticker.desktop"
                if not executable.is_file() or not launcher.is_file():
                    raise ValueError("DEB is missing canonical executable or launcher")
                desktop = launcher.read_text(encoding="utf-8").splitlines()
                if "Name=RepoTicker" not in desktop:
                    raise ValueError("DEB desktop launcher lost RepoTicker branding")
                asset = root / METADATA_PATH
                if (not asset.is_file() or asset.is_symlink() or stat.S_IMODE(asset.stat().st_mode) != 0o644
                        or asset.read_bytes() != metadata):
                    raise ValueError("DEB metadata differs from reviewed source")
                commands = [line.removeprefix("Exec=").strip() for line in desktop
                            if line.startswith("Exec=")]
                if len(commands) != 1 or commands[0].split(" ", 1)[0] not in (
                        "repoticker", "/usr/bin/repoticker"):
                    raise ValueError("DEB desktop launcher points to wrong executable")
        if ext == ".AppImage":
            verify_appimage_metadata(file, "RepoTicker", metadata)
        target.mkdir(parents=True, exist_ok=True)
        dest = target / canonical(version, platform, ext)
        shutil.copyfile(file, dest)
        sha = digest(dest)
        (target / (dest.name + ".sha256")).write_text(sha + "  " + dest.name + "\n")
        results.append({"path": f"{platform}/{dest.name}", "sha256": sha,
                        "size": dest.stat().st_size, "contentType": MIMES[ext]})
    (target / "part.json").write_text(json.dumps(
        {"platform": platform, "version": version, "files": results}, indent=2, sort_keys=True
    ) + "\n")


def finalize_linux(target, version, project):
    """Derive both forward formats from the exact collected DEB, then seal all four."""
    from linux_archive import build as build_archive
    from linux_rpm import build as build_rpm
    if not SEMVER.fullmatch(version) or not target.is_dir() or target.is_symlink():
        raise ValueError("Invalid Linux release input")
    expected = {canonical(version, "linux", ext) for ext in BUNDLE_TYPES["linux"]}
    if {p.name for p in target.iterdir()} != expected | {name + ".sha256" for name in expected} | {"part.json"}:
        raise ValueError("Unexpected Linux collection inventory")
    def descriptor(ext):
        name = canonical(version, "linux", ext)
        path = target / name
        side = target / (name + ".sha256")
        if any(not p.is_file() or p.is_symlink() for p in (path, side)) or not 0 < path.stat().st_size < 350 * 1024 * 1024:
            raise ValueError("Invalid release package or sidecar")
        sha = digest(path)
        if side.read_bytes() != f"{sha}  {name}\n".encode("ascii"):
            raise ValueError("Release sidecar mismatch")
        return {"path": f"linux/{name}", "sha256": sha, "size": path.stat().st_size,
                "contentType": MIMES[ext]}
    part = target / "part.json"
    if not part.is_file() or part.is_symlink() or part.stat().st_size > 65536:
        raise ValueError("Invalid Linux collection descriptor")
    original = {"platform": "linux", "version": version,
                "files": [descriptor(ext) for ext in BUNDLE_TYPES["linux"]]}
    if json.loads(part.read_text()) != original:
        raise ValueError("Linux collection descriptor mismatch")
    deb = target / canonical(version, "linux", ".deb")
    # Builders validate exact DEB/TAR/RPM payloads and create immutable pairs.
    with tempfile.TemporaryDirectory(prefix=".forward-linux-", dir=target.parent) as temp:
        work = Path(temp)
        archive = build_archive(deb, version, work, project / "LICENSE")
        rpm = build_rpm(deb, archive, version, work, project)
        created = []
        try:
            for source, ext in ((archive, ".tar.gz"), (rpm, ".rpm")):
                if source.name != canonical(version, "linux", ext):
                    raise ValueError("Wrong derived release package name")
                for item in (source, source.with_name(source.name + ".sha256")):
                    dest = target / item.name
                    dest.hardlink_to(item)
                    created.append(dest)
            if [descriptor(ext) for ext in BUNDLE_TYPES["linux"]] != original["files"]:
                raise ValueError("Collected Linux packages changed during derivation")
            value = {**original, "files": [descriptor(ext) for ext in TYPES["linux"]]}
            staged = work / "part.json"
            staged.write_text(json.dumps(value, indent=2, sort_keys=True) + "\n")
            staged.replace(part)
        except BaseException:
            for path in created:
                path.unlink()
            raise


def merge(parts, output, version):
    found = {}
    catalog = {}
    for path in parts:
        obj = json.loads(path.read_text())
        platform = obj["platform"]
        if platform not in TYPES or platform in found or obj["version"] != version:
            raise ValueError("Wrong or duplicate platform/version")
        found[platform] = True
        if {v["path"] for v in obj["files"]} != {f"{platform}/{canonical(version, platform, ext)}" for ext in TYPES[platform]} or len(obj["files"]) != len(TYPES[platform]):
            raise ValueError("Incomplete platform artifacts")
        for item in obj["files"]:
            rel = Path(item["path"])
            if rel.is_absolute() or len(rel.parts) != 2 or rel.parts[0] != platform:
                raise ValueError("Untrusted artifact path")
            local = path.parent / rel.name
            if not local.is_file() or local.stat().st_size != item["size"] or digest(local) != item["sha256"]:
                raise ValueError(f"Artifact checksum mismatch: {rel}")
            catalog[str(rel)] = item
    # macOS remains optional until an Apple signing account exists.
    required = {"linux", "windows"}
    if not required.issubset(found):
        raise ValueError("Missing platforms")
    output.write_text(json.dumps({
        "schema": 1, "product": "RepoTicker", "version": version,
        "base": "https://download.morozhenko.com/dist/RepoTicker/",
        "files": catalog
    }, indent=2, sort_keys=True) + "\n")


def main():
    p = argparse.ArgumentParser(description=__doc__)
    sub = p.add_subparsers(dest="command", required=True)
    c = sub.add_parser("collect")
    c.add_argument("--source", type=Path, required=True)
    c.add_argument("--target", type=Path, required=True)
    c.add_argument("--platform", choices=TYPES, required=True)
    c.add_argument("--version", required=True)
    f = sub.add_parser("finalize-linux")
    f.add_argument("--target", type=Path, required=True)
    f.add_argument("--version", required=True)
    m = sub.add_parser("merge")
    m.add_argument("--part", type=Path, action="append", required=True)
    m.add_argument("--output", type=Path, required=True)
    m.add_argument("--version", required=True)
    a = p.parse_args()
    try:
        if a.command == "collect":
            collect(a.source, a.target, a.platform, a.version)
        elif a.command == "finalize-linux":
            finalize_linux(a.target, a.version, Path(__file__).resolve().parents[1])
        else:
            merge(a.part, a.output, a.version)
    except (ValueError, OSError, subprocess.CalledProcessError) as e:
        p.exit(1, f"{e}\n")


if __name__ == "__main__":
    main()
