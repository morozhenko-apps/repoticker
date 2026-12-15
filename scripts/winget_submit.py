#!/usr/bin/env python3
"""Submit exact tested manifests from a deterministic fork branch, without force pushes."""
import argparse
import base64
import json
import os
from pathlib import Path
import re
import subprocess
import sys
from urllib.parse import urlencode

from winget_admission import (
    COMMIT, PACKAGE, UPSTREAM, Rejected, api, catalog_path,
    compare_candidate, decode_json, pending_pr, require, version_key,
)


def post(endpoint, payload):
    result = subprocess.run(
        ["gh", "api", "--method", "POST", endpoint, "--input", "-"],
        input=json.dumps(payload).encode(), capture_output=True, timeout=120, check=False,
    )
    if result.returncode:
        raise Rejected("github-write-unconfirmed")
    return decode_json(result.stdout)


def branch_name(package, version):
    require(PACKAGE.fullmatch(package), "submission-package")
    version_key(version)
    return f"winget-update/{package}/{version}"


def expected_files(state, directory):
    path = f"{catalog_path(state['package'])}/{state['version']}/"
    return {path + file.name: file.read_bytes() for file in sorted(directory.iterdir())}


def verify_changes(rows, expected):
    require(isinstance(rows, list) and len(rows) == len(expected), "submission-file-count")
    require({row.get("filename") for row in rows} == set(expected)
            and all(row.get("status") == "added" for row in rows), "submission-file-scope")


def verify_bytes(fork, sha, expected, read=api):
    require(COMMIT.fullmatch(sha), "submission-commit")
    for path, data in expected.items():
        row = read(f"repos/{fork}/contents/{path}?ref={sha}")
        require(row.get("encoding") == "base64" and
                base64.b64decode(row["content"].replace("\n", ""), validate=True) == data,
                "submission-file-bytes")


def find_pr(owner, branch, expected, read=api):
    query = urlencode({"state": "all", "head": f"{owner}:{branch}", "base": "master", "per_page": 100})
    rows = read(f"repos/{UPSTREAM}/pulls?{query}")
    require(isinstance(rows, list) and len(rows) <= 1, "submission-pr-ambiguity")
    if not rows:
        return None
    pr = rows[0]
    number = pr.get("number")
    require(type(number) is int and number > 0, "submission-pr-number")
    pr = read(f"repos/{UPSTREAM}/pulls/{number}")
    fork = f"{owner}/winget-pkgs"
    require(pr.get("head", {}).get("ref") == branch
            and pr["head"].get("repo", {}).get("full_name", "").lower() == fork.lower()
            and pr.get("base", {}).get("ref") == "master"
            and pr["base"].get("repo", {}).get("full_name", "").lower() == UPSTREAM,
            "submission-pr-identity")
    require(pr.get("state") == "open" or pr.get("merged") is True, "submission-pr-closed")
    verify_changes(read(f"repos/{UPSTREAM}/pulls/{number}/files?per_page=100"), expected)
    verify_bytes(fork, pr["head"]["sha"], expected, read)
    return number


def verify_branch(fork, sha, upstream, expected, read=api):
    commit = read(f"repos/{fork}/git/commits/{sha}")
    require(commit.get("sha") == sha and len(commit.get("parents", [])) == 1, "submission-branch-history")
    parent = commit["parents"][0]["sha"]
    require(COMMIT.fullmatch(parent), "submission-parent")
    comparison = read(f"repos/{UPSTREAM}/compare/{parent}...{upstream}")
    require(comparison.get("status") in {"ahead", "identical"}, "submission-parent-not-upstream")
    changes = read(f"repos/{fork}/compare/{parent}...{sha}")
    require(changes.get("total_commits") == 1, "submission-branch-commits")
    verify_changes(changes.get("files"), expected)
    verify_bytes(fork, sha, expected, read)


