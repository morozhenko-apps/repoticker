"""Admit and prepare a COPR SRPM from an exact, already published release.

Read-only GitHub and canonical public download access; no provider credentials,
write API, release dispatch, or publication authority. The caller owns scratch.
"""
from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import tempfile
import urllib.error
import urllib.request

from public_release_manifest import BASE, MAX_BYTES, parse, unique_pairs
from rpm_channel_recipe import MAX_SPEC, prepare, read_bounded
from verify_linux_channel_recipes import build_source_package, MAX_SOURCE_PACKAGE

PROFILES = {
    "RepoTicker": ("morozhenko-apps/repoticker", ".github/workflows/desktop-release-candidates.yml"),
    "CFVigil": ("morozhenko-apps/cfvigil", ".github/workflows/protected-release.yml"),
}
MAX_JSON = 1024 * 1024

# Temporary owner-approved recovery of the one published release whose only
# failed stage was the obsolete cleanup file allowlist. Remove at next release.
RECOVERED_RUN = "51767811678"
RECOVERED_ATTEMPT = 2
RECOVERED_TAG = "v1.2.0"
RECOVERED_COMMIT = "4c5dc07a3ef4a1774e91ded0566da90369ea9afc"
RECOVERED_POINTER_SHA = "2a8c369abdec105c9a6c78ee83f399011536528682877c1423bd35d1b954badb"
RECOVERED_JOBS = {
    "validate": "success",
    "macOS stub (Apple Developer account unavailable)": "skipped",
    "Windows x64 NSIS": "success",
    "Linux amd64 DEB, AppImage, TAR.GZ and RPM": "success",
    "build-gate": "success",
    "publish": "success",
    "github-release": "success",
    "cleanup": "failure",
}


def require(condition, category):
    if not condition:
        raise ValueError(category)


def read_api(endpoint):
    result = subprocess.run(["gh", "api", "--method", "GET", endpoint],
                            capture_output=True, timeout=60, check=False)
    require(result.returncode == 0 and 0 < len(result.stdout) <= MAX_JSON, "github-read")
    return json.loads(result.stdout, object_pairs_hook=unique_pairs)


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None


def public_stream(url):
    require(url.startswith(BASE), "public-origin")
    request = urllib.request.Request(url, headers={"Accept-Encoding": "identity",
                                                 "User-Agent": "COPR-ReleaseVerifier/1.0"})
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}), NoRedirect())
    response = opener.open(request, timeout=30)
    if (response.status != 200 or response.geturl() != url or
            response.headers.get("Content-Encoding", "identity").lower() != "identity"):
        response.close()
        raise ValueError("public-response")
    return response


def read_pointer(product):
    with public_stream(BASE + product + "/latest.json") as response:
        raw = response.read(MAX_BYTES + 1)
    require(0 < len(raw) <= MAX_BYTES, "pointer-size")
    return raw


def verify_recovered_release(run, raw, api, repository):
    require(run.get("run_attempt") == RECOVERED_ATTEMPT and
            run.get("head_sha") == RECOVERED_COMMIT and run.get("head_branch") == RECOVERED_TAG and
            hashlib.sha256(raw).hexdigest() == RECOVERED_POINTER_SHA, "recovery-identity")
    endpoint = f"repos/{repository}/actions/runs/{RECOVERED_RUN}"
    result = api(f"{endpoint}/attempts/{RECOVERED_ATTEMPT}/jobs?per_page=100")
    jobs = result.get("jobs")
    require(result.get("total_count") == len(RECOVERED_JOBS) and
            isinstance(jobs, list) and len(jobs) == len(RECOVERED_JOBS) and
            all(isinstance(job, dict) for job in jobs), "recovery-job-set")
    require(len({job.get("id") for job in jobs}) == len(RECOVERED_JOBS) and
            len({job.get("name") for job in jobs}) == len(RECOVERED_JOBS) and
            all(type(job.get("id")) is int and job["id"] > 0 and
                job.get("status") == "completed" and
                job.get("run_id") == int(RECOVERED_RUN) and
                job.get("run_attempt") == RECOVERED_ATTEMPT and
                job.get("head_sha") == RECOVERED_COMMIT and
                job.get("name") in RECOVERED_JOBS and
                job.get("conclusion") == RECOVERED_JOBS[job["name"]] for job in jobs),
            "recovery-job-result")
    artifacts = api(f"{endpoint}/artifacts?per_page=100")
    require(artifacts.get("total_count") == 0 and artifacts.get("artifacts") == [],
            "recovery-cleanup")
    release = api(f"repos/{repository}/releases/tags/{RECOVERED_TAG}")
    require(release.get("tag_name") == RECOVERED_TAG and release.get("draft") is False and
            release.get("prerelease") is False and release.get("assets") == [],
            "recovery-metadata")


