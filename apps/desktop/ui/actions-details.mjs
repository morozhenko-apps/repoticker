import { classifyJobLane } from "./runner-state.mjs";

export const MAX_JOB_DETAILS = 500;
export const MAX_RUNNER_DETAILS = 500;
const SAFE_NAME = /^[a-zA-Z0-9_.-]{1,100}$/;
const idValid = value => Number.isSafeInteger(value) && value > 0;
const safeName = name => typeof name === "string" && SAFE_NAME.test(name) && name !== "." && name !== "..";
const safeRepository = value => typeof value === "string" && value.split("/").length === 2 && value.split("/").every(safeName);
const text = value => typeof value === "string" && value.trim() && value.length <= 512 && !/[\x00-\x1f\x7f-\x9f\u202a-\u202e\u2066-\u2069]/u.test(value) ? value : null;
function timestamp(value) {
  if (typeof value !== "string" || !/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$/.test(value)) return null;
  const parsed = Date.parse(value);
  return Number.isFinite(parsed) && new Date(parsed).toISOString().replace(".000Z", "Z") === value ? value : null;
}
function labels(value) {
  if (!Array.isArray(value) || value.length > 100) return null;
  const normalized = value.map(label => text(typeof label === "string" ? label : label?.name));
  return normalized.every(Boolean) ? [...new Set(normalized)] : null;
}
export function actionsJobUrl(repository, runId, jobId) {
  return safeRepository(repository) && idValid(runId) && idValid(jobId)
    ? `https://github.com/${repository}/actions/runs/${runId}/job/${jobId}` : null;
}

// Repository and run identity come from the already-scope-checked REST request,
// never a provider-supplied link. This record never crosses the hover cache.
export function projectJobDetails(job, repository, runId) {
  if (!idValid(job?.id) || !safeRepository(repository) || !idValid(runId) ||
      (job.detail?.run_id != null && job.detail.run_id !== runId)) return null;
  return {
    id: job.id, repository, runId, name: text(job.name),
    workflow: text(job.detail?.workflow_name), branch: text(job.detail?.head_branch),
    runnerName: text(job.detail?.runner_name), startedAt: timestamp(job.detail?.started_at),
    currentStep: text(job.detail?.current_step), labels: labels(job.labels)
  };
}

function elapsed(startedAt, checkedAt) {
  if (!startedAt || !checkedAt) return null;
  const value = Date.parse(checkedAt) - Date.parse(startedAt);
  return Number.isFinite(value) && value >= 0 ? Math.floor(value / 1000) : null;
}

export function actionsDetailsModel(state) {
  if (!state?.scope?.organization) return null;
  const runners = Array.isArray(state.runners) ? state.runners : [];
  const ids = new Set(runners.map(runner => runner.id));
  const selected = new Set((state.scope.repositories ?? []).map(repo => repo.toLowerCase()));
  const detailById = new Map();
  const conflicts = new Set();
  for (const detail of state.detailJobs ?? []) {
    if (!safeRepository(detail.repository) || !selected.has(detail.repository.toLowerCase()) || !idValid(detail.id) || !idValid(detail.runId)) continue;
    if (conflicts.has(detail.id)) continue;
    const prior = detailById.get(detail.id);
    if (prior && JSON.stringify(prior) !== JSON.stringify(detail)) {
      detailById.delete(detail.id);
      conflicts.add(detail.id);
    } else detailById.set(detail.id, detail);
  }
  let truncated = state.detailJobsTruncated === true;
  const groups = {};
  const assigned = new Map();
  let count = 0;
  for (const [group, items] of [["running", state.runningJobs], ["queued", state.queuedJobs], ["waiting", state.waitingJobs]]) {
    const rows = [];
    for (const job of items ?? []) {
      if (idValid(job.runner_id)) assigned.set(job.runner_id, (assigned.get(job.runner_id) ?? 0) + 1);
      if (count >= MAX_JOB_DETAILS) { truncated = true; continue; }
      const detail = detailById.get(job.id);
      const runner = idValid(job.runner_id) ? runners.find(value => value.id === job.runner_id) : null;
      const lane = classifyJobLane(job, ids);
      rows.push({
        id: job.id, name: detail?.name ?? text(job.name), repository: detail?.repository ?? null,
        workflow: detail?.workflow ?? null, branch: detail?.branch ?? null,
        step: group === "running" ? detail?.currentStep ?? null : null,
        elapsed: group === "running" ? elapsed(detail?.startedAt, state.checkedAtTasks) : null,
        labels: detail?.labels ?? labels(job.labels), lane,
        runner: text(runner?.name) ?? detail?.runnerName ?? null,
        assignment: idValid(job.runner_id) ? "assigned" : group !== "running" && job.runner_id === null && !detail?.runnerName ? "unassigned" : "unknown",
        url: detail ? actionsJobUrl(detail.repository, detail.runId, job.id) : null
      });
      count++;
    }
    groups[group] = rows;
  }
  return {
    runners: runners.slice(0, MAX_RUNNER_DETAILS).map(runner => ({
      name: text(runner.name), status: runner.status === "offline" ? "offline" : runner.busy ? "busy" : "idle",
      labels: labels(runner.labels), assigned: state.coverage?.jobs === true && !state.staleTasks && !state.staleRunners ? assigned.get(runner.id) ?? 0 : null
    })), groups,
    runnerCoverage: state.coverage?.runners === true, jobCoverage: state.coverage?.jobs === true,
    staleRunners: state.staleRunners === true, staleTasks: state.staleTasks === true,
    truncated: truncated || runners.length > MAX_RUNNER_DETAILS,
    checkedAtRunners: state.checkedAtRunners ?? null, checkedAtTasks: state.checkedAtTasks ?? null
  };
}
