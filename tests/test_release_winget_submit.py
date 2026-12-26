import base64
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import winget_submit as module


class SubmissionTests(unittest.TestCase):
    def setUp(self):
        self.state = {"package": "morozhenko.RepoTicker", "version": "1.2.3", "previous": "1.2.2"}
        self.owner = "example"
        self.fork = self.owner + "/winget-pkgs"
        self.branch = "winget-update/morozhenko.RepoTicker/1.2.3"
        self.sha = "a" * 40
        self.expected = {"manifests/m/morozhenko/RepoTicker/1.2.3/morozhenko.RepoTicker.yaml": b"test\n"}
        self.pr = {"number": 123, "state": "open", "merged": False,
                   "head": {"ref": self.branch, "sha": self.sha, "repo": {"full_name": self.fork}},
                   "base": {"ref": "master", "repo": {"full_name": module.UPSTREAM}}}
        self.writes = []

    def read(self, path, **kwargs):
        if path == "user":
            return {"login": self.owner}
        if path == f"repos/{self.fork}":
            return {"fork": True, "parent": {"full_name": module.UPSTREAM}, "default_branch": "master"}
        if "/pulls?" in path:
            return [self.pr]
        if path.endswith("/pulls/123"):
            return self.pr
        if "/pulls/123/files?" in path:
            return [{"filename": name, "status": "added"} for name in self.expected]
        if "/contents/" in path:
            return {"encoding": "base64", "content": base64.b64encode(b"test\n").decode()}
        raise AssertionError(path)

    def write(self, path, data):
        self.writes.append((path, data))
        raise AssertionError("Existing PR must not cause writes")

    def test_existing_exact_pr_is_reused_without_writes(self):
        self.assertEqual(module.submit(self.owner, self.state, self.expected, self.read, self.write), 123)
        self.assertEqual(self.writes, [])

    def test_closed_pr_is_not_duplicated(self):
        self.pr["state"] = "closed"
        with self.assertRaises(module.Rejected):
            module.submit(self.owner, self.state, self.expected, self.read, self.write)
        self.assertEqual(self.writes, [])

    def test_different_pr_bytes_are_rejected(self):
        self.expected[next(iter(self.expected))] = b"different\n"
        with self.assertRaises(module.Rejected):
            module.submit(self.owner, self.state, self.expected, self.read, self.write)
        self.assertEqual(self.writes, [])

    def test_unrelated_file_rejected(self):
        with self.assertRaises(module.Rejected):
            module.verify_changes([{"filename": "README.md", "status": "added"}], self.expected)

    def test_new_submission_and_lost_acknowledgement_are_reconciled(self):
        upstream = "b" * 40
        mirror = "c" * 40
        tree = "d" * 40
        blob = "e" * 40
        self.state["baseline_fingerprint"] = "f" * 64
        self.pr["head"]["sha"] = self.sha
        state = {"mirror": mirror, "branch": False, "pr": False}

        def read(path, **kwargs):
            if path == "user" or path == f"repos/{self.fork}":
                return self.read(path, **kwargs)
            if "/pulls?" in path:
                return [self.pr] if state["pr"] else []
            if path.startswith("search/issues?"):
                return {"incomplete_results": False, "total_count": 0}
            if path == f"repos/{module.UPSTREAM}/git/ref/heads/master":
                return {"object": {"sha": upstream}}
            if path == f"repos/{self.fork}/git/ref/heads/master":
                return {"object": {"sha": state["mirror"]}}
            if path == f"repos/{self.fork}/git/ref/heads/{self.branch}":
                return {"object": {"sha": self.sha}} if state["branch"] else None
            if path.startswith(f"repos/{module.UPSTREAM}/contents/"):
                return None
            if path == f"repos/{module.UPSTREAM}/compare/{mirror}...{upstream}":
                return {"status": "ahead"}
            if path == f"repos/{module.UPSTREAM}/git/commits/{upstream}":
                return {"tree": {"sha": tree}}
            if path == f"repos/{self.fork}/git/commits/{self.sha}":
                return {"sha": self.sha, "parents": [{"sha": upstream}]}
            if path == f"repos/{module.UPSTREAM}/compare/{upstream}...{upstream}":
                return {"status": "identical"}
            if path == f"repos/{self.fork}/compare/{upstream}...{self.sha}":
                return {"total_commits": 1, "files": [
                    {"filename": name, "status": "added"} for name in self.expected]}
            return self.read(path, **kwargs)

        def write(path, data, *, method="POST"):
            self.writes.append((path, data, method))
            if path.endswith("/git/refs/heads/master"):
                self.assertEqual(method, "PATCH")
                self.assertEqual(data, {"sha": upstream, "force": False})
                state["mirror"] = upstream
                return {}
            if path.endswith("/git/blobs"):
                self.assertEqual(base64.b64decode(data["content"]), b"test\n")
                return {"sha": blob}
            if path.endswith("/git/trees"):
                self.assertEqual(data["base_tree"], tree)
                self.assertEqual(data["tree"], [
                    {"path": next(iter(self.expected)), "mode": "100644", "type": "blob", "sha": blob}])
                return {"sha": tree}
            if path.endswith("/git/commits"):
                self.assertEqual(data["parents"], [upstream])
                return {"sha": self.sha}
            if path.endswith("/git/refs"):
                self.assertEqual(data, {"ref": f"refs/heads/{self.branch}", "sha": self.sha})
                state["branch"] = True
                raise module.Rejected("github-write-unconfirmed")
            if path == f"repos/{module.UPSTREAM}/pulls":
                self.assertEqual(data["head"], f"{self.owner}:{self.branch}")
                state["pr"] = True
                raise module.Rejected("github-write-unconfirmed")
            raise AssertionError(path)

        with patch.object(module, "catalog_baseline", return_value="ready") as baseline:
            self.assertEqual(module.submit(self.owner, self.state, self.expected, read, write), 123)
            self.assertEqual(baseline.call_args.kwargs["head"], upstream)
            count = len(self.writes)
            self.assertEqual(module.submit(self.owner, self.state, self.expected, read, write), 123)
            self.assertEqual(len(self.writes), count)
        self.assertEqual(sum(path == f"repos/{module.UPSTREAM}/pulls" for path, _, _ in self.writes), 1)

    def test_branch_is_deterministic(self):
        self.assertEqual(module.branch_name(self.state["package"], self.state["version"]), self.branch)


if __name__ == "__main__":
    unittest.main()
