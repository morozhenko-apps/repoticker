#!/usr/bin/env python3
"""Read-only admission and deterministic checks for published WinGet updates."""
import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import urllib.error
import urllib.request
from public_release_manifest import parse as parse_public_manifest

UPSTREAM = "microsoft/winget-pkgs"
VERSION = re.compile(r"(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)")
SHA = re.compile(r"[a-fA-F0-9]{64}")
COMMIT = re.compile(r"[a-f0-9]{40}")
PACKAGE = re.compile(r"morozhenko\.([A-Za-z][A-Za-z0-9]{0,40})")
MAX_JSON = 4 * 1024 * 1024
MAX_INSTALLER = 1024 * 1024 * 1024


class Rejected(Exception):
    pass


def require(condition, reason):
    if not condition:
        raise Rejected(reason)


def version_key(value):
    require(isinstance(value, str) and VERSION.fullmatch(value), "version-format")
    return tuple(map(int, value.split(".")))


def unique_pairs(pairs):
    result = {}
    for key, value in pairs:
        require(key not in result, "duplicate-json-key")
        result[key] = value
    return result


def decode_json(data):
    require(len(data) <= MAX_JSON, "json-size")
    return json.loads(data, object_pairs_hook=unique_pairs)


def api(endpoint, *, missing=False):
    """Use a read-only GitHub token supplied only to the API step."""
    result = subprocess.run(
        ["gh", "api", "--method", "GET", endpoint],
        capture_output=True, timeout=90, check=False,
    )
    if result.returncode:
        if missing and re.search(rb"\bHTTP 404\b", result.stderr):
            return None
        raise Rejected("github-read")
    return decode_json(result.stdout)


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None


def public_read(url, limit):
    require(url.startswith("https://download.morozhenko.com/dist/"), "public-origin")
    request = urllib.request.Request(url, headers={
        "User-Agent": "WinGet-ReleaseVerifier/1.0",
        "Accept-Encoding": "identity",
    })
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}), NoRedirect())
    try:
        with opener.open(request, timeout=30) as response:
            require(response.status == 200 and response.geturl() == url, "public-http")
            require(response.headers.get("Content-Encoding", "identity").lower() == "identity", "public-encoding")
            data = response.read(limit + 1)
            require(0 < len(data) <= limit, "public-size")
            return data
    except (OSError, urllib.error.URLError):
        raise Rejected("public-http") from None


def privacy_url(package_id):
    match = PACKAGE.fullmatch(package_id) if isinstance(package_id, str) else None
    require(match is not None, "privacy-package-identity")
    return f"https://morozhenko.com/{match.group(1).lower()}/privacy-policy"


def verify_privacy_page(package_id, *, opener=None):
    """One bounded public availability check, not legal content acceptance."""
    url = privacy_url(package_id)
    request = urllib.request.Request(url, headers={
        "User-Agent": "WinGet-ReleaseVerifier/1.0",
        "Accept-Encoding": "identity",
    })
    opener = opener if opener is not None else urllib.request.build_opener(
        urllib.request.ProxyHandler({}), NoRedirect())
    limit = 256 * 1024
    try:
        with opener.open(request, timeout=30) as response:
            require(response.status == 200 and response.geturl() == url, "privacy-http")
            require(response.headers.get("Content-Type", "").split(";", 1)[0].strip().lower() == "text/html",
                    "privacy-content-type")
            require(response.headers.get("Content-Encoding", "identity").lower() == "identity", "privacy-encoding")
            data = response.read(limit + 1)
            require(0 < len(data) <= limit, "privacy-size")
    except (OSError, urllib.error.URLError):
        raise Rejected("privacy-http") from None


def profile(package_id, repo, workflow):
    match = PACKAGE.fullmatch(package_id)
    require(match is not None, "package-identity")
    product = match.group(1)
    require(repo.lower() == ("morozhenko-apps/" + product).lower(), "source-repository")
    require(re.fullmatch(r"\.github/workflows/[A-Za-z0-9_-]+\.ya?ml", workflow), "workflow-path")
    return product


