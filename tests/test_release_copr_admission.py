"""Offline exact release provenance and bounded artifact transport tests."""
from copy import deepcopy
from io import BytesIO
import hashlib
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))

import copr_release_admission as admission
from copr_release_admission import PROFILES, admit, download
from public_release_manifest import BASE, registry


class CoprReleaseAdmissionTests(unittest.TestCase):
    def fixture(self, product, *, include_tar=True):
        repo, workflow = PROFILES[product]
        version, commit = "1.2.3", "a" * 40
        required, optional, _ = registry(product, version, None)
        files = [dict(platform=k[0], arch=k[1], flavor=k[2], format=k[3], url=BASE+product+"/"+v,
                      size=10, sha256="b"*64) for k,v in required.items()]
        if include_tar:
            files.append(dict(platform="linux", arch="x64", flavor="desktop", format="tar.gz",
                              url=BASE+product+"/"+optional[("linux", "x64", "desktop", "tar.gz")],
                              size=10, sha256="c"*64))
        manifest = dict(schema=2, product=product, version=version, tag="v"+version, commit=commit,
                        revision=None, published_at=None, release_notes=None, files=files)
        run = dict(id=17,status="completed",conclusion="success",event="push",path=workflow+"@refs/tags/v1.2.3",
                   head_repository={"full_name":repo},head_sha=commit,head_branch="v1.2.3")
        ref = dict(ref="refs/tags/v1.2.3",object={"type":"commit","sha":commit})
        return repo, manifest, {f"repos/{repo}/actions/runs/17":run, f"repos/{repo}/git/ref/tags/v1.2.3":ref}

    def evaluate(self, product, repo, manifest, api, rid="17"):
        return admit(product, repo, rid, api=api.__getitem__, pointer=lambda _:json.dumps(manifest).encode())

    def test_given_published_exact_tag_when_admitted_then_archive_selected(self):
        for product in PROFILES:
            for annotated in (False, True):
                with self.subTest(product=product, annotated=annotated):
                    repo, manifest, api = self.fixture(product)
                    if annotated:
                        sha="d"*40
                        api[f"repos/{repo}/git/ref/tags/v1.2.3"]["object"]={"type":"tag","sha":sha}
                        api[f"repos/{repo}/git/tags/{sha}"]={"sha":sha,"tag":"v1.2.3","object":{"type":"commit","sha":manifest["commit"]}}
                    _, state, item=self.evaluate(product,repo,manifest,api)
                    self.assertEqual(state,manifest)
                    self.assertEqual(item,manifest["files"][-1])

    def test_given_untrusted_or_unfinished_run_when_admitted_then_refuse(self):
        for product in PROFILES:
            for field,value in {"id":18,"status":"in_progress","conclusion":"failure","event":"workflow_dispatch",
                                "path":".github/workflows/other.yml","head_repository":{"full_name":"other/repo"},
                                "head_sha":"d"*40,"head_branch":"dev"}.items():
                with self.subTest(product=product,field=field):
                    repo, manifest, api=self.fixture(product)
                    api[f"repos/{repo}/actions/runs/17"][field]=value
                    with self.assertRaises(ValueError):self.evaluate(product,repo,manifest,api)

    def test_given_missing_archive_or_different_tag_when_admitted_then_refuse(self):
        for product in PROFILES:
            for label in ('no-archive','old-schema','wrong-source','wrong-tag','foreign-url','wrong-repo','invalid-id','annotated-mismatch'):
                with self.subTest(product=product,label=label):
                    repo, manifest, api=self.fixture(product,include_tar=label!='no-archive')
                    rid='17'
                    if label=='old-schema':manifest['schema']=1
                    if label=='wrong-source':api[f'repos/{repo}/git/ref/tags/v1.2.3']['object']['sha']='d'*40
                    if label=='wrong-tag':api[f'repos/{repo}/git/ref/tags/v1.2.3']['ref']='refs/tags/v0.0.1'
                    if label=='foreign-url':manifest['files'][-1]['url']='https://example.invalid/artifact'
                    if label=='wrong-repo':repo='other/repo'
                    if label=='invalid-id':rid='17/../18'
                    if label=='annotated-mismatch':
                        sha='c'*40
                        api[f'repos/{repo}/git/ref/tags/v1.2.3']['object']={'type':'tag','sha':sha}
                        api[f'repos/{repo}/git/tags/{sha}']={'sha':sha,'tag':'v1.2.2','object':{'type':'commit','sha':manifest['commit']}}
                    with self.assertRaises(ValueError):self.evaluate(product,repo,manifest,api,rid)

    def test_given_only_the_recovered_published_run_when_admitted_then_exact_proof_is_required(self):
        repo, original, api = self.fixture("RepoTicker")
        run = api.pop(f"repos/{repo}/actions/runs/17")
        api.pop(f"repos/{repo}/git/ref/tags/v1.2.3")
        run.update(id=int(admission.RECOVERED_RUN), conclusion="failure",
                   run_attempt=admission.RECOVERED_ATTEMPT, head_sha=admission.RECOVERED_COMMIT,
                   head_branch=admission.RECOVERED_TAG)
        original.update(version="1.2.0", tag=admission.RECOVERED_TAG, commit=admission.RECOVERED_COMMIT)
        for item in original["files"]:
            item["url"] = item["url"].replace("1.2.3", "1.2.0")
        endpoint = f"repos/{repo}/actions/runs/{admission.RECOVERED_RUN}"
        jobs_endpoint = f"{endpoint}/attempts/{admission.RECOVERED_ATTEMPT}/jobs?per_page=100"
        artifacts_endpoint = f"{endpoint}/artifacts?per_page=100"
        metadata_endpoint = f"repos/{repo}/releases/tags/{admission.RECOVERED_TAG}"
        jobs = [dict(id=i, name=name, status="completed", conclusion=result,
                     run_id=int(admission.RECOVERED_RUN), run_attempt=admission.RECOVERED_ATTEMPT,
                     head_sha=admission.RECOVERED_COMMIT)
                for i, (name,result) in enumerate(admission.RECOVERED_JOBS.items(), 1)]
        api[endpoint] = run
        api[jobs_endpoint] = dict(total_count=len(jobs), jobs=jobs)
        api[artifacts_endpoint] = dict(total_count=0, artifacts=[])
        api[metadata_endpoint] = dict(tag_name=admission.RECOVERED_TAG, draft=False, prerelease=False, assets=[])
        api[f"repos/{repo}/git/ref/tags/{admission.RECOVERED_TAG}"] = {
            "ref": "refs/tags/" + admission.RECOVERED_TAG,
            "object": {"type": "commit", "sha": admission.RECOVERED_COMMIT}}
        digest = hashlib.sha256(json.dumps(original).encode()).hexdigest()
        with patch.object(admission, "RECOVERED_POINTER_SHA", digest):
            _, state, item = self.evaluate("RepoTicker", repo, original, api, admission.RECOVERED_RUN)
            self.assertEqual(state, original)
            self.assertEqual(item["format"], "tar.gz")
            scenarios = [
                ("attempt", lambda a: a[endpoint].update(run_attempt=3)),
                ("other-failure", lambda a: a[jobs_endpoint]["jobs"][0].update(conclusion="failure")),
                ("missing-job", lambda a: a[jobs_endpoint]["jobs"].pop()),
                ("duplicate-job", lambda a: a[jobs_endpoint]["jobs"].__setitem__(1, a[jobs_endpoint]["jobs"][0])),
                ("wrong-job-attempt", lambda a: a[jobs_endpoint]["jobs"][0].update(run_attempt=1)),
                ("wrong-job-source", lambda a: a[jobs_endpoint]["jobs"][0].update(head_sha="f"*40)),
                ("wrong-job-run", lambda a: a[jobs_endpoint]["jobs"][0].update(run_id=17)),
                ("unknown-job", lambda a: a[jobs_endpoint]["jobs"][0].update(name="other")),
                ("partial-cleanup", lambda a: a[artifacts_endpoint].update(total_count=1, artifacts=[{"id":1}])),
                ("unpublished-metadata", lambda a: a[metadata_endpoint].update(draft=True)),
                ("unexpected-binary", lambda a: a[metadata_endpoint].update(assets=[{"id":1}])),
            ]
            for name, mutate in scenarios:
                with self.subTest(name=name):
                    corrupt = deepcopy(api)
                    mutate(corrupt)
                    with self.assertRaises(ValueError):
                        self.evaluate("RepoTicker",repo,original,corrupt,admission.RECOVERED_RUN)
            changed = deepcopy(original)
            changed["files"][-1]["sha256"] = "e"*64
            with self.assertRaises(ValueError):
                self.evaluate("RepoTicker",repo,changed,api,admission.RECOVERED_RUN)

    def test_given_exact_bytes_when_download_then_validate_and_never_overwrite(self):
        data=b'tested artifact'
        descriptor={'url':BASE+'RepoTicker/linux/RepoTicker-1.2.3-linux-x64.tar.gz',
                    'size':len(data),'sha256':hashlib.sha256(data).hexdigest()}
        with tempfile.TemporaryDirectory() as temp:
            path=Path(temp)/descriptor['url'].rsplit('/',1)[-1]
            download(descriptor,path,open_stream=lambda _:BytesIO(data))
            self.assertEqual(path.read_bytes(),data)
            with self.assertRaises(FileExistsError):download(descriptor,path,open_stream=lambda _:BytesIO(data))
            self.assertEqual(path.read_bytes(),data)
        for label,actual in [('short',data[:-1]),('long',data+b'x'),('tamper',b'x'+data[1:])]:
            with self.subTest(label=label),tempfile.TemporaryDirectory() as temp:
                path=Path(temp)/descriptor['url'].rsplit('/',1)[-1]
                with self.assertRaises(ValueError):download(descriptor,path,open_stream=lambda _:BytesIO(actual))


