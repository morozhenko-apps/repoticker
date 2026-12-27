import { collectRecentCompleted, createCiFailureTracker, CiNotificationBacklogFullError } from "./ci-failure-events.mjs";
import { markCiStatusesStale, projectLatestCiStatuses } from "./ci-status.mjs";
import { collectRunnerState, UNFINISHED_RUN_STATUSES } from "./runner-collector.mjs";
import { listAvailableInstallations } from "./github-installations.mjs";
export { listAvailableInstallations } from "./github-installations.mjs";
import { githubFailureReason, githubFailureMessage, mostImportantGithubFailure } from "./github-errors.mjs";

// Existing job classification is reused; bearer tokens remain in native Rust.
// Adaptive refresh avoids excessive REST usage across many repos.
export const REFRESH_MS = 60_000;
// Webhooks are advisory and GitHub does not automatically redeliver failures.
// Even while connected, reconcile full authoritative CI state periodically.
export const HYBRID_FULL_RECONCILE_MS = 15 * 60_000;
const RELAY_HINT_BURST_MS = 15_000;
export function monitorRefreshDelay(repositoryCount) {
  // Each repo requires one query per unfinished run status; a larger portfolio must
  // refresh less often to respect GitHub App user-token API limits.
  const count = Number.isSafeInteger(repositoryCount) ? repositoryCount : 100;
  return 60_000 * Math.max(2, Math.ceil(Math.max(1, count) * UNFINISHED_RUN_STATUSES.length / 30));
}
const INSTALL_PAGE_LIMIT = 10;
const ACCOUNT_NAME = /^[a-zA-Z0-9_.-]{1,100}$/;
const validAccountName = name => typeof name === "string" &&
  ACCOUNT_NAME.test(name) && name !== "." && name !== "..";


export async function listInstalledRepositories(get, owner, installationId,
  selection = []) {
  const repositories = [];
  const requested = new Set(selection.map(name => name.toLowerCase()));
  let complete = true;
  for (let page = 1; page <= INSTALL_PAGE_LIMIT; page++) {
    const payload = await get("/user/installations/" + installationId +
      "/repositories?per_page=100&page=" + page);
    if (!Array.isArray(payload?.repositories) ||
        payload.repositories.length > 100) throw Error("Invalid repository response");
    for (const repo of payload.repositories) {
      // A malformed projected row is not evidence that the authorized
      // inventory is empty or complete.
      if (typeof repo?.full_name !== "string") throw Error("Invalid repository response");
      const parts = repo.full_name.split("/");
      if (parts.length === 2 && validAccountName(parts[0]) &&
          validAccountName(parts[1]) &&
          parts[0].toLowerCase() === owner.toLowerCase() &&
          (!requested.size || requested.has(repo.full_name.toLowerCase()))) {
        repositories.push(repo.full_name);
      }
    }
    if (payload.repositories.length < 100) break;
    if (page === INSTALL_PAGE_LIMIT) complete = false;
  }
  const unique = [...new Set(repositories)];
  // For explicit subsets, unrelated inaccessible pages do not fabricate
  // completion. All selected names must be present and authorized.
  const matching = requested.size === 0 || requested.size ===
    new Set(unique.map(name => name.toLowerCase())).size;
  return { items: unique.slice(0, 100),
    complete: matching && (requested.size > 0 ? true : complete && unique.length <= 100) };
}