def release_state(package_id, repo, workflow, run_id, style, read_api=api, read_public=public_read):
    product = profile(package_id, repo, workflow)
    require(re.fullmatch(r"[1-9][0-9]{0,19}", str(run_id)), "run-id")
    run = read_api(f"repos/{repo}/actions/runs/{run_id}")
    require(run.get("id") == int(run_id), "run-identity")
    require(run.get("status") == "completed" and run.get("conclusion") == "success", "release-not-successful")
    require(run.get("event") in {"push", "workflow_dispatch"}, "release-event")
    require(run.get("head_repository", {}).get("full_name", "").lower() == repo.lower(), "run-repository")
    require(run.get("path", "").split("@", 1)[0] == workflow, "run-workflow")
    commit = run.get("head_sha", "")
    require(COMMIT.fullmatch(commit), "run-commit")

    base = f"https://download.morozhenko.com/dist/{product}/"
    pointer_bytes = read_public(base + "latest.json", 16384)
    pointer = decode_json(pointer_bytes)
    require(isinstance(pointer, dict), "pointer-object")
    version = pointer.get("version")
    version_key(version)
    require(pointer.get("tag") == "v" + version and pointer.get("commit") == commit, "published-source-mismatch")
    tag_name = "v" + version
    tag = read_api(f"repos/{repo}/git/ref/tags/{tag_name}")
    require(isinstance(tag, dict) and tag.get("ref") == "refs/tags/" + tag_name,
            "tag-source-mismatch")
    target = tag.get("object")
    require(isinstance(target, dict), "tag-source-mismatch")
    if target.get("type") == "tag":
        tag_sha = target.get("sha")
        require(isinstance(tag_sha, str) and COMMIT.fullmatch(tag_sha), "tag-source-mismatch")
        annotated = read_api(f"repos/{repo}/git/tags/{tag_sha}")
        require(isinstance(annotated, dict) and annotated.get("sha") == tag_sha
                and annotated.get("tag") == tag_name, "tag-source-mismatch")
        target = annotated.get("object")
    require(isinstance(target, dict) and target.get("type") == "commit"
            and target.get("sha") == commit, "tag-source-mismatch")
    filename = f"{product}-Setup-{version}-win-x64.exe"
    url = base + "windows/" + filename
    if pointer.get("schema") == 2:
        require(style in {"hashed", "versioned", "alias"}, "pointer-style")
        try:
            validated = parse_public_manifest(pointer_bytes, product)
        except (ValueError, TypeError):
            raise Rejected("pointer-schema-v2") from None
        expected_format = "inno" if product in {"ArcVault", "Picturix"} else "nsis"
        candidates = [item for item in validated["files"] if
                      (item["platform"], item["arch"], item["flavor"], item["format"]) ==
                      ("windows", "x64", "desktop", expected_format)]
        require(len(candidates) == 1 and candidates[0]["url"] == url, "versioned-installer-url")
        digest, size = candidates[0]["sha256"], candidates[0]["size"]
        require(type(size) is int and 0 < size <= MAX_INSTALLER, "installer-size")
    else:
        windows = pointer.get("files", {}).get("windows", {})
        require(isinstance(windows, dict), "windows-pointer")
        size = None
        if style == "hashed":
            require(type(pointer.get("schema")) is int and pointer["schema"] == 1
                    and pointer.get("product") == product, "pointer-schema")
            record = windows.get("installer")
            require(isinstance(record, dict) and record.get("url") == url, "versioned-installer-url")
            digest, size = record.get("sha256", ""), record.get("size")
            require(type(size) is int and 0 < size <= MAX_INSTALLER, "installer-size")
        elif style in {"versioned", "alias"}:
            require(type(pointer.get("schema_version")) is int and pointer["schema_version"] == 1, "pointer-schema")
            expected = url if style == "versioned" else base + f"windows/{product}-Setup-latest-win-x64.exe"
            require(windows.get("desktop") == expected, "windows-pointer")
            sidecar = read_public(url + ".sha256", 1024).decode("ascii").strip()
            match = re.fullmatch(r"([a-fA-F0-9]{64})[ \t]+(?:\*)?" + re.escape(filename), sidecar)
            require(match is not None, "checksum-sidecar")
            digest = match.group(1)
        else:
            raise Rejected("pointer-style")
    require(isinstance(digest, str) and SHA.fullmatch(digest), "installer-sha256")
    return {"package": package_id, "product": product, "version": version,
            "commit": commit, "url": url, "sha256": digest.upper(), "size": size}


def catalog_path(package_id):
    return "manifests/m/" + package_id.replace(".", "/")


def pending_pr(package_id, read_api=api):
    from urllib.parse import urlencode
    query = f'repo:{UPSTREAM} is:pr is:open "{package_id}" in:title'
    result = read_api("search/issues?" + urlencode({"q": query, "per_page": 1}))
    require(result.get("incomplete_results") is False
            and type(result.get("total_count")) is int, "pr-search-incomplete")
    return result["total_count"] > 0


