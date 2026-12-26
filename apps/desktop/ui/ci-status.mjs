// A CI result is never a local Git cleanliness or synchronization signal.
// The provider scope and the local origin must match exactly (case-insensitive).
const NAME = /^[A-Za-z0-9_.-]{1,100}$/;
const identity = fullName => {
  if (typeof fullName !== "string") return null;
  const parts = fullName.split("/");
  if (parts.length !== 2 || parts.some(part =>
    !NAME.test(part) || part === "." || part === "..")) return null;
  return parts.map(part => part.toLowerCase());
};

export function projectLatestCiStatuses(account, observations, previous = null) {
  if (typeof account !== "string" || !NAME.test(account) ||
      account === "." || account === ".." || !Array.isArray(observations) ||
      observations.length > 100) return null;
  const outcomes = new Map();
  const stale = new Map();
  for (const result of observations) {
    const parts = identity(result?.repository);
    if (!parts || parts[0] !== account.toLowerCase() ||
        outcomes.has(parts.join("/"))) return null;
    // The collector guarantees provider identity, timestamp and conclusion.
    // Unreadable, absent and non-success/failure conclusions stay unknown.
    const conclusion = result.error ? null : result.runs?.[0]?.conclusion;
    const outcome = conclusion === "success" || conclusion === "failure"
      ? conclusion : null;
    const key = parts.join("/");
    const prior = previous?.account === account.toLowerCase() && previous.outcomes instanceof Map
      ? previous.outcomes.get(key) : null;
    if (result.error && ["rate_limited", "network"].includes(result.reason) &&
        ["success", "failure"].includes(prior)) {
      outcomes.set(key, prior);
      stale.set(key, result.reason);
    } else {
      outcomes.set(key, outcome);
    }
  }
  return { account: account.toLowerCase(), outcomes, ...(stale.size ? { stale } : {}) };
}

export function ciOutcomeForRepo(repo, statuses) {
  const parts = identity(repo?.github_repo);
  if (!parts || !statuses || parts[0] !== statuses.account ||
      !(statuses.outcomes instanceof Map)) return null;
  return statuses.outcomes.get(parts.join("/")) ?? null;
}

export function markCiStatusesStale(statuses, reason, scope = null) {
  if (!statuses || !["rate_limited", "network"].includes(reason)) return null;
  if (scope && (scope.organization?.toLowerCase() !== statuses.account ||
      !Array.isArray(scope.repositories))) return null;
  const allowed = scope ? new Set(scope.repositories.map(name => name.toLowerCase())) : null;
  const stale = new Map();
  const outcomes = new Map();
  for (const [key, outcome] of statuses.outcomes) {
    if (allowed && !allowed.has(key)) continue;
    outcomes.set(key, outcome);
    if (["success", "failure"].includes(outcome)) stale.set(key, reason);
  }
  return { ...statuses, outcomes, stale };
}

export function ciStaleReasonForRepo(repo, statuses) {
  const parts = identity(repo?.github_repo);
  if (!parts || statuses?.account !== parts[0] || !(statuses.stale instanceof Map)) return null;
  return statuses.stale.get(parts.join("/")) ?? null;
}