export async function collectForAccount({
  get, account, selected, selectedRepositories = [], collect = collectRunnerState,
  kind = "all", previousState = null
}) {
  const available = await listAvailableInstallations(get);
  if (!available.complete) return { state: null, reason: "GitHub installation list incomplete." };
  const install = available.items.find(x => x.name.toLowerCase() === (selected || account || "").toLowerCase()) ??
    (available.items.length === 1 && !selected ? available.items[0] : null);
  if (!install) return { state: null, reason: available.items.length
    ? "Select a GitHub account in Settings." : "No accessible GitHub App installation." };
  if (!Array.isArray(selectedRepositories) || selectedRepositories.length > 100 ||
      selectedRepositories.some(name => {
        const parts = typeof name === "string" ? name.split("/") : [];
        return parts.length !== 2 || !validAccountName(parts[0]) ||
          !validAccountName(parts[1]) ||
          parts[0].toLowerCase() !== install.name.toLowerCase();
      }) ||
      new Set(selectedRepositories.map(name => name.toLowerCase())).size !==
        selectedRepositories.length) {
    throw Error("Invalid selected repositories.");
  }
  const repos = await listInstalledRepositories(
    get, install.name, install.id, selectedRepositories
  );
  const missingSelection = selectedRepositories.length > 0 && !repos.complete;
  if (!repos.items.length && !missingSelection) {
    return { state: null, reason: "No accessible repositories." };
  }
  const previous = previousState?.scope?.organization === install.name &&
    JSON.stringify(previousState?.scope?.repositories) === JSON.stringify(repos.items)
    ? previousState : null;
  let state = await collect({
    org: install.name, repositories: repos.items, get,
    maxRunnerPages: 10, maxRunPages: 2, maxJobPages: 2,
    maxActiveRunsPerRepo: 30, concurrency: 4,
    kind: missingSelection && !repos.items.length ? "runners" : kind,
    previousState: previous,
  });
  if (!state || !Array.isArray(state.errors)) throw Error("Invalid monitor collection.");
  if (!repos.complete && kind !== "runners") {
    // The repository inventory is not exhaustive: the entire task
    // group is unknown, including lane confidence and observed counts.
    // Reuse the established task invalidation rather than duplicating
    // a partial reset. Independent runner capacity stays available.
    state = invalidateMetricGroup(state, "tasks");
    state.errors.push({ scope: "repositories", reason: "incomplete" });
  }
  if (missingSelection && kind === "runners") {
    state.errors.push({ scope: "repositories", reason: "incomplete" });
  }
  const failure = mostImportantGithubFailure(state.errors);
  const runnerOnlyPermissionDenied = state.errors.some(error =>
    error.scope === "runners" && error.reason === "permission_denied"
  ) && state.errors.every(error => error.scope === "runners");
  return { state, ...(missingSelection ? { missingSelection: true } : {}), repositoryCount: missingSelection ? selectedRepositories.length : repos.items.length,
    failure, reason: failure === "incomplete" && missingSelection
      ? "Some selected GitHub repositories are unavailable."
      : failure ? githubFailureMessage(failure, runnerOnlyPermissionDenied ? "runners" : "monitor")
        : null };
}


// Preserve the unrelated metric group in a targeted refresh, including
// its original coverage and timestamp. An unsuccessful requested group
// becomes unknown; never retain stale counts as though freshly checked.
export function mergeMetricGroup(previous, next, kind) {
  if (kind === "all" || !previous) return next;
  // Never carry counts, runner identities or timestamps across monitor accounts.
  if (previous.scope?.organization !== next.scope?.organization ||
      JSON.stringify(previous.scope?.repositories) !==
        JSON.stringify(next.scope?.repositories)) return next;
  const runners = kind === "runners";
  const priorClock = field => Object.hasOwn(previous, field)
    ? previous[field] : previous.checkedAt ?? null;
  const keepCount = runners
    ? ["running", "queued", "waiting", "runningSelfHosted", "runningGitHubHosted",
      "runningUnclassified", "queuedSelfHosted", "queuedGitHubHosted",
      "queuedUnclassified", "runningObserved", "queuedObserved"]
    : ["busy", "idle", "offline"];
  const keepCoverage = runners
    ? ["jobs", "queue", "running", "runningLanes", "queuedLanes", "queuedUnclassified"]
    : ["runners", "unmatchedSelfHosted"];
  const merged = {
    ...next,
    runners: runners ? next.runners : previous.runners,
    runningJobs: runners ? previous.runningJobs : next.runningJobs,
    queuedJobs: runners ? previous.queuedJobs : next.queuedJobs,
    waitingJobs: runners ? previous.waitingJobs : next.waitingJobs,
    detailJobs: runners ? previous.detailJobs : next.detailJobs,
    detailJobsTruncated: runners ? previous.detailJobsTruncated : next.detailJobsTruncated,
    runningByLane: runners ? previous.runningByLane : next.runningByLane,
    queuedByLane: runners ? previous.queuedByLane : next.queuedByLane,
    counts: { ...next.counts },
    coverage: { ...next.coverage },
    checkedAtRunners: runners ? next.checkedAtRunners : priorClock("checkedAtRunners"),
    checkedAtTasks: runners ? priorClock("checkedAtTasks") : next.checkedAtTasks,
  };
  for (const key of keepCount) merged.counts[key] = previous.counts?.[key] ?? null;
  for (const key of keepCoverage) merged.coverage[key] = previous.coverage?.[key] ?? false;
  return merged;
}

