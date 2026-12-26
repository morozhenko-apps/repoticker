#!/usr/bin/env python3
"""Validate version-bound user notes and reconcile a text-only GitHub release."""
import argparse
import json
import os
from pathlib import Path
import re
import time
import unicodedata
from urllib.error import HTTPError, URLError
from urllib.request import HTTPRedirectHandler, Request, build_opener

from release_assets import TYPES, canonical

VERSION = re.compile(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\Z")
COMMIT = re.compile(r"[0-9a-f]{40}\Z")
REPOSITORY = "morozhenko-apps/repoticker"
DOWNLOAD_BASE = "https://download.morozhenko.com/dist/RepoTicker/"


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError("Duplicate JSON key")
        result[key] = value
    return result


def load_notes(path, version):
    if not VERSION.fullmatch(version):
        raise ValueError("Invalid version")
    if path.is_symlink() or not path.is_file() or path.stat().st_size > 8192:
        raise ValueError("Missing or invalid release notes file")
    data = json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique_object)
    if not isinstance(data, dict) or set(data) != {"version", "notes"} or data["version"] != version:
        raise ValueError("Release notes do not match the candidate version")
    note = data["notes"]
    if not isinstance(note, str) or not 1 <= len(note) <= 500 or note.strip() != note:
        raise ValueError("Expected 1–500 Unicode characters without outer whitespace")
    if any(unicodedata.category(char) in {"Cc", "Cs"} and char != "\n" for char in note):
        raise ValueError("Invalid control characters in release notes")
    return note


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        raise ValueError("Unexpected GitHub API redirect")


class RequestUnavailable(ValueError):
    pass


def api(token, method, suffix, payload=None):
    if not token:
        raise ValueError("Missing GitHub release token")
    request = Request(
        "https://api.github.com/repos/" + REPOSITORY + suffix,
        data=None if payload is None else json.dumps(payload).encode("utf-8"),
        headers={"Authorization": "Bearer " + token,
                 "Accept": "application/vnd.github+json",
                 "X-GitHub-Api-Version": "2022-11-28",
                 "Content-Type": "application/json",
                 "User-Agent": "RepoTicker-release"},
        method=method,
    )
    try:
        with build_opener(NoRedirect()).open(request, timeout=30) as response:
            status = response.status
            raw = response.read(1024 * 1024 + 1)
    except HTTPError as error:
        if method == "GET" and error.code == 404:
            return None
        error_type = RequestUnavailable if error.code in (408, 429, 500, 502, 503, 504) else ValueError
        raise error_type(f"GitHub release request failed (HTTP {error.code})") from None
    except (URLError, TimeoutError, OSError):
        raise RequestUnavailable("GitHub release request failed; reconcile before retry") from None
    if status != (201 if method == "POST" else 200) or len(raw) > 1024 * 1024:
        raise ValueError("Unexpected GitHub release response")
    data = json.loads(raw.decode("utf-8"), object_pairs_hook=unique_object)
    if not isinstance(data, dict):
        raise ValueError("Invalid GitHub release response")
    return data


def release_body(version, notes):
    """Render fixed download links separately from bounded user notes."""
    if not VERSION.fullmatch(version):
        raise ValueError("Invalid version")
    links = []
    labels = {".deb": "Linux DEB (amd64)", ".AppImage": "Linux AppImage (x64)",
              ".tar.gz": "Linux TAR.GZ (x64)", ".rpm": "Linux RPM (x86_64)",
              ".exe": "Windows installer (x64, unsigned)"}
    for platform in ("linux", "windows"):
        for ext in TYPES[platform]:
            url = DOWNLOAD_BASE + platform + "/" + canonical(version, platform, ext)
            links.append(f"- [{labels[ext]}]({url}) ([SHA-256]({url}.sha256))")
    return notes + "\n\n## Downloads\n\n" + "\n".join(links) + (
        "\n\nVerify the SHA-256 checksum before installing. "
        "[Installation and updates](https://morozhenko.com/en/repoticker/)."
    )


def matches(data, tag, title, notes):
    if (not isinstance(data, dict) or data.get("tag_name") != tag or
            data.get("name") != title or data.get("body") != notes or
            data.get("draft") is not False or data.get("prerelease") is not False or
            data.get("assets") != [] or not isinstance(data.get("published_at"), str) or
            not data["published_at"]):
        raise ValueError("Conflicting or unverified GitHub Release metadata")


def reconcile(version, revision, notes, request):
    if not VERSION.fullmatch(version) or not COMMIT.fullmatch(revision):
        raise ValueError("Invalid frozen release identity")
    tag = "v" + version
    title = "RepoTicker " + tag
    notes = release_body(version, notes)
    endpoint = "/releases/tags/" + tag
    existing = request("GET", endpoint)
    if existing is not None:
        matches(existing, tag, title, notes)
        return "existing"
    # Never replay a mutation after an uncertain response.
    try:
        request("POST", "/releases", {
            "tag_name": tag, "target_commitish": revision, "name": title,
            "body": notes, "draft": False, "prerelease": False,
            "generate_release_notes": False,
        })
    except (ValueError, OSError):
        # Even a failed response may follow an accepted write.
        pass
    for attempt in range(5):
        try:
            observed = request("GET", endpoint)
        except RequestUnavailable:
            observed = None
        if observed is not None:
            matches(observed, tag, title, notes)
            return "created"
        if attempt < 4:
            time.sleep(3)
    raise ValueError("GitHub release creation readback not confirmed")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=("validate", "publish"))
    parser.add_argument("--version", required=True)
    parser.add_argument("--notes", type=Path, default=Path("release/notes.json"))
    parser.add_argument("--revision")
    args = parser.parse_args()
    try:
        notes = load_notes(args.notes, args.version)
        if args.command == "publish":
            if os.environ.get("GITHUB_REPOSITORY", "").lower() != REPOSITORY:
                raise ValueError("Unexpected release repository")
            if os.environ.get("GITHUB_REF_NAME") != "v" + args.version:
                raise ValueError("Unexpected release tag")
            token = os.environ.get("GH_TOKEN", "")
            if not args.revision or not token:
                raise ValueError("Missing release identity or authorization")
            reconcile(args.version, args.revision, notes,
                      lambda method, endpoint, payload=None: api(token, method, endpoint, payload))
    except (OSError, UnicodeError, ValueError, TypeError) as error:
        safe = {"GitHub release creation readback not confirmed",
                "Conflicting or unverified GitHub Release metadata",
                "GitHub release request failed; reconcile before retry"}
        detail = str(error) if str(error) in safe else "Invalid input or provider response"
        parser.exit(2, f"GitHub release metadata reconciliation failed: {detail}.\n")
    print("RepoTicker release metadata validated.")


if __name__ == "__main__":
    main()
