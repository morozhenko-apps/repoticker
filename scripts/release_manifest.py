#!/usr/bin/env python3
"""Public-safe, run-scoped release manifest; no remote side effects."""
import argparse
import hashlib
import json
from pathlib import Path
import re

from github_release import load_notes, unique_object
from release_assets import TYPES, MIMES, canonical, digest, SEMVER
from r2_release import platform_files

SHA = re.compile(r"[0-9a-f]{64}\Z")
REVISION = re.compile(r"[0-9a-f]{40}\Z")
ID = re.compile(r"[1-9][0-9]{0,19}\Z")
PLATFORMS = ("linux", "windows")


def read_json(path, limit=65536):
    if path.is_symlink() or not path.is_file() or path.stat().st_size > limit:
        raise ValueError("Invalid release metadata file")
    return json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique_object)


def platform_descriptor(root, platform, version, revision):
    if platform not in PLATFORMS or not SEMVER.fullmatch(version) or not REVISION.fullmatch(revision):
        raise ValueError("Invalid platform identity")
    actual = read_json(root / platform / "part.json")
    files = platform_files(root, platform, version, revision)
    expected = []
    for extension in TYPES[platform]:
        name = canonical(version, platform, extension)
        relative = f"{platform}/{name}"
        file = files[relative]
        expected.append({"path": relative, "sha256": digest(file),
                         "size": file.stat().st_size, "contentType": MIMES[extension]})
    descriptor = {"platform": platform, "version": version, "files": expected}
    if json.dumps(actual, sort_keys=True) != json.dumps(descriptor, sort_keys=True):
        raise ValueError("Unexpected package descriptor fields or values")
    return expected


def identity(version, revision, run_id, linux_id, windows_id, notes):
    if (not SEMVER.fullmatch(version) or not REVISION.fullmatch(revision)
            or not all(ID.fullmatch(v) for v in (run_id, linux_id, windows_id))
            or linux_id == windows_id):
        raise ValueError("Invalid release identity")
    return {"schema": 1, "product": "RepoTicker", "version": version,
            "tag": "v" + version, "source_revision": revision, "run_id": run_id,
            "enabled_platforms": ["linux", "windows"], "disabled_platforms": ["macos"],
            "destinations": {"distribution": {"artifact_delivery": "pending", "metadata_delivery": "pending",
                                             "baseline": None, "visibility": "unknown"},
                             "github_release": {"artifact_delivery": "not_applicable", "metadata_delivery": "pending",
                                                "baseline": None, "visibility": "unknown"}},
            "notes": {"en": notes},
            "platforms": {"linux": {"artifact_id": linux_id, "verified": True},
                          "windows": {"artifact_id": windows_id, "verified": True}}}


def create(root, version, revision, run_id, linux_id, windows_id, notes):
    result = identity(version, revision, run_id, linux_id, windows_id, notes)
    for platform in PLATFORMS:
        result["platforms"][platform]["files"] = platform_descriptor(root, platform, version, revision)
    return result


def verify(path, expected_sha, version, revision, run_id, linux_id, windows_id, notes, root=None):
    if not SHA.fullmatch(expected_sha):
        raise ValueError("Invalid manifest digest")
    if path.is_symlink() or not path.is_file() or path.stat().st_size > 65536:
        raise ValueError("Invalid manifest file")
    raw = path.read_bytes()
    if hashlib.sha256(raw).hexdigest() != expected_sha:
        raise ValueError("Manifest digest mismatch")
    state = json.loads(raw.decode("utf-8"), object_pairs_hook=unique_object)
    expected = identity(version, revision, run_id, linux_id, windows_id, notes)
    if root is not None:
        expected = create(root, version, revision, run_id, linux_id, windows_id, notes)
    else:
        for platform in PLATFORMS:
            records = state["platforms"][platform]["files"]
            if not isinstance(records, list) or len(records) != len(TYPES[platform]):
                raise ValueError("Invalid platform file list")
            for item, ext in zip(records, TYPES[platform]):
                if (not isinstance(item, dict) or set(item) != {"path", "sha256", "size", "contentType"}
                        or item["path"] != f"{platform}/{canonical(version, platform, ext)}"
                        or item["contentType"] != MIMES[ext]
                        or not isinstance(item["sha256"], str) or not SHA.fullmatch(item["sha256"])
                        or type(item["size"]) is not int or not 0 < item["size"] < 350 * 1024 * 1024):
                    raise ValueError("Invalid manifest file identity")
            expected["platforms"][platform]["files"] = records
    if json.dumps(expected, sort_keys=True) != json.dumps(state, sort_keys=True):
        raise ValueError("Manifest identity or tagged notes mismatch")
    return expected


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=("platform", "create", "verify", "metadata"))
    parser.add_argument("--root", type=Path)
    parser.add_argument("--platform", choices=PLATFORMS)
    parser.add_argument("--version", required=True)
    parser.add_argument("--revision", required=True)
    parser.add_argument("--run-id")
    parser.add_argument("--linux-id")
    parser.add_argument("--windows-id")
    parser.add_argument("--manifest", type=Path)
    parser.add_argument("--sha")
    parser.add_argument("--notes", type=Path, default=Path("release/notes.json"))
    args = parser.parse_args()
    try:
        if args.command == "platform":
            platform_descriptor(args.root, args.platform, args.version, args.revision)
        else:
            notes = load_notes(args.notes, args.version)
            common = (args.version, args.revision, args.run_id, args.linux_id, args.windows_id, notes)
            if args.command == "create":
                state = create(args.root, *common)
                with args.manifest.open("x", encoding="utf-8") as output:
                    json.dump(state, output, sort_keys=True, indent=2)
                    output.write("\n")
            else:
                if args.command == "verify" and args.root is None:
                    raise ValueError("Missing package root")
                verify(args.manifest, args.sha, *common,
                       root=args.root if args.command == "verify" else None)
    except (OSError, UnicodeError, ValueError, TypeError, KeyError, AttributeError):
        parser.exit(2, "Temporary release manifest or package allowlist validation failed.\n")
    print("Release manifest or package allowlist validated.")


if __name__ == "__main__":
    main()
