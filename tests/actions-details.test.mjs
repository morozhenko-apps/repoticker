import { test } from "node:test";
import assert from "node:assert/strict";
import { actionsDetailsModel, actionsJobUrl, projectJobDetails, MAX_JOB_DETAILS } from "../apps/desktop/ui/actions-details.mjs";
import { detailText, detailTranslationKeys } from "../apps/desktop/ui/actions-details-i18n.mjs";
import { LOCALE_ROSTER } from "../apps/desktop/ui/locale-catalog.mjs";
import { collectRunnerState } from "../apps/desktop/ui/runner-collector.mjs";
import { retainMonitorPresentation, invalidateMetricGroup, mergeMetricGroup, startGithubMonitoring } from "../apps/desktop/ui/github-monitor.mjs";
import { cardWindowHeight, nextCardView } from "../apps/desktop/ui/view.mjs";

const checked = "2026-10-20T12:30:00Z";
const running = { id: 20, name: "compile", status: "in_progress", runner_id: 7, labels: ["self-hosted"], detail: {
  run_id: 10, workflow_name: "CI", head_branch: "dev", runner_name: "worker", started_at: "2026-10-20T12:28:00Z", current_step: "test" }, html_url: "https://evil.invalid" };
const queued = { id: 21, name: "check", status: "queued", runner_id: null, labels: ["ubuntu-latest"] };
const waiting = { id: 22, name: "approval", status: "waiting", runner_id: null, labels: ["custom"] };
const state = () => ({ scope: { organization: "example", repositories: ["example/project"] },
  runners: [{ id: 7, name: "worker", status: "online", busy: true, labels: ["self-hosted"] }, { id: 8, name: "spare", status: "online", busy: false, labels: [] }],
  runningJobs: [running], queuedJobs: [queued], waitingJobs: [waiting], counts: { running: 1, queued: 1, waiting: 1, busy: 1 },
  coverage: { jobs: true, runners: true }, checkedAtTasks: checked, checkedAtRunners: checked,
  detailJobs: [running, queued, waiting].map(job => projectJobDetails(job, "example/project", 10)) });

test("GivenAuthorizedRun_WhenProjecting_ThenDetailsAndLinkAreScopedAndBounded", () => {
  const model = actionsDetailsModel(state());
  assert.deepEqual(model.runners.map(x => [x.status, x.assigned]), [["busy", 1], ["idle", 0]]);
  assert.deepEqual(model.groups.running[0], { id: 20, name: "compile", repository: "example/project", workflow: "CI", branch: "dev", step: "test", elapsed: 120, labels: ["self-hosted"], lane: "selfHosted", runner: "worker", assignment: "assigned", url: "https://github.com/example/project/actions/runs/10/job/20" });
  assert.equal(model.groups.queued[0].lane, "githubHosted");
  assert.equal(model.groups.queued[0].assignment, "unassigned");
  assert.equal(model.groups.waiting[0].lane, "unknown");
  assert.equal(model.groups.waiting[0].elapsed, null);
  assert.doesNotMatch(JSON.stringify(model), /evil\.invalid/);
});

test("GivenMalformedOrCrossScopeMetadata_WhenProjecting_ThenUnknownNeverLink", () => {
  for (const [repository, runId, jobId] of [["other/../p", 10, 20], ["example/p?x=1", 10, 20], ["example/project", 0, 20], ["example/project", 10, Number.MAX_SAFE_INTEGER+1]]) assert.equal(actionsJobUrl(repository, runId, jobId), null);
  assert.equal(projectJobDetails({ ...running, detail: { run_id: 11 } }, "example/project", 10), null);
  const bad = projectJobDetails({ ...running, detail: { run_id: 10, workflow_name: "x".repeat(513), head_branch: "bad\u202e", started_at: "2026-02-31T12:00:00Z" } }, "example/project", 10);
  assert.equal(bad.workflow, null); assert.equal(bad.branch, null); assert.equal(bad.startedAt, null);
  const old = state(); old.detailJobs[0].repository = "other/project";
  assert.equal(actionsDetailsModel(old).groups.running[0].url, null);
  const conflict = state(); conflict.detailJobs.push({ ...conflict.detailJobs[0], runId: 99 });
  assert.equal(actionsDetailsModel(conflict).groups.running[0].url, null);
});

