// Transient notices never outlive a replacement or explicit dismissal.
export function createNoticeLifetime(expire, {
  schedule = setTimeout, cancel = clearTimeout, delay = 5000
} = {}) {
  let timer = null;
  let revision = 0;
  function clear() {
    revision++;
    if (timer !== null) cancel(timer);
    timer = null;
  }
  return {
    clear,
    arm() {
      clear();
      const current = revision;
      timer = schedule(() => {
        if (current !== revision) return;
        timer = null;
        expire();
      }, delay);
    }
  };
}

// A successful native write is the admission point for optimistic presentation.
// A fresh scan is mandatory even if a config event was not delivered.
export async function excludeConfirmedRepository(path, { persist, remove, refresh }) {
  await persist(path);
  try {
    remove(path);
  } finally {
    await refresh();
  }
}

export function withoutRepository(snapshot, path) {
  return { ...snapshot, repositories: snapshot.repositories.filter(repo => repo.path !== path) };
}
