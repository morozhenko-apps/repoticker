import base64
from pathlib import Path
import sys
import unittest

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

    def test_branch_is_deterministic(self):
        self.assertEqual(module.branch_name(self.state["package"], self.state["version"]), self.branch)


if __name__ == "__main__":
    unittest.main()