def directory_fingerprint(path):
    digest = hashlib.sha256()
    files = sorted(path.iterdir(), key=lambda p: p.name)
    require(3 <= len(files) <= 64, "manifest-count")
    for item in files:
        require(item.is_file() and not item.is_symlink() and item.suffix == ".yaml", "manifest-file")
        data = item.read_bytes()
        require(0 < len(data) <= 256 * 1024, "manifest-size")
        digest.update(item.name.encode("utf-8") + b"\0" + hashlib.sha256(data).digest())
    return digest.hexdigest()


def scalar(text, key, *, optional=False, allow_identical=False):
    # The official creator emits simple scalar identity fields. Reject other
    # layouts rather than guessing; WinGet also validates the full YAML schema.
    matches = re.findall(r"(?m)^[ \t]*(?:-[ \t]+)?" + re.escape(key)
                         + r":[ \t]*([^\r\n]+?)[ \t]*\r?$", text)
    if optional and not matches:
        return None
    require(bool(matches) and (len(matches) == 1 or allow_identical), "manifest-scalar-" + key)
    values = []
    for match in matches:
        value = match.strip()
        if len(value) >= 2 and value[0] == value[-1] and value[0] in "\"'":
            value = value[1:-1]
        require(value and "#" not in value, "manifest-scalar-" + key)
        values.append(value)
    require(len(set(values)) == 1, "manifest-scalar-" + key)
    return values[0]


def check_manifests(path, state, installer_type, scope, *, baseline=False):
    fingerprint = directory_fingerprint(path)
    package = state["package"]
    version = state["previous"] if baseline else state["version"]
    expected_url = (state["url"].replace(
        f'-Setup-{state["version"]}-', f'-Setup-{version}-') if baseline else state["url"])
    names = {p.name for p in path.iterdir()}
    require({package + ".yaml", package + ".installer.yaml", package + ".locale.en-US.yaml"} <= names, "manifest-required-files")
    for name in names:
        require(name in {package + ".yaml", package + ".installer.yaml"}
                or re.fullmatch(re.escape(package) + r"\.locale\.[A-Za-z0-9-]+\.yaml", name),
                "manifest-filename")
        text = (path / name).read_text(encoding="utf-8-sig")
        require(scalar(text, "PackageIdentifier") == package, "manifest-package")
        require(scalar(text, "PackageVersion") == version, "manifest-version")
        if name.startswith(package + ".locale."):
            default = name == package + ".locale.en-US.yaml"
            policy = scalar(text, "PrivacyUrl", optional=not default)
            require(policy is None or policy == privacy_url(package), "manifest-privacy-url")
    installer = (path / (package + ".installer.yaml")).read_text(encoding="utf-8-sig")
    require(scalar(installer, "Architecture").lower() == "x64", "manifest-architecture")
    require(scalar(installer, "InstallerType").lower() == installer_type, "manifest-installer-type")
    require(scalar(installer, "Scope").lower() == scope, "manifest-scope")
    require(scalar(installer, "InstallerUrl") == expected_url, "manifest-installer-url")
    digest = scalar(installer, "InstallerSha256")
    require(SHA.fullmatch(digest), "manifest-installer-sha256")
    display_version = scalar(installer, "DisplayVersion", optional=True, allow_identical=True)
    require(display_version is None or display_version == version, "manifest-display-version")
    if not baseline:
        require(digest.upper() == state["sha256"], "manifest-installer-digest")
    return fingerprint


def catalog_baseline(state, output, installer_type, scope, read_api=api, *, head=None):
    if head is None:
        head = read_api(f"repos/{UPSTREAM}/git/ref/heads/master")["object"]["sha"]
    require(COMMIT.fullmatch(head), "catalog-revision")
    path = catalog_path(state["package"])
    entries = read_api(f"repos/{UPSTREAM}/contents/{path}?ref={head}", missing=True)
    if entries is None:
        return "initial-submission-pending"
    require(isinstance(entries, list) and 0 < len(entries) < 1000, "catalog-versions")
    require(all(row.get("type") == "dir" for row in entries), "catalog-layout")
    versions = sorted((row["name"] for row in entries), key=version_key)
    previous = versions[-1]
    if version_key(state["version"]) <= version_key(previous):
        return "catalog-current-or-newer"
    if pending_pr(state["package"], read_api):
        return "open-submission"
    files = read_api(f"repos/{UPSTREAM}/contents/{path}/{previous}?ref={head}")
    require(isinstance(files, list) and 3 <= len(files) <= 64, "catalog-manifests")
    output.mkdir(parents=True, exist_ok=False)
    for row in files:
        name = row.get("name", "")
        require(row.get("type") == "file" and re.fullmatch(re.escape(state["package"])
                + r"(?:\.installer|\.locale\.[A-Za-z0-9-]+)?\.yaml", name), "catalog-file")
        require(row.get("path") == f"{path}/{previous}/{name}", "catalog-file-path")
        file = read_api(f"repos/{UPSTREAM}/contents/{row['path']}?ref={head}")
        require(file.get("encoding") == "base64" and file.get("sha") == row.get("sha"), "catalog-file-identity")
        data = base64.b64decode(file["content"].replace("\n", ""), validate=True)
        require(0 < len(data) <= 256 * 1024, "catalog-file-size")
        (output / name).write_bytes(data)
    state["previous"] = previous
    state["baseline_fingerprint"] = check_manifests(output, state, installer_type, scope, baseline=True)
    return "ready"


