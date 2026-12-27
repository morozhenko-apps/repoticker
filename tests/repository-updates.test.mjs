import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRepositoryUpdates } from "../apps/desktop/ui/repository-updates.mjs";
import { repoRowIndicator } from "../apps/desktop/ui/repo-row-indicator.mjs";
import { syncReadyCommitCount } from "../apps/desktop/ui/view.mjs";

const repo = (path, behind = 0) => ({ path, name: path, branch: "dev",
  upstream: "origin/dev", ahead: 0, behind, dirty: false,
  sync_state: behind ? "behind " + behind : "current", fetch_required: false,
  remote_unavailable: false });
const initial = () => ({ repositories: [repo("a", 3), repo("b", 2)],
  runner_state: { counts: { running: 1 } } });

test("one completed sync updates its row and count while the other repo is pending", () => {
  const updates = createRepositoryUpdates(), before = initial();
  const after = updates.complete(before, "b", repo("b"));
  assert.equal(after.repositories[0], before.repositories[0]);
  assert.equal(after.runner_state, before.runner_state);
  assert.equal(syncReadyCommitCount(after.repositories), 3);
  assert.equal(repoRowIndicator(after.repositories[1], "success").text, "✓");
  assert.equal(syncReadyCommitCount(before.repositories), 5);
});

test("Fetch completion presents actual divergence and remote failure immediately", () => {
  const updates = createRepositoryUpdates();
  let snapshot = updates.complete(initial(), "a", repo("a", 8));
  assert.equal(repoRowIndicator(snapshot.repositories[0]).text, "↓8");
  assert.equal(syncReadyCommitCount(snapshot.repositories), 10);
  snapshot = updates.complete(snapshot, "b", {
    ...repo("b", 2), fetch_required: true, remote_unavailable: true
  });
  assert.equal(snapshot.repositories[1].remote_unavailable, true);
  assert.equal(syncReadyCommitCount(snapshot.repositories), 8);
});

test("older full scan cannot overwrite newer per-row completion, and new scan supersedes it", () => {
  const updates = createRepositoryUpdates(), before = initial();
  const started = updates.revision();
  updates.complete(before, "a", repo("a"));
  let merged = updates.reconcile(before, started);
  assert.equal(merged.repositories[0].behind, 0);
  assert.equal(merged.repositories[1].behind, 2);
  const later = updates.revision();
  merged = updates.reconcile(before, later);
  assert.equal(merged.repositories[0].behind, 3);
});

test("out of order repository completions and successive updates retain the latest result", () => {
  const updates = createRepositoryUpdates(), before = initial();
  const started = updates.revision();
  let snapshot = updates.complete(before, "b", repo("b", 7));
  snapshot = updates.complete(snapshot, "a", repo("a"));
  snapshot = updates.complete(snapshot, "b", repo("b"));
  assert.equal(syncReadyCommitCount(snapshot.repositories), 0);
  assert.equal(syncReadyCommitCount(updates.reconcile(before, started).repositories), 0);
});

test("failed inspection is unknown and ineligible, not a fabricated clean or CI success state", () => {
  const updates = createRepositoryUpdates(), before = initial();
  const snapshot = updates.complete(before, "a", null);
  const unknown = snapshot.repositories[0];
  assert.equal(unknown.branch, "—");
  assert.equal(unknown.behind, null);
  assert.equal(unknown.dirty, null);
  assert.equal(unknown.fetch_required, true);
  assert.equal(repoRowIndicator(unknown, "success").kind, "unknown");
  assert.equal(syncReadyCommitCount(snapshot.repositories), 2);
});

test("completion never adds removed rows or accepts mismatched repository identity", () => {
  const updates = createRepositoryUpdates(), before = initial();
  assert.equal(updates.complete(before, "a", repo("b")), before);
  const removed = { ...before, repositories: [before.repositories[1]] };
  const started = updates.revision();
  const after = updates.complete(removed, "a", repo("a"));
  assert.deepEqual(after.repositories, removed.repositories);
  assert.deepEqual(updates.reconcile(removed, started).repositories, removed.repositories);
});

test("native completion contains a real inspection, after recording Fetch and before reporting", () => {
  const native = readFileSync(new URL("../apps/desktop/src-tauri/src/main.rs", import.meta.url), "utf8");
  const ui = readFileSync(new URL("../apps/desktop/ui/app.mjs", import.meta.url), "utf8");
  assert.match(native, /repository: Option<RepoSummary>/);
  assert.match(native, /\.record\(&path, &outcome\)\s*\.and_then\(\|_\| inspect_completed_repository\(&state, &path\)\)/);
  assert.match(native, /"complete",\s*Some\(&result.status\),\s*summary.as_ref\(\)/);
  const listener = ui.slice(ui.indexOf('listen?.("repoticker-git-progress"'), ui.indexOf('listen?.("repoticker-card-hidden"'));
  assert.match(listener, /repositoryUpdates.complete\(snapshot, payload.path, payload.repository \?\? null\)/);
  assert.match(listener, /paintCiIndicator\(row, repo\)/);
  assert.doesNotMatch(listener, /get_snapshot|replaceChildren|perform_git_action/);
});

test("full scan retains unknown discovered row until verified status returns", () => {
  const updates = createRepositoryUpdates();
  const unknown = { ...repo("a"), branch: "—", upstream: null, ahead: null, behind: null,
    dirty: null, sync_state: "unknown", fetch_required: true, github_repo: null };
  const failedScan = { repositories: [unknown, repo("b", 2)] };
  const snapshot = updates.reconcile(failedScan, updates.revision());
  assert.equal(snapshot.repositories.length, 2);
  assert.equal(repoRowIndicator(snapshot.repositories[0], "success").kind, "unknown");
  assert.equal(syncReadyCommitCount(snapshot.repositories), 2);
  const recovered = updates.reconcile(initial(), updates.revision());
  assert.equal(recovered.repositories.length, 2);
  assert.equal(syncReadyCommitCount(recovered.repositories), 5);
});