export function invalidateMetricGroup(previous, kind) {
  if (!previous || kind === "all") return null;
  const clone = structuredClone(previous);
  if (kind === "runners") {
    clone.runners = [];
    clone.coverage.runners = false;
    clone.coverage.unmatchedSelfHosted = null;
    for (const key of ["busy", "idle", "offline"]) clone.counts[key] = null;
    clone.checkedAtRunners = null;
  } else {
    clone.runningJobs = [];
    clone.queuedJobs = [];
    clone.waitingJobs = [];
    clone.detailJobs = [];
    clone.detailJobsTruncated = false;
    clone.coverage.jobs = false;
    clone.coverage.queue = false;
    clone.coverage.running = false;
    clone.coverage.runningLanes = false;
    clone.coverage.queuedLanes = false;
    clone.coverage.queuedUnclassified = null;
    clone.coverage.unmatchedSelfHosted = null;
    clone.runningByLane = { selfHosted: [], githubHosted: [], unclassified: [] };
    clone.queuedByLane = { selfHosted: [], githubHosted: [], unclassified: [] };
    for (const key of ["running", "queued", "waiting", "runningSelfHosted",
      "runningGitHubHosted", "runningUnclassified", "queuedSelfHosted",
      "queuedGitHubHosted", "queuedUnclassified", "runningObserved",
      "queuedObserved"]) clone.counts[key] = null;
    clone.checkedAtTasks = null;
  }
  return clone;
}

const transientFailure = reason => reason === "rate_limited" || reason === "network";

// Retained facts are presentation-only. Live collection and notifications
// never consume this projection.
export function retainMonitorPresentation(previous, next, kind, reason) {
  if (!previous) return next;
  const temporary = transientFailure(reason);
  if (!next) {
    if (!temporary) return next;
    return {
      ...previous,
      staleRunners: kind !== "tasks" ? previous.coverage?.runners === true : previous.staleRunners === true,
      staleTasks: kind !== "runners" ? previous.coverage?.jobs === true : previous.staleTasks === true
    };
  }
  if (!previous.scope?.organization || previous.scope.organization !== next.scope?.organization ||
      JSON.stringify(previous.scope.repositories) !== JSON.stringify(next.scope?.repositories)) return next;
  let presentation = next;
  const keepRunners = previous.coverage?.runners === true &&
    (kind === "tasks" || (temporary && next.coverage?.runners !== true));
  const keepTasks = previous.coverage?.jobs === true &&
    (kind === "runners" || (temporary && next.coverage?.jobs !== true));
  if (keepRunners) presentation = mergeMetricGroup(previous, presentation, "tasks");
  if (keepTasks) presentation = mergeMetricGroup(previous, presentation, "runners");
  return {
    ...presentation,
    staleRunners: keepRunners && (kind === "tasks" ? previous.staleRunners === true : temporary),
    staleTasks: keepTasks && (kind === "runners" ? previous.staleTasks === true : temporary)
  };
}