def submit(owner, state, expected, read=api, write=post):
    require(re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9-]{0,38}", owner), "submission-owner")
    require(read("user").get("login", "").lower() == owner.lower(), "submission-token-owner")
    fork = f"{owner}/winget-pkgs"
    metadata = read(f"repos/{fork}")
    require(metadata.get("fork") is True and metadata.get("parent", {}).get("full_name", "").lower() == UPSTREAM
            and metadata.get("default_branch") == "master", "submission-fork")
    branch = branch_name(state["package"], state["version"])
    existing = find_pr(owner, branch, expected, read)
    if existing is not None:
        return existing
    require(not pending_pr(state["package"], read), "another-open-submission")

    upstream = read(f"repos/{UPSTREAM}/git/ref/heads/master")["object"]["sha"]
    require(COMMIT.fullmatch(upstream), "submission-upstream")
    target = f"{catalog_path(state['package'])}/{state['version']}"
    require(read(f"repos/{UPSTREAM}/contents/{target}?ref={upstream}", missing=True) is None,
            "submission-version-already-accepted")
    # Refuse a stale tested baseline if the catalog changed after re-admission.
    versions = read(f"repos/{UPSTREAM}/contents/{catalog_path(state['package'])}?ref={upstream}")
    require(isinstance(versions, list) and 0 < len(versions) < 1000
            and all(row.get("type") == "dir" for row in versions), "submission-catalog-layout")
    require(max((row["name"] for row in versions), key=version_key) == state["previous"], "submission-baseline-changed")
    # Never overwrite an existing submission branch. Reconcile exact bytes first.
    endpoint = f"repos/{fork}/git/ref/heads/{branch}"
    current = read(endpoint, missing=True)
    if current is None:
        # The fork is a catalog mirror. Synchronize only when upstream ancestry
        # proves that no fork-only master commits can be discarded.
        mirror = read(f"repos/{fork}/git/ref/heads/master")["object"]["sha"]
        require(COMMIT.fullmatch(mirror), "submission-mirror")
        if mirror != upstream:
            ancestry = read(f"repos/{UPSTREAM}/compare/{mirror}...{upstream}")
            require(ancestry.get("status") == "ahead", "submission-mirror-diverged")
            write(f"repos/{fork}/merge-upstream", {"branch": "master"})
            require(read(f"repos/{fork}/git/ref/heads/master")["object"]["sha"] == upstream,
                    "submission-mirror-changed")
        base_tree = read(f"repos/{UPSTREAM}/git/commits/{upstream}")["tree"]["sha"]
        require(COMMIT.fullmatch(base_tree), "submission-base-tree")
        entries = []
        for path, data in sorted(expected.items()):
            blob = write(f"repos/{fork}/git/blobs", {
                "content": base64.b64encode(data).decode("ascii"), "encoding": "base64"})
            require(COMMIT.fullmatch(blob.get("sha", "")), "submission-blob")
            entries.append({"path": path, "mode": "100644", "type": "blob", "sha": blob["sha"]})
        tree = write(f"repos/{fork}/git/trees", {"base_tree": base_tree, "tree": entries})
        require(COMMIT.fullmatch(tree.get("sha", "")), "submission-tree")
        title = f"New version: {state['package']} version {state['version']}"
        commit = write(f"repos/{fork}/git/commits", {
            "message": title, "tree": tree["sha"], "parents": [upstream]})
        require(COMMIT.fullmatch(commit.get("sha", "")), "submission-commit")
        try:
            write(f"repos/{fork}/git/refs", {"ref": f"refs/heads/{branch}", "sha": commit["sha"]})
        except Rejected:
            # Lost acknowledgement is resolved by a direct, deterministic read.
            pass
        current = read(endpoint, missing=True)
        require(current is not None and current["object"]["sha"] == commit["sha"], "submission-ref-unconfirmed")
    sha = current["object"]["sha"]
    verify_branch(fork, sha, upstream, expected, read)
    existing = find_pr(owner, branch, expected, read)
    if existing is not None:
        return existing
    require(not pending_pr(state["package"], read), "another-open-submission")
    title = f"New version: {state['package']} version {state['version']}"
    try:
        write(f"repos/{UPSTREAM}/pulls", {
            "title": title, "head": f"{owner}:{branch}", "base": "master",
            "body": "Verified versioned installer SHA-256, WinGet manifest validation, native installation, upgrade, silent uninstall and reinstall.",
        })
    except Rejected:
        pass
    number = find_pr(owner, branch, expected, read)
    require(number is not None, "submission-pr-unconfirmed")
    return number


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--owner", required=True)
    parser.add_argument("--root", type=Path, required=True)
    parser.add_argument("--candidate", type=Path, required=True)
    parser.add_argument("--fingerprint", required=True)
    parser.add_argument("--installer-type", choices=["nullsoft", "inno"], required=True)
    parser.add_argument("--scope", choices=["user", "machine"], required=True)
    args = parser.parse_args()
    require(bool(os.environ.get("GH_TOKEN")), "submission-token-missing")
    state = decode_json((args.root / "state.json").read_bytes())
    require(compare_candidate(args.candidate, args.root / "baseline", state,
                              args.installer_type, args.scope) == args.fingerprint, "submission-fingerprint")
    number = submit(args.owner, state, expected_files(state, args.candidate))
    print(f"Verified WinGet PR: https://github.com/{UPSTREAM}/pull/{number}")


if __name__ == "__main__":
    try:
        main()
    except Rejected as error:
        print("WinGet submission rejected: " + str(error), file=sys.stderr)
        sys.exit(1)
    except (OSError, ValueError, KeyError, TypeError, AttributeError, subprocess.SubprocessError):
        print("WinGet submission unconfirmed; reconcile upstream before retry", file=sys.stderr)
        sys.exit(1)