test("GivenPartialStaleOrTruncatedObservation_WhenProjecting_ThenCoverageIsExplicit", () => {
  const partial = { ...state(), coverage: { jobs: false, runners: true }, checkedAtTasks: null, staleRunners: true, detailJobsTruncated: true };
  const model = actionsDetailsModel(partial);
  assert.equal(model.jobCoverage, false); assert.equal(model.staleRunners, true); assert.equal(model.truncated, true);
  assert.equal(model.runners[0].assigned, null); assert.equal(model.groups.running[0].elapsed, null);
  assert.equal(actionsDetailsModel(null), null);
  const many = { ...state(), runningJobs: Array.from({ length: MAX_JOB_DETAILS+1 }, (_, index) => ({ id: index+1, status: "in_progress" })), queuedJobs: [], waitingJobs: [] };
  assert.equal(actionsDetailsModel(many).groups.running.length, MAX_JOB_DETAILS);
  assert.equal(actionsDetailsModel(many).truncated, true);
});

test("GivenTargetedRefreshAndScopeChange_WhenPresentationMerged_ThenDetailsFollowJobCoverage", () => {
  const prior = state();
  const runnerRefresh = { ...state(), detailJobs: [], detailJobsTruncated: false };
  assert.deepEqual(mergeMetricGroup(prior, runnerRefresh, "runners").detailJobs, prior.detailJobs);
  assert.deepEqual(invalidateMetricGroup(prior, "tasks").detailJobs, []);
  const changed = { ...runnerRefresh, scope: { organization: "other", repositories: ["other/project"] } };
  assert.deepEqual(retainMonitorPresentation(prior, changed, "runners", "network").detailJobs, []);
  const stale = retainMonitorPresentation(prior, null, "tasks", "network");
  assert.equal(stale.staleTasks, true); assert.deepEqual(stale.detailJobs, prior.detailJobs);
});

test("GivenScopedRunPages_WhenCollecting_ThenMismatchedRunRejectedAndCorrectLinksPreserved", async () => {
  const get = async path => path.includes("/orgs/") ? { runners: [] } : path.includes("/jobs?") ? { jobs: [running, { ...queued, detail: { run_id: 999 } }, waiting] } : { workflow_runs: path.includes("status=in_progress") ? [{ id: 10 }] : [] };
  const got = await collectRunnerState({ org: "example", repositories: ["example/project"], get, now: () => checked });
  assert.equal(got.coverage.jobs, false);
  assert.deepEqual(got.detailJobs.map(x => x.id), [20, 22]);
  assert.equal(got.runningJobs[0].detail, undefined);
  assert.equal(actionsDetailsModel(got).groups.running[0].url, "https://github.com/example/project/actions/runs/10/job/20");
});

test("GivenDetailDrawer_WhenLocalized_ThenAllLabelsPresentAndHeightBounded", () => {
  for (const locale of LOCALE_ROSTER) for (const key of detailTranslationKeys) assert.ok(detailText(locale.code, key).trim());
  assert.equal(detailText("ru", "title"), "Детали Actions");
  assert.equal(nextCardView("repos", "actions"), "actions");
  assert.equal(nextCardView("actions", "actions"), "compact");
  assert.equal(cardWindowHeight("actions"), 490);
});

