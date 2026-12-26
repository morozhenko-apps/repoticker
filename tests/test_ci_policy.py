"""CI structure plus real Git and actual Bash admission; no product mocks."""
from pathlib import Path
import os
import importlib.util
import subprocess
import tempfile
import unittest
import yaml

ROOT = Path(__file__).resolve().parents[1]
SPEC = {'workflow': 'preflight.yml', 'gate': 'preflight', 'gate_name': 'Preflight result', 'workers': ['format_and_core', 'ui', 'desktop'], 'results': {'CORE_RESULT': 'format_and_core', 'UI_RESULT': 'ui', 'DESKTOP_RESULT': 'desktop'}, 'budgets': {'scope': 5, 'format_and_core': 20, 'ui': 10, 'desktop': 20, 'preflight': 5}, 'caches': 2, 'once': ['cargo test --locked -p repoticker-core', 'cargo test --locked -p repoticker --bin repoticker', 'cargo check --locked -p repoticker --no-default-features --features snap-portal', 'cargo test --locked -p repoticker --no-default-features --features snap-portal snap_portal::tests', "unittest discover -s tests -p 'test_release_*.py'"]}
WRITER = "${{ github.ref == 'refs/heads/dev' && github.event_name != 'pull_request' }}"
CACHE = 'Swatinem/rust-cache@d1527c8f67ef9af357290475d4af4b0fab8f12e0'

def workflow(name):
    return yaml.load((ROOT / '.github/workflows' / name).read_text(), Loader=yaml.BaseLoader)

