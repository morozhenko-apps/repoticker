"""Optional exact-tree PR preflight reuse for ordinary branch pushes."""
import json
import os
import re
import sys
import time
from datetime import datetime
from pathlib import Path
from urllib.request import HTTPRedirectHandler, Request, build_opener

SHA = re.compile(r"[0-9a-f]{40}")
REPO = re.compile(r"[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+")
JOBS = {
    "Resolve verification scope", "Rust format, core tests, Clippy",
    "Card model and JS syntax", "Desktop compile (Linux)", "Preflight result",
}


def valid_sha(value):
    return isinstance(value, str) and SHA.fullmatch(value) is not None


def timestamp(value):
    return datetime.fromisoformat(value.replace("Z", "+00:00")).timestamp()


def verified_pr_preflight(read, repository, branch, before, after):
    """False on unknown evidence; a successful unrelated or prose-only PR is insufficient."""
    if (not REPO.fullmatch(repository) or branch not in {"dev", "main"}
            or not valid_sha(before) or not valid_sha(after) or before == after):
        return False
    try:
        prefix = f"/repos/{repository}"
        prs = read(f"{prefix}/commits/{after}/pulls?per_page=30")
        if not isinstance(prs, list) or len(prs) >= 30:
            return False
        candidates = [
            pr for pr in prs
            if pr["state"] == "closed" and pr["merge_commit_sha"] == after
            and type(pr["number"]) is int and pr["number"] > 0
            and pr["base"]["ref"] == branch and pr["base"]["sha"] == before
            and pr["base"]["repo"]["full_name"] == repository
            and pr["head"]["repo"]["full_name"] == repository
            and valid_sha(pr["head"]["sha"]) and pr["merged_at"]
        ]
        if len(candidates) != 1:
            return False
        pr = candidates[0]
        head = pr["head"]
        merged_at = timestamp(pr["merged_at"])
        runs = read(
            f"{prefix}/actions/workflows/preflight.yml/runs?"
            f"event=pull_request&head_sha={head['sha']}&per_page=30"
        )["workflow_runs"]
        if not isinstance(runs, list) or len(runs) >= 30:
            return False
        target = read(f"{prefix}/git/commits/{after}")
        tree = target["tree"]["sha"]
        if target["sha"] != after or not valid_sha(tree):
            return False
        for run in runs:
            marker = f"preflight-pr-v1:{pr['number']}:"
            if (run["event"] != "pull_request" or run["status"] != "completed"
                    or run["conclusion"] != "success" or run["head_sha"] != head["sha"]
                    or run["head_branch"] != head["ref"]
                    or type(run["id"]) is not int or run["id"] <= 0
                    or type(run["run_attempt"]) is not int or run["run_attempt"] <= 0
                    or timestamp(run["created_at"]) > merged_at
                    or not run["display_title"].startswith(marker)):
                continue
            tested_sha = run["display_title"][len(marker):]
            if not valid_sha(tested_sha):
                continue
            tested = read(f"{prefix}/git/commits/{tested_sha}")
            if (tested["sha"] != tested_sha or tested["tree"]["sha"] != tree
                    or [p["sha"] for p in tested["parents"]] != [before, head["sha"]]):
                continue
            payload = read(
                f"{prefix}/actions/runs/{run['id']}/attempts/{run['run_attempt']}/jobs?per_page=100"
            )
            jobs = payload["jobs"]
            if (not isinstance(jobs, list) or payload["total_count"] != len(jobs)
                    or len(jobs) != len(JOBS) or {job["name"] for job in jobs} != JOBS):
                continue
            if all(job["status"] == "completed" and job["conclusion"] == "success"
                   and timestamp(job["completed_at"]) <= merged_at for job in jobs):
                return True
    except Exception:
        # The optimization must never prevent the normal verification path.
        return False
    return False


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


def main():
    if os.environ.get("GITHUB_EVENT_NAME") != "push":
        return 1
    try:
        event = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text())
        repository = os.environ["GITHUB_REPOSITORY"]
        ref = os.environ["GITHUB_REF"]
        after = os.environ["GITHUB_SHA"]
        token = os.environ["GH_TOKEN"]
        if (not token or event.get("ref") != ref or event.get("after") != after
                or event.get("repository", {}).get("full_name") != repository
                or not ref.startswith("refs/heads/")
                or any(event.get(key) is not False for key in ("created", "forced", "deleted"))):
            return 1
        opener = build_opener(NoRedirect())
        deadline = time.monotonic() + 25

        def read(path):
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise TimeoutError("Evidence lookup budget exceeded")
            req = Request("https://api.github.com" + path, headers={
                "Accept": "application/vnd.github+json",
                "Authorization": "Bearer " + token,
                "User-Agent": "ci-preflight-reuse",
            })
            with opener.open(req, timeout=min(5, remaining)) as response:
                raw = response.read(2 * 1024 * 1024 + 1)
            if len(raw) > 2 * 1024 * 1024:
                raise ValueError("Evidence response exceeds budget")
            return json.loads(raw)

        return 0 if verified_pr_preflight(
            read, repository, ref[len("refs/heads/"):], event["before"], after
        ) else 1
    except Exception:
        return 1


if __name__ == "__main__":
    sys.exit(main())