def compare_candidate(candidate, baseline, state, installer_type, scope):
    require(directory_fingerprint(baseline) == state["baseline_fingerprint"], "baseline-changed")
    result = check_manifests(candidate, state, installer_type, scope)
    require({p.name for p in baseline.iterdir()} == {p.name for p in candidate.iterdir()}, "locale-set-changed")
    old = (baseline / (state["package"] + ".installer.yaml")).read_text(encoding="utf-8-sig")
    new = (candidate / (state["package"] + ".installer.yaml")).read_text(encoding="utf-8-sig")
    require(scalar(old, "ProductCode", optional=True, allow_identical=True) == scalar(new, "ProductCode", optional=True, allow_identical=True), "product-code-changed")
    for name in (state["package"] + ".locale.en-US.yaml",):
        a = (baseline / name).read_text(encoding="utf-8-sig")
        b = (candidate / name).read_text(encoding="utf-8-sig")
        for key in ("Publisher", "PackageName", "Moniker"):
            require(scalar(a, key, optional=True) == scalar(b, key, optional=True), "package-metadata-changed")
    for name in sorted(p.name for p in baseline.iterdir() if p.name.startswith(state["package"] + ".locale.")):
        a = (baseline / name).read_text(encoding="utf-8-sig")
        b = (candidate / name).read_text(encoding="utf-8-sig")
        default = name == state["package"] + ".locale.en-US.yaml"
        old_policy = scalar(a, "PrivacyUrl", optional=not default)
        new_policy = scalar(b, "PrivacyUrl", optional=not default)
        require(old_policy is None or old_policy == privacy_url(state["package"]), "baseline-privacy-url")
        require(old_policy == new_policy, "privacy-url-changed")
    return result


def emit(values):
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
        for key, value in values.items():
            require("\n" not in str(value) and "\r" not in str(value), "output-value")
            output.write(f"{key}={value}\n")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("command", choices=["admit", "check"])
    parser.add_argument("--root", type=Path, required=True)
    parser.add_argument("--package", required=True)
    parser.add_argument("--workflow", required=True)
    parser.add_argument("--run-id", required=True)
    parser.add_argument("--style", choices=["hashed", "versioned", "alias"], required=True)
    parser.add_argument("--installer-type", choices=["nullsoft", "inno"], required=True)
    parser.add_argument("--scope", choices=["user", "machine"], required=True)
    parser.add_argument("--candidate", type=Path)
    parser.add_argument("--expected-fingerprint")
    args = parser.parse_args()
    if args.command == "admit":
        args.root.mkdir(parents=True, exist_ok=False)
        state = release_state(args.package, os.environ["GITHUB_REPOSITORY"], args.workflow, args.run_id, args.style)
        result = catalog_baseline(state, args.root / "baseline", args.installer_type, args.scope)
        print("WinGet admission: " + result)
        if result == "ready":
            verify_privacy_page(args.package)
            (args.root / "state.json").write_text(json.dumps(state), encoding="utf-8")
            emit({"ready": "true", "state_fingerprint": hashlib.sha256(json.dumps(state, sort_keys=True).encode()).hexdigest(),
                  **{k: v for k, v in state.items() if v is not None}})
        else:
            emit({"ready": "false"})
    else:
        require(args.candidate is not None, "candidate-required")
        state = decode_json((args.root / "state.json").read_bytes())
        require(state.get("package") == args.package, "state-package")
        digest = compare_candidate(args.candidate, args.root / "baseline", state, args.installer_type, args.scope)
        if args.expected_fingerprint is not None:
            require(digest == args.expected_fingerprint, "candidate-fingerprint-changed")
        emit({"fingerprint": digest})
        print("WinGet candidate identity verified")


if __name__ == "__main__":
    try:
        main()
    except Rejected as error:
        print("WinGet rejected: " + str(error), file=sys.stderr)
        sys.exit(1)
    except (OSError, ValueError, KeyError, TypeError, AttributeError, subprocess.SubprocessError):
        print("WinGet rejected: invalid-or-unavailable-evidence", file=sys.stderr)
        sys.exit(1)
