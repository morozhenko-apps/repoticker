// Per-checkout completion events may overtake an earlier full local scan.
function unknownRepository(repo) {
  return { ...repo, branch: "—", upstream: null, ahead: null, behind: null, dirty: null,
    sync_state: "unknown", fetch_required: true };
}

export function createRepositoryUpdates() {
  let revision = 0;
  const changes = new Map();

  function project(repo, change) {
    return change.repository ?? unknownRepository(repo);
  }

  return {
    revision: () => revision,
    complete(snapshot, path, repository) {
      if (typeof path !== "string" || !path ||
          (repository !== null && repository?.path !== path)) return snapshot;
      const change = { revision: ++revision, repository };
      changes.set(path, change);
      return { ...snapshot, repositories: snapshot.repositories.map(repo =>
        repo.path === path ? project(repo, change) : repo) };
    },
    reconcile(snapshot, startedAt) {
      // Membership is authoritative in the full scan. Never re-add a row
      // excluded through Settings or the context menu.
      const repositories = snapshot.repositories.map(repo => {
        const change = changes.get(repo.path);
        return change && change.revision > startedAt ? project(repo, change) : repo;
      });
      for (const [path, change] of changes) {
        if (change.revision <= startedAt) changes.delete(path);
      }
      return { ...snapshot, repositories };
    }
  };
}
