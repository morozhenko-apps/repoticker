"""Native DEB gate cannot be bypassed or moved after candidate transport."""
from pathlib import Path
import unittest


class DebianCandidateWorkflow(unittest.TestCase):
    def test_native_transaction_is_required_after_integrity_before_upload(self):
        workflow = (Path(__file__).resolve().parents[1] /
                    ".github/workflows/desktop-acceptance-candidates.yml").read_text()
        integrity = workflow.index("id: package_integrity")
        start = workflow.index("name: Native DEB transaction acceptance (Ubuntu)")
        rpm = workflow.index("name: Native RPM transaction acceptance", start)
        upload = workflow.index("uses: actions/upload-artifact", rpm)
        self.assertLess(integrity, start)
        self.assertLess(start, rpm)
        self.assertLess(rpm, upload)
        block = workflow[start:rpm]
        self.assertIn('bash scripts/deb_native_acceptance.sh repoticker "$VERSION" "$OUT" "$prior_file" "$PRIOR_VERSION" "$PRIOR_SHA"', block)
        self.assertNotIn("continue-on-error", block)
        self.assertNotIn("if:", block)
        self.assertNotIn("|| true", block)
        self.assertIn("PRIOR_VERSION=1.1.0", block)
        self.assertIn("PRIOR_SHA=54d1cf7d9843ce7abb93b2f697f357755dd3247fbbbc4e554b8ff094e90343a0", block)
        self.assertIn("https://download.morozhenko.com/dist/RepoTicker/linux/", block)