class ProductWorkflowContract(unittest.TestCase):
    def test_given_manual_preparation_when_workflow_parsed_then_no_provider_write(self):
        import yaml
        root = Path(__file__).resolve().parents[1]
        workflow = yaml.load((root / '.github/workflows/copr-release.yml').read_text(), Loader=yaml.BaseLoader)
        self.assertEqual(set(workflow['on']), {'workflow_dispatch', 'workflow_run'})
        self.assertEqual(workflow['permissions'], {'contents':'read','actions':'read'})
        self.assertEqual(set(workflow['jobs']), {'prepare','submit-first','status','verify-published','prepare-update','submit-update','verify-update','reconcile-source','reconcile-native'})
        job = workflow['jobs']['prepare']
        self.assertNotIn('environment', job)
        self.assertNotIn('secrets.', str(job))
        self.assertNotIn('secrets.', str(workflow['jobs']['status']))
        self.assertIn("github.event_name == 'workflow_dispatch'", job['if'])
        self.assertIn('!inputs.catch_up_update', job['if'])
        steps = job['steps']
        admit_step = next(step for step in steps if 'copr_release_admission.py' in step.get('run',''))
        self.assertIn('--product RepoTicker', admit_step['run'])
        self.assertIn('--run-id "$RELEASE_RUN_ID"', admit_step['run'])
        self.assertEqual(admit_step['env']['GH_TOKEN'], '${{ github.token }}')
        upload = next(step['with'] for step in steps if step.get('uses','').startswith('actions/upload-artifact@'))
        self.assertEqual(upload['retention-days'], '1')
        self.assertEqual(upload['if-no-files-found'], 'error')
        self.assertEqual(len(upload['path'].splitlines()), 3)
        submit = workflow['jobs']['submit-first']
        self.assertEqual(submit['environment'], 'copr-release')
        for required in ('inputs.submit_first', "refs/heads/main", 'vars.COPR_SUBMISSION_ENABLED'):
            self.assertIn(required, submit['if'])
        self.assertEqual(workflow['on']['workflow_dispatch']['inputs']['submit_first']['default'], 'false')
        self.assertIn('needs.prepare.outputs.artifact_id', str(submit))
        self.assertIn('needs.prepare.outputs.srpm_sha256', str(submit))
        self.assertIn('scripts/copr_first_provider.py first-submit', str(submit))
        self.assertIn('COPR_LOGIN', str(submit));self.assertIn('COPR_TOKEN', str(submit))
        self.assertIn('scripts/copr_first_provider.py status', str(workflow['jobs']['status']))
        self.assertIn('COPR first submission is not enabled', str(job))
        verify = workflow['jobs']['verify-published']
        self.assertNotIn('environment', verify)
        self.assertNotIn('secrets.', str(verify))
        self.assertIn("inputs.verify_build_id == ''", job['if'])
        self.assertIn("inputs.verify_build_id == ''", submit['if'])
        self.assertIn("inputs.verify_build_id != ''", verify['if'])
        self.assertIn('"$SUBMIT_FIRST" == false', str(verify))
        self.assertIn('verify-source', str(verify))
        self.assertIn('copr_native_acceptance.sh', str(verify))