export function startGithubMonitoring({ invoke, event, onError = () => {},
  collect = collectForAccount, schedule = setInterval, onStage = () => {},
  onRefreshState = () => {}, onCiStatus = null, onDetailPresentation = () => {},
  now = () => performance.now(), wallNow = () => Date.now() }) {
  let busy = false;
  let rerunKind = null;
  let deferredAutomaticKind = null;
  let trailingRelayTasks = false;
  const mergeKinds = (left, right) => left && right && left !== right ? "all" : (left ?? right);
  function deferAutomatic(kind) {
    deferredAutomaticKind = mergeKinds(deferredAutomaticKind, kind);
  }
  let lastState = null;
  let lastPresented = null;
  let lastCiStatuses = null;
  function showCiStatuses(next) {
    lastCiStatuses = next;
    onCiStatus?.(next);
  }
  function retainCiStatuses(reason, scope = null) {
    showCiStatuses(markCiStatusesStale(lastCiStatuses, reason, scope));
  }
  let lastAttempt = 0;
  let lastFullAttempt = 0;
  let lastRunnerAttempt = 0;
  let cooldownUntil = 0;
  let minIntervalMs = monitorRefreshDelay(100);
  let budgetIntervalMs = 0;
  let relayOnline = false;
  let fullReconciliationHealthy = false;
  let hasPublishedResult = false;
  let selectionRevision = 0;
  const ciTracker = createCiFailureTracker();
  let backlogWarning = false;
  // Native presentation writes must complete in the order issued.
  // Check the revision when each queued write executes: a delayed
  // old-account publication must not supersede a newer auth transition.
  let publicationTail = Promise.resolve();
  function publish(connected, runnerState = null, message = null,
    revision = selectionRevision) {
    if (revision === selectionRevision && (!connected || runnerState === null)) {
      onDetailPresentation(null, message);
    }
    const write = publicationTail.catch(() => {}).then(() => {
      if (revision !== selectionRevision) return;
      // Detail metadata belongs only to the main WebView; the native cache
      // is shared with the detached usage hover. Never pass it through IPC.
      let summary = runnerState;
      if (runnerState) {
        const { detailJobs, detailJobsTruncated, ...rest } = runnerState;
        summary = rest;
      }
      return Promise.resolve(invoke("github_monitor_publish", { connected, runnerState: summary, message }))
        .then(() => { if (revision === selectionRevision) onDetailPresentation(connected ? runnerState : null, message); });
    });
    publicationTail = write;
    return write;
  }
  async function publishObservation(next, message, kind, reason, revision, authorized = true) {
    const presentation = authorized
      ? retainMonitorPresentation(lastPresented, next, kind, reason) : null;
    const remaining = cooldownUntil - now();
    const detail = reason === "rate_limited" && remaining > 0
      ? githubFailureMessage("rate_limited") + " Retry after: " + new Date(wallNow() + remaining).toISOString()
      : message;
    await publish(authorized, presentation, detail, revision);
    if (revision === selectionRevision) lastPresented = presentation;
  }
  function invalidatePresentation(message) {
    ciTracker.reset();
    backlogWarning = false;
    showCiStatuses(null);
    lastPresented = null;
    selectionRevision++;
    deferredAutomaticKind = null;
    trailingRelayTasks = false;
    onDetailPresentation(null, message);
    budgetIntervalMs = 0;
    minIntervalMs = monitorRefreshDelay(100);
    fullReconciliationHealthy = false;
    hasPublishedResult = false;
    lastState = null;
    // Clear the old account's counts now; never wait for an in-flight
    // REST collector or for the next scheduled monitoring tick.
    void publish(false, null, message).catch(onError);
    void refresh(true);
  }
  async function applyCooldown(reason) {
    if (reason !== "rate_limited") return;
    try {
      const seconds = await invoke("github_api_cooldown_seconds");
      if (Number.isSafeInteger(seconds) && seconds > 0 && seconds <= 86_400)
        cooldownUntil = Math.max(cooldownUntil, now() + seconds * 1000);
    } catch (error) {
      onError(error);
    }
  }
  function automaticBlocked() {
    const timestamp = now();
    const recoveryDue = cooldownUntil > 0 && timestamp >= cooldownUntil;
    return timestamp < cooldownUntil || (!recoveryDue && budgetIntervalMs > 0 &&
      timestamp - lastAttempt < budgetIntervalMs);
  }
  function drainAutomatic(kind = null) {
    if (busy || !deferredAutomaticKind || automaticBlocked()) return false;
    const next = mergeKinds(deferredAutomaticKind, kind);
    deferredAutomaticKind = null;
    void refresh(true, next, true);
    return true;
  }
  async function refresh(force = false, kind = "all", automatic = false) {
    if (!["all", "runners", "tasks"].includes(kind)) return;
    const recoveryDue = cooldownUntil > 0 && now() >= cooldownUntil;
    if ((automatic || !force) && automaticBlocked()) {
      if (automatic && force) deferAutomatic(kind);
      return;
    }
    if (busy) {
      if (force) {
        if (automatic) deferAutomatic(kind);
        else rerunKind = mergeKinds(rerunKind, kind);
      }
      return;
    }
    if (automatic && force) {
      kind = mergeKinds(deferredAutomaticKind, kind);
      // A new hint may arrive at the exact budget boundary before the
      // scheduling tick. It cannot consume the only eligible read while a
      // full/runner reconciliation is already due.
      if (budgetIntervalMs > 0) {
        const timestamp = now();
        if (!relayOnline || !fullReconciliationHealthy ||
            timestamp - lastFullAttempt >= HYBRID_FULL_RECONCILE_MS) kind = "all";
        else if (timestamp - lastRunnerAttempt >= minIntervalMs)
          kind = mergeKinds(kind, "runners");
      }
    }
    if (!force && !recoveryDue) {
      if (now() < cooldownUntil) return;
      const lastForGroup = kind === "all" ? lastFullAttempt :
        kind === "runners" ? lastRunnerAttempt : lastAttempt;
      const interval = kind === "all" && relayOnline && fullReconciliationHealthy
        ? Math.max(HYBRID_FULL_RECONCILE_MS, minIntervalMs) : minIntervalMs;
      if (now() - lastForGroup < interval) return;
    }
    if (recoveryDue) {
      cooldownUntil = 0;
      budgetIntervalMs = 0;
    }
    if (now() >= cooldownUntil) {
      if (kind === "all" || kind === deferredAutomaticKind) deferredAutomaticKind = null;
      if (kind === "all" || kind === "tasks") trailingRelayTasks = false;
    }
    busy = true;
    onRefreshState(kind, true);
    lastAttempt = now();
    if (kind === "all") {
      lastFullAttempt = lastAttempt;
      lastRunnerAttempt = lastAttempt;
    } else if (kind === "runners") {
      lastRunnerAttempt = lastAttempt;
    }
    let authorized = false;
    const first = !hasPublishedResult;
    const revision = selectionRevision;
    // The collector can paginate or schedule more jobs after a delayed REST
    // response. Once the scope changes, neither that response nor further
    // native requests belong to the current authorization.
    const get = async path => {
      if (revision !== selectionRevision) throw Error("Monitor scope changed.");
      const response = await invoke("github_api_get", { path });
      if (revision !== selectionRevision) throw Error("Monitor scope changed.");
      return response;
    };
    try {
      if (first) onStage("monitor.auth_start");
      const auth = await invoke("github_auth_status");
      authorized = auth.connected === true;
      if (first) onStage("monitor.auth_ready");
      if (revision !== selectionRevision) return;
      if (!authorized) {
        if (kind === "all") fullReconciliationHealthy = false;
        ciTracker.reset();
        showCiStatuses(null);
        lastPresented = null;
        hasPublishedResult = false;
        lastState = null;
        await publish(false, null, null, revision);
        return;
      }
      // Native credential validation precedes this message. Never say
      // "Connect GitHub" while an authorized account is loading.
      if (now() < cooldownUntil) {
        if (kind === "all") fullReconciliationHealthy = false;
        if (kind !== "runners") {
          retainCiStatuses("rate_limited");
          ciTracker.reset();
        }
        const next = invalidateMetricGroup(lastState, kind);
        await publishObservation(next, githubFailureMessage("rate_limited"),
          kind, "rate_limited", revision);
        if (revision !== selectionRevision) return;
        lastState = next;
        hasPublishedResult = true;
        return;
      }
      if (!hasPublishedResult)
        await publish(true, null, "Connecting to GitHub...", revision);
      // Config-only read: the full snapshot inspects every local Git repo.
      // GitHub polling must never depend on completion of that scan.
      const selection = await invoke("get_monitor_selection");
      if (revision !== selectionRevision) return;
      if (first) onStage("monitor.scope_ready");
      const result = await collect({
        get, selected: selection.github_monitor_org,
        selectedRepositories: selection.github_monitor_repositories,
        kind, previousState: lastState,
      });
      if (revision !== selectionRevision) return;
      if (first) onStage("monitor.collect_ready");
      const repositoryCount = result.repositoryCount ?? 100;
      minIntervalMs = monitorRefreshDelay(repositoryCount);
      budgetIntervalMs = 0;
      // This is a local IPC snapshot of response headers, not another API call.
      try {
        const seconds = await invoke("github_api_monitor_interval_seconds", { repositoryCount });
        if (revision !== selectionRevision) return;
        if (Number.isSafeInteger(seconds) && seconds > 0 && seconds <= 86_400 &&
            seconds * 1000 > minIntervalMs) {
          budgetIntervalMs = seconds * 1000;
          minIntervalMs = budgetIntervalMs;
        }
      } catch (_) {
        // Older native runtime: retain the existing bounded base interval.
      }
      if (revision !== selectionRevision) return;
      await applyCooldown(result.failure);
      if (revision !== selectionRevision) return;
      if (result.failure === "unauthorized") {
        ciTracker.reset();
        showCiStatuses(null);
        lastState = null;
        lastPresented = null;
        fullReconciliationHealthy = false;
        await publishObservation(null, result.reason, "all", null, revision);
        if (revision === selectionRevision) hasPublishedResult = true;
        return;
      }
      const next = result.state
        ? mergeMetricGroup(lastState, result.state, kind)
        : invalidateMetricGroup(lastState, kind);
      const retainReason = result.state?.errors?.some(error =>
        ["unauthorized", "permission_denied", "not_found"].includes(error.reason))
        ? null : result.failure;
      await publishObservation(next, result.reason, kind, retainReason, revision);
      if (revision === selectionRevision) {
        lastState = next;
        hasPublishedResult = true;
      }
      // A failed/partial full read must never extend the online safety window.
      // Runner-only failures remain independently visible.
      if (kind === "all") {
        fullReconciliationHealthy = !result.failure &&
          next?.coverage?.jobs === true &&
          typeof next.scope?.organization === "string" &&
          Array.isArray(next.scope.repositories);
      }
      // Runner-inventory permission is separate from workflow-run access.
      // Never let a runner-only 403 suppress otherwise authoritative CI
      // failures; a jobs/installation failure or global rate limit still
      // blocks this independent read.
      const runnerOnlyDenied = result.failure === "permission_denied" &&
        Array.isArray(result.state?.errors) && result.state.errors.length > 0 &&
        result.state.errors.every(error =>
          error?.scope === "runners" && error?.reason === "permission_denied");
      const alertMode = selection.ci_notification_mode;
      const notificationsEnabled = ["failures", "successes", "both"].includes(alertMode);
      if (!notificationsEnabled) ciTracker.reset();
      const trustedCiRead = revision === selectionRevision && kind !== "runners" &&
        (!result.failure || runnerOnlyDenied) &&
        next?.coverage?.jobs === true &&
        next.scope?.organization && Array.isArray(next.scope.repositories);
      // The status read is independent of notification opt-in and uses the
      // same bounded API snapshot as notifications when they are enabled.
      const independentCiRead = result.missingSelection === true &&
        revision === selectionRevision && kind !== "runners" &&
        next?.scope?.organization && next.scope.repositories?.length > 0 &&
        !["unauthorized", "rate_limited", "network"].includes(result.failure);
      if ((trustedCiRead || (independentCiRead && onCiStatus)) &&
          (notificationsEnabled || onCiStatus)) {
        const observations = await collectRecentCompleted({
          get, account: next.scope.organization,
          repositories: next.scope.repositories, maxPages: 1
        });
        if (revision !== selectionRevision) return;
        if (observations.some(item => item.reason === "unauthorized")) {
          ciTracker.reset();
          showCiStatuses(null);
          lastState = null;
          lastPresented = null;
          fullReconciliationHealthy = false;
          await publishObservation(null, githubFailureMessage("unauthorized"), "all", null, revision);
          return;
        }
        const completedFailure = observations.some(item => item.reason === "rate_limited");
        if (completedFailure) {
          fullReconciliationHealthy = false;
          await applyCooldown("rate_limited");
        }
        if (revision !== selectionRevision) return;
        showCiStatuses(projectLatestCiStatuses(next.scope.organization, observations, lastCiStatuses));
        if (!trustedCiRead || completedFailure) ciTracker.reset();
        if (notificationsEnabled && trustedCiRead && !completedFailure) {
          try {
            ciTracker.observe({
              account: next.scope.organization,
              repositories: next.scope.repositories,
              results: observations, mode: alertMode
            });
            backlogWarning = false;
          } catch (error) {
            if (!(error instanceof CiNotificationBacklogFullError)) throw error;
            if (!backlogWarning) onError(error.message);
            backlogWarning = true;
          }
          for (const alert of ciTracker.takePending()) {
            if (revision !== selectionRevision) break;
            await invoke("ci_run_notify", {
              repository: alert.repository, runId: alert.id,
              runAttempt: alert.run_attempt, conclusion: alert.conclusion
            }).catch(onError);
          }
        }
      } else if (revision === selectionRevision && kind !== "runners") {
        if (transientFailure(retainReason)) retainCiStatuses(retainReason, next?.scope);
        else showCiStatuses(null);
        ciTracker.reset();
      }
    } catch (error) {
      if (revision !== selectionRevision) return;
      if (kind === "all") fullReconciliationHealthy = false;
      const reason = githubFailureReason(error);
      if (kind !== "runners" || reason === "unauthorized") {
        ciTracker.reset();
        if (authorized && transientFailure(reason)) retainCiStatuses(reason);
        else showCiStatuses(null);
      }
      if (first) onStage("monitor.failed");
      await applyCooldown(reason);
      if (revision !== selectionRevision) return;
      // Keep old verified timestamps in the presentation only.
      const affected = reason === "unauthorized" ? "all" : kind;
      const next = invalidateMetricGroup(lastState, affected);
      if (reason === "unauthorized") lastPresented = null;
      await publishObservation(next, githubFailureMessage(reason), affected,
        reason, revision, authorized).catch(onError);
      if (revision === selectionRevision) {
        lastState = next;
        hasPublishedResult = true;
      }
    } finally {
      busy = false;
      onRefreshState(kind, false);
      if (rerunKind) {
        const next = rerunKind;
        rerunKind = null;
        void refresh(true, next);
      } else {
        drainAutomatic();
      }
    }
  }
  event?.listen?.("repoticker-github-auth", evt => {
    if (evt?.payload?.status === "disconnected") {
      invalidatePresentation(null);
    } else if (evt?.payload?.status === "connected") {
      invalidatePresentation("Checking GitHub connection...");
    }
  });
  event?.listen?.("repoticker-github-scope-changed", () => {
    invalidatePresentation("Checking GitHub connection...");
  });
  event?.listen?.("repoticker-config-changed", evt => {
    if (evt?.payload?.localRepositoriesOnly === true) return;
    // Settings may enable/disable notifications independently of the account.
    // Invalidate old authorized observations before the next config-only read.
    invalidatePresentation("Checking GitHub connection...");
  });
  // Phase is native-only, with a read-only initial snapshot to avoid
  // missing an online event emitted before the monitor's listeners exist.
  // An older async snapshot must never overwrite a newer native transition.
  let relayPhaseRevision = 0;
  function applyRelayPhase(phase) {
    const wasOnline = relayOnline;
    relayOnline = phase === "online";
    if (wasOnline && !relayOnline) {
      fullReconciliationHealthy = false;
      // A failed WebSocket may have lost hints; immediately reconcile with
      // REST, still subject to the global GitHub API cooldown.
      void refresh(true, "all", true);
    }
  }
  event?.listen?.("repoticker-relay-state", evt => {
    relayPhaseRevision++;
    applyRelayPhase(evt?.payload?.phase);
  });
  const initialPhaseRevision = relayPhaseRevision;
  void invoke("relay_connection_status").then(phase => {
    if (relayPhaseRevision === initialPhaseRevision) applyRelayPhase(phase);
  }).catch(() => {
    // Missing native phase IPC is safe: retain the shorter Simple schedule.
  });

  // Native Hybrid receives only scope-checked, credential-free reconciliation
  // triggers. Never accept a run conclusion or invoke local Git operations.
  const lastRelay = { tasks: -Infinity, all: -Infinity };
  event?.listen?.("repoticker-relay-reconcile", evt => {
    const kind = evt?.payload?.kind;
    if (kind !== "tasks" && kind !== "all") return;
    const timestamp = now();
    if (timestamp - lastRelay[kind] < RELAY_HINT_BURST_MS) {
      if (kind === "tasks") trailingRelayTasks = true;
      return;
    }
    lastRelay[kind] = timestamp;
    trailingRelayTasks = false;
    void refresh(true, kind, true);
  });

  // One cheap scheduling tick: keep runner capacity fresh, use relay hints
  // for CI tasks, and always perform a full REST recovery at least every
  // 15 minutes. Frequent task hints cannot advance either safety clock.
  schedule(() => {
    const timestamp = now();
    const fullDue = !relayOnline || !fullReconciliationHealthy ||
      timestamp - lastFullAttempt >= HYBRID_FULL_RECONCILE_MS;
    const runnerDue = !fullDue && timestamp - lastRunnerAttempt >= minIntervalMs;
    if (trailingRelayTasks && timestamp - lastRelay.tasks >= RELAY_HINT_BURST_MS) {
      trailingRelayTasks = false;
      lastRelay.tasks = timestamp;
      deferAutomatic("tasks");
    }
    // A due runner read and a retained task hint must not compete for the
    // same provider-budget interval. Reconcile both in one authoritative read.
    if (drainAutomatic(fullDue ? "all" : runnerDue ? "runners" : null)) return;
    if (fullDue) void refresh(false, "all", true);
    else if (runnerDue) void refresh(false, "runners", true);
  }, REFRESH_MS);
  event?.listen?.("repoticker-card-shown", () => { void refresh(); });
  void refresh(true);
  return refresh;
}