class CIPolicyTests(unittest.TestCase):
    def setUp(self):
        self.doc = workflow(SPEC['workflow'])
        self.gate = self.doc['jobs'][SPEC['gate']]

    def test_GivenOrdinaryJobs_WhenParsed_ThenBudgetsDAGAndTrustRemainStrict(self):
        self.assertEqual(self.doc['permissions'], {'contents': 'read'})
        self.assertEqual(self.doc['jobs']['scope']['permissions'], {'contents': 'read', 'actions': 'read', 'pull-requests': 'read'})
        self.assertEqual(set(self.doc['jobs']), set(SPEC['budgets']))
        self.assertEqual(self.doc['concurrency']['cancel-in-progress'], 'true')
        self.assertNotIn('paths', self.doc['on']['pull_request'])
        for name, budget in SPEC['budgets'].items():
            job = self.doc['jobs'][name]
            self.assertEqual(job['timeout-minutes'], str(budget), name)
            self.assertNotIn('environment', job)
            self.assertNotIn('continue-on-error', job)
            for step in job.get('steps', []):
                self.assertNotIn('continue-on-error', step)
                if step.get('uses', '').startswith('actions/checkout@'):
                    self.assertEqual(step['with']['persist-credentials'], 'false')
            if name in SPEC['workers']:
                self.assertEqual(job['needs'], 'scope')
                self.assertEqual(job['if'], "needs.scope.outputs.required == 'true'")
        self.assertEqual(self.gate['name'], SPEC['gate_name'])
        self.assertEqual(self.gate['if'], 'always()')
        self.assertEqual(self.gate['needs'], ['scope', *SPEC['workers']])
        expected = {'SCOPE_RESULT':'${{ needs.scope.result }}', 'REQUIRED':'${{ needs.scope.outputs.required }}'}
        expected.update({key:'${{ needs.' + job + '.result }}' for key,job in SPEC['results'].items()})
        self.assertEqual(self.gate['env'], expected)
        self.assertNotIn('${{ secrets.', str(self.doc))

    def test_GivenCachesAndCommands_WhenParsed_ThenOnlyTrustedWritersAndOneStablePassRemain(self):
        caches = [s['with'] for j in self.doc['jobs'].values() for s in j.get('steps', []) if s.get('uses') == CACHE]
        self.assertEqual(len(caches), SPEC['caches'])
        self.assertEqual(len({c['shared-key'] for c in caches}), len(caches))
        for cache in caches:
            self.assertEqual(cache['save-if'], WRITER)
        commands = '\n'.join(s.get('run','') for j in self.doc['jobs'].values() for s in j.get('steps', []))
        self.assertNotIn('seq 1 10', commands)
        self.assertNotIn('continue-on-error', commands)
        for command in SPEC['once']:
            self.assertEqual(commands.count(command), 1, command)
        for line in commands.splitlines():
            if any('cargo ' + verb in line for verb in ('test ', 'check ', 'clippy ')):
                self.assertIn('--locked', line)

    def test_GivenAllWorkflows_WhenParsed_ThenExternalActionsAndBuildToolsArePinned(self):
        for path in sorted((ROOT / '.github/workflows').glob('*.yml')):
            doc = workflow(path.name)
            for job in doc['jobs'].values():
                steps = [job, *job.get('steps', [])]
                for step in steps:
                    use = step.get('uses', '')
                    with self.subTest(workflow=path.name, action=use):
                        if use and not use.startswith('./'):
                            self.assertRegex(use, r'@[0-9a-f]{40}$')
                        if use.startswith('dtolnay/rust-toolchain@'):
                            self.assertEqual(step['with']['toolchain'], '1.100.1')
                        if use.startswith('actions/setup-node@'):
                            self.assertEqual(step['with']['node-version'], '26.13.0')
                        for line in step.get('run', '').splitlines():
                            self.assertNotIn('cargo install tauri-cli', line)
                            self.assertNotIn('npx --yes wrangler', line)

    def test_GivenRelayLockCandidate_WhenFormattingRuns_ThenRustfmtIsInstalled(self):
        job = workflow('relay-lock-candidate.yml')['jobs']['resolve']
        tools = [s for s in job['steps']
                 if s.get('uses', '').startswith('dtolnay/rust-toolchain@')]
        self.assertEqual(len(tools), 1)
        self.assertIn('rustfmt', tools[0]['with']['components'].split(','))
        self.assertTrue(any('cargo fmt --all' in s.get('run', '')
                            for s in job['steps']))

    def run_gate(self, values):
        self.assertEqual(len(self.gate['steps']), 1)
        return subprocess.run(['bash','-c',self.gate['steps'][0]['run']], env={**os.environ,**values},
                              capture_output=True, text=True, timeout=10).returncode

    def test_GivenDependencyOutcomes_WhenAdmissionRuns_ThenOnlyExactApplicableEvidencePasses(self):
        keys = list(SPEC['results'])
        for required, expected in (('true','success'), ('false','skipped')):
            values = dict(SCOPE_RESULT='success', REQUIRED=required, **dict.fromkeys(keys,expected))
            self.assertEqual(self.run_gate(values), 0)
            for key in keys:
                for result in ('success','failure','cancelled','skipped',''):
                    if result == expected: continue
                    with self.subTest(required=required,key=key,result=result):
                        self.assertNotEqual(self.run_gate({**values,key:result}),0)
        for result,required in (('failure','true'),('cancelled','true'),('skipped','false'),('','true'),('success',''),('success','unknown')):
            self.assertNotEqual(self.run_gate(dict(SCOPE_RESULT=result, REQUIRED=required, **dict.fromkeys(keys,'success'))),0)

    def exercise(self, paths, operation='add', event='pull_request'):
        with tempfile.TemporaryDirectory(prefix='ci-scope-') as temp:
            root=Path(temp)
            def git(*args):
                return subprocess.check_output(['git','-c','commit.gpgsign=false','-c','core.hooksPath=/dev/null',
                    '-c','user.name=Fixture','-c','user.email=fixture@invalid.example',*args],cwd=root,stderr=subprocess.DEVNULL,text=True)
            git('init','-q','-b','base')
            (root/'initial').write_text('base\n')
            if operation in ('rename','delete'):
                p=root/paths[0];p.parent.mkdir(parents=True,exist_ok=True);p.write_text('fixture\n'*20)
            git('add','-A');git('commit','-qm','base')
            if event=='pull_request':
                git('checkout','-qb','changes')
                if operation=='add':
                    for name in paths:
                        p=root/name;p.parent.mkdir(parents=True,exist_ok=True);p.write_text('changed\n')
                elif operation=='rename':
                    (root/paths[1]).parent.mkdir(parents=True,exist_ok=True);git('mv',*paths)
                elif operation=='delete': (root/paths[0]).unlink()
                git('add','-A');git('commit','--allow-empty','-qm','change')
                git('checkout','-q','base');git('merge','--no-ff','-qm','merge','changes')
            output=root/'output'
            run=subprocess.run(['bash',str(ROOT/'scripts/ci-pr-scope.sh')],cwd=root,
                env={**os.environ,'GITHUB_EVENT_NAME':'pull_request' if event=='unmerged' else event,'GITHUB_OUTPUT':str(output)},
                capture_output=True,text=True)
            return run.returncode,output.read_text() if output.exists() else ''

    def test_GivenRealGitChanges_WhenClassified_ThenOnlyKnownProseSkipsAndBothRenameSidesCount(self):
        cases=[(['README.md','docs/guide.md'],'add',False),(['docs/config.json'],'add',True),
          (['docs/prototypes/bus.conf'],'add',True),(['apps/desktop/ui/README.md'],'add',True),
          (['scripts/helper.py'],'add',True),(['.unknown'],'add',True),(['other.md'],'add',True),
          (['src/line\nname.rs'],'add',True),(['docs/a.md','src/a.rs'],'add',True),
          (['src/a.rs','docs/a.md'],'rename',True),(['docs/a.md','src/a.rs'],'rename',True),
          (['docs/old.md','docs/new.md'],'rename',False),(['src/a.rs'],'delete',True),(['docs/a.md'],'delete',False)]
        for paths,operation,required in cases:
            with self.subTest(paths=paths,operation=operation):
                code,output=self.exercise(paths,operation)
                self.assertEqual(code,0)
                self.assertEqual(output,'required='+str(required).lower()+'\n')

    def test_GivenMissingMetadataOrExplicitDispatch_WhenClassified_ThenNoFalseSkipIsProduced(self):
        for event in ('push','workflow_dispatch'):
            self.assertEqual(self.exercise([],event=event),(0,'required=true\n'))
        for event in ('schedule','unmerged','pull_request',''):
            self.assertNotEqual(self.exercise([],event=event)[0],0)
        env={**os.environ,'GITHUB_EVENT_NAME':'workflow_dispatch'};env.pop('GITHUB_OUTPUT',None)
        run=subprocess.run(['bash',str(ROOT/'scripts/ci-pr-scope.sh')],env=env,capture_output=True,text=True)
        self.assertNotEqual(run.returncode,0)

    def test_GivenManualStableGate_WhenParsed_ThenOnePassAndTrustedBoundariesRemain(self):
        doc=workflow('strict.yml')
        self.assertEqual(set(doc['on']),{'workflow_dispatch'})
        self.assertEqual(doc['permissions'],{'contents':'read'})
        job=doc['jobs']['stable_core_and_ui']
        self.assertEqual(job['timeout-minutes'],'20')
        body='\n'.join(step.get('run','') for step in job['steps'])
        for command in ('cargo test --locked -p repoticker-core','node --test tests/*.test.mjs',"unittest discover -s tests -p 'test_release_*.py'", "unittest discover -s tests -p 'test_ci_policy.py'"):
            self.assertEqual(body.count(command),1)
        self.assertNotIn('seq 1 10',body)
        for step in job['steps']:
            if step.get('uses','').startswith('actions/checkout@'):
                self.assertEqual(step['with']['persist-credentials'],'false')
            if step.get('uses')==CACHE:
                self.assertEqual(step['with']['save-if'],WRITER)