test("GivenMainDetailCallback_WhenPublishingAndScopeChanged_ThenNoDetailMetadataCrossesHoverIPC", async () => {
  const writes = [], views = [], handlers = new Map();
  let connected = true;
  const invoke = async (name, args) => {
    if (name === "github_auth_status") return { connected };
    if (name === "get_monitor_selection") return { github_monitor_org: "example", github_monitor_repositories: [] };
    if (name === "github_monitor_publish") { writes.push(args); return; }
    if (name === "relay_connection_status") return "disabled";
    throw Error("unused");
  };
  startGithubMonitoring({ invoke, event: { listen: (name, cb) => handlers.set(name, cb) },
    schedule: () => {}, collect: async () => ({ state: state(), repositoryCount: 1, reason: null }),
    onDetailPresentation: (value, message) => views.push([value, message]) });
  await new Promise(resolve => setImmediate(resolve));
  assert.ok(views.at(-1)[0].detailJobs.length);
  assert.equal(writes.at(-1).runnerState.detailJobs, undefined);
  assert.equal(writes.at(-1).runnerState.detailJobsTruncated, undefined);
  connected = false;
  handlers.get("repoticker-github-auth")({ payload: { status: "disconnected" } });
  assert.equal(views.at(-1)[0], null);
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(views.at(-1)[0], null);
});

test("GivenDetailView_WhenRendered_ThenTextLinksAndFocusUseOnlyValidatedModel", async () => {
  const { renderActionsDetails } = await import("../apps/desktop/ui/actions-details-view.mjs");
  const document = { activeElement: null };
  class Element {
    constructor(tag) { this.tag = tag; this.children = []; this.textContent = ""; this.dataset = {}; this.ownerDocument = document; this.scrollTop = 13; }
    append(value) { this.children.push(value); }
    replaceChildren() { this.children = []; }
    addEventListener(name, callback) { this[name] = callback; }
    focus() { document.activeElement = this; }
  }
  document.createElement = tag => new Element(tag);
  const root = new Element("div");
  const opened = [];
  const current = state(); current.detailJobs[0].name = "<img src=x onerror=alert(1)>";
  const find = (element, predicate) => [element, ...element.children.flatMap(child => find(child, predicate))].filter(predicate);
  renderActionsDetails(root, current, null, "ru", url => opened.push(url));
  assert.equal(find(root, element => element.tag === "img").length, 0);
  assert.ok(find(root, element => element.textContent === "<img src=x onerror=alert(1)>").length);
  const first = find(root, element => element.tag === "button")[0];
  assert.equal(first.textContent, "Открыть на GitHub");
  first.focus(); first.click();
  assert.deepEqual(opened, ["https://github.com/example/project/actions/runs/10/job/20"]);
  root.scrollTop = 48;
  renderActionsDetails(root, current, null, "ru", url => opened.push(url));
  assert.equal(document.activeElement.dataset.actionsUrl, first.dataset.actionsUrl);
  assert.equal(root.scrollTop, 48);
  renderActionsDetails(root, null, null, "ru", () => assert.fail("must not link disconnected jobs"));
  assert.equal(find(root, element => element.tag === "button").length, 0);
});

test("GivenInconsistentProviderTotals_WhenPageEnds_ThenCoverageRemainsUnknown", async () => {
  for (const reported of [null, -1, 2, "1"]) {
    const got = await collectRunnerState({ org: "example", repositories: ["example/project"], now: () => checked,
      get: async path => path.includes("/orgs/") ? { runners: [], total_count: 0 } : path.includes("/jobs?") ? { jobs: [running], total_count: reported } : { workflow_runs: path.includes("status=in_progress") ? [{ id: 10 }] : [], total_count: path.includes("status=in_progress") ? 1 : 0 } });
    assert.equal(got.coverage.jobs, false, `reported ${reported}`);
    assert.equal(got.counts.running, null);
    assert.equal(actionsDetailsModel(got).groups.running[0].url, "https://github.com/example/project/actions/runs/10/job/20");
  }
  const active = state(); active.runningJobs = [{ ...running, runner_id: null }];
  assert.equal(actionsDetailsModel(active).groups.running[0].assignment, "unknown");
});
