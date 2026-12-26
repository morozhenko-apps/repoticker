"""Release staging data must expire after one day, independently of R2/APT."""
import pathlib
import re
import unittest

WORKFLOW = pathlib.Path(__file__).resolve().parents[1] / ".github/workflows/desktop-release-candidates.yml"


class ReleaseArtifactRetention(unittest.TestCase):
    def test_given_release_when_staged_then_all_transport_artifacts_expire_after_one_day(self):
        workflow = WORKFLOW.read_text(encoding="utf-8")
        blocks = re.findall(
            r"(?m)^      - uses: actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9(?:[ \t]+#[^\n]*)?\n"
            r"        id: transfer\n"
            r"        with:\n"
            r"(?P<body>(?:          [^\n]*\n)+)",
            workflow,
        )
        self.assertEqual(len(blocks), 3, "Only expected staging uploads are allowed")
        names = set()
        for block in blocks:
            match = re.search(r"(?m)^          name: (\S+)\s*$", block)
            self.assertIsNotNone(match)
            names.add(match.group(1))
            self.assertRegex(block, r"(?m)^          retention-days: 1\s*$")
            self.assertEqual(len(re.findall(r"retention-days:", block)), 1)
        self.assertEqual(names, {
            "repoticker-linux", "repoticker-windows", "repoticker-manifest"
        })

    def test_given_release_when_finalized_then_cleanup_and_text_only_notes_follow_public_readback(self):
        workflow = WORKFLOW.read_text(encoding="utf-8")
        self.assertEqual(workflow.count("actions/download-artifact@9000827ccba6bdab643e8b6fd33ac0654aef8333"), 6)
        self.assertIn("Verify flat R2 files, signed APT and latest manifest", workflow)
        self.assertIn("needs: [validate, linux, windows, build-gate, publish]", workflow)
        self.assertIn("needs: [validate, linux, windows, build-gate, publish, github-release]", workflow)
        self.assertIn("needs: [validate, linux, windows, build-gate]", workflow)
        self.assertIn("scripts/release_manifest.py create", workflow)
        self.assertIn("scripts/release_manifest.py verify", workflow)
        self.assertIn("scripts/release_manifest.py metadata", workflow)
        self.assertIn("MANIFEST_ARTIFACT_ID: ${{ needs.build-gate.outputs.manifest_id }}", workflow)
        self.assertNotIn("/linux/*", workflow)
        self.assertNotIn("/windows/*", workflow)
        self.assertLess(workflow.index("Verify frozen manifest and exact package bytes"), workflow.index("Import signing SUBKEY"))
        self.assertIn("scripts/github_release.py validate", workflow)
        self.assertIn("scripts/github_release.py publish", workflow)
        self.assertIn("artifact-ids: ${{ needs.linux.outputs.artifact_id }}", workflow)
        self.assertIn("artifact-ids: ${{ needs.windows.outputs.artifact_id }}", workflow)
        self.assertIn("LINUX_ARTIFACT_ID: ${{ needs.linux.outputs.artifact_id }}", workflow)
        self.assertIn("WINDOWS_ARTIFACT_ID: ${{ needs.windows.outputs.artifact_id }}", workflow)
        self.assertNotIn("gh release create", workflow)
        self.assertIn("scripts/cleanup-published-artifacts.mjs", workflow)
        self.assertIn("--receipt", workflow)
        self.assertNotIn("gh release upload", workflow)
        self.assertNotIn('"$RUNNER_TEMP"/release/linux/*.deb', workflow)


    def test_public_transport_is_explicit_and_separate_from_signing(self):
        workflow = WORKFLOW.read_text(encoding="utf-8")
        before_publish, publish_and_after = workflow.split("\n  publish:\n", 1)
        self.assertNotIn("secrets.", before_publish)
        self.assertNotIn("actions/upload-artifact@", publish_and_after)
        self.assertNotIn("overwrite: true", workflow)
        self.assertEqual(workflow.count("scripts/release_manifest.py platform"), 2)
        for suffix in ("_amd64.deb", "_amd64.deb.sha256",
                       "-linux-x64.AppImage", "-linux-x64.AppImage.sha256",
                       "-linux-x64.tar.gz", "-linux-x64.tar.gz.sha256", "-1.x86_64.rpm", "-1.x86_64.rpm.sha256",
                       "-win-x64.exe", "-win-x64.exe.sha256"):
            self.assertIn(suffix, before_publish)
        self.assertEqual(before_publish.count("/part.json"), 2)
        self.assertIn("/release-manifest/manifest.json", before_publish)
        self.assertLess(workflow.index("scripts/release_manifest.py verify"),
                        workflow.index("Import signing SUBKEY"))


if __name__ == "__main__":
    unittest.main()