class PreflightReuseTests(unittest.TestCase):
    def test_exact_merge_and_fallback_matrix(self):
        spec = importlib.util.spec_from_file_location('ci_pr_reuse', ROOT/'scripts/ci_pr_reuse.py')
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        before, head, after, tested, tree = [c*40 for c in 'abcde']
        repo = 'example/app'
        merge_time = '2026-01-01T10:00:00Z'
        done_time = '2026-01-01T09:59:00Z'
        for case in ('exact', 'direct', 'different_tree', 'different_base', 'fork',
                     'failed', 'skipped', 'late', 'missing_marker', 'wrong_parent',
                     'missing_job', 'ambiguous', 'denied', 'manual'):
            with self.subTest(case=case):
                pr = {'state':'closed', 'number':42, 'merge_commit_sha':after,
                      'merged_at':merge_time,
                      'base':{'ref':'dev','sha':before,'repo':{'full_name':repo}},
                      'head':{'ref':'feature','sha':head,'repo':{'full_name':repo}}}
                run = {'id':8,'run_attempt':1,'event':'pull_request','status':'completed',
                       'conclusion':'success','head_sha':head,'head_branch':'feature',
                       'created_at':done_time,'display_title':f'preflight-pr-v1:42:{tested}'}
                merge = {'sha':tested,'tree':{'sha':tree},'parents':[{'sha':before},{'sha':head}]}
                target = {'sha':after,'tree':{'sha':tree}}
                jobs = [{'name':name,'status':'completed','conclusion':'success',
                         'completed_at':done_time} for name in sorted(module.JOBS)]
                prs = [pr]
                if case == 'direct': prs = []
                if case == 'different_tree': target['tree']['sha'] = 'f'*40
                if case == 'different_base': pr['base']['sha'] = 'f'*40
                if case == 'fork': pr['head']['repo']['full_name'] = 'other/app'
                if case == 'failed': run['conclusion'] = 'failure'
                if case == 'skipped': jobs[0]['conclusion'] = 'skipped'
                if case == 'late': jobs[0]['completed_at'] = '2026-01-01T10:01:00Z'
                if case == 'missing_marker': run['display_title'] = 'ordinary PR'
                if case == 'wrong_parent': merge['parents'][0]['sha'] = 'f'*40
                if case == 'missing_job': jobs.pop()
                if case == 'ambiguous': prs.append(dict(pr,number=43))
                if case == 'manual': run['event'] = 'workflow_dispatch'
                def read(path):
                    if case == 'denied': raise PermissionError()
                    if '/pulls?' in path: return prs
                    if '/workflows/' in path: return {'workflow_runs':[run]}
                    if path.endswith(after): return target
                    if path.endswith(tested): return merge
                    if '/attempts/1/jobs?' in path: return {'total_count':len(jobs),'jobs':jobs}
                    raise AssertionError('Unexpected API request')
                self.assertEqual(module.verified_pr_preflight(read,repo,'dev',before,after),
                                 case == 'exact')

    def test_no_network_for_manual_or_pr_events(self):
        for event in ('workflow_dispatch', 'pull_request'):
            proc = subprocess.run(['python3',str(ROOT/'scripts/ci_pr_reuse.py')],
                                  env={**os.environ,'GITHUB_EVENT_NAME':event},
                                  capture_output=True,text=True,timeout=5)
            self.assertEqual(proc.returncode,1)
            self.assertEqual(proc.stdout,'')

if __name__=='__main__': unittest.main()