def admit(product, repository, run_id, *, api=read_api, pointer=read_pointer):
    require(product in PROFILES and repository == PROFILES[product][0], "product-repository")
    require(re.fullmatch(r"[1-9][0-9]{0,19}", run_id), "run-id")
    run = api(f"repos/{repository}/actions/runs/{run_id}")
    recovered = (product == "RepoTicker" and run_id == RECOVERED_RUN and
                 isinstance(run, dict) and run.get("conclusion") == "failure")
    require(isinstance(run, dict) and run.get("id") == int(run_id) and
            run.get("status") == "completed" and (run.get("conclusion") == "success" or recovered) and
            run.get("event") == "push" and run.get("path", "").split("@", 1)[0] == PROFILES[product][1] and
            (run.get("head_repository") or {}).get("full_name", "").lower() == repository.lower(),
            "release-run")
    raw = pointer(product)
    if recovered:
        verify_recovered_release(run, raw, api, repository)
    manifest = parse(raw, product)
    tag, commit = manifest["tag"], manifest["commit"]
    require(run.get("head_sha") == commit and run.get("head_branch") == tag, "release-source")
    ref = api(f"repos/{repository}/git/ref/tags/{tag}")
    require(ref.get("ref") == "refs/tags/" + tag, "release-tag")
    obj = ref.get("object", {})
    # Support the direct or annotated tag without accepting arbitrary ref chains.
    if obj.get("type") == "tag":
        sha = obj.get("sha", "")
        require(isinstance(sha, str) and re.fullmatch(r"[a-f0-9]{40}", sha), "annotated-tag")
        annotated = api(f"repos/{repository}/git/tags/{sha}")
        require(annotated.get("sha") == sha and annotated.get("tag") == tag, "annotated-tag")
        obj = annotated.get("object", {})
    require(obj.get("type") == "commit" and obj.get("sha") == commit, "release-tag-source")
    items = [item for item in manifest["files"] if
             tuple(item[k] for k in ("platform", "arch", "flavor", "format")) ==
             ("linux", "x64", "desktop", "tar.gz")]
    require(len(items) == 1, "archive-not-published")
    return raw, manifest, items[0]


def download(item, path, *, open_stream=public_stream):
    require(path.name == item["url"].rsplit("/", 1)[-1], "archive-name")
    digest = hashlib.sha256()
    count = 0
    with open_stream(item["url"]) as response, path.open("xb") as out:
        while data := response.read(1024 * 1024):
            count += len(data)
            require(count <= item["size"], "archive-size")
            digest.update(data)
            out.write(data)
    require(count == item["size"] and digest.hexdigest() == item["sha256"], "archive-identity")


def prepare_release(product, repository, run_id, template, output):
    require(output.is_dir() and not output.is_symlink() and not any(output.iterdir()), "output-not-empty")
    raw, manifest, item = admit(product, repository, run_id)
    with tempfile.TemporaryDirectory(prefix="copr-prepare-", dir=output.parent) as temp:
        work = Path(temp)
        archive = work / item["url"].rsplit("/", 1)[-1]
        download(item, archive)
        spec, receipt = prepare(product, "copr", raw, archive, read_bounded(template, MAX_SPEC))
        build = work / "build"
        build.mkdir()
        build_source_package(build, archive, spec, receipt)
        name = f"{receipt['package']}-{receipt['version']}-1.copr.src.rpm"
        srpm = build / "SRPMS" / name
        require(read_pointer(product) == raw, "release-pointer-changed")
        require(srpm.is_file() and not srpm.is_symlink() and 0 < srpm.stat().st_size <= MAX_SOURCE_PACKAGE,
                "source-rpm")
        with srpm.open("rb") as stream:
            digest = hashlib.file_digest(stream, "sha256").hexdigest()
        receipt.update(release_run_id=int(run_id), srpm={"name": name, "sha256": digest,
                                                        "size": srpm.stat().st_size})
        # Only the verified distributable SRPM, checksum and minimal receipt leave scratch.
        for dest, data in ((name + ".sha256", f"{digest}  {name}\n"),
                           ("copr-prepared.json", json.dumps(receipt, sort_keys=True) + "\n")):
            with (work / dest).open("x", encoding="utf-8") as file:
                file.write(data)
        created = []
        try:
            for source, dest in ((srpm, name), (work / (name + ".sha256"), name + ".sha256"),
                                 (work / "copr-prepared.json", "copr-prepared.json")):
                path = output / dest
                path.hardlink_to(source)
                created.append(path)
        except BaseException:
            for path in created:
                path.unlink()
            raise
    print("PASS verified release SRPM prepared; not submitted")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--product", choices=PROFILES, required=True)
    parser.add_argument("--repository", required=True)
    parser.add_argument("--run-id", required=True)
    parser.add_argument("--template", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    try:
        prepare_release(args.product, args.repository, args.run_id, args.template, args.output)
    except (ValueError, KeyError, TypeError, AttributeError, OSError, subprocess.SubprocessError):
        parser.exit(1, "COPR preparation refused: release or artifact validation failed\n")


if __name__ == "__main__":
    main()
