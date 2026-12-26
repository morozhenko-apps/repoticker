import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createNoticeLifetime, excludeConfirmedRepository, withoutRepository }
  from "../apps/desktop/ui/card-interactions.mjs";
import { createScanRefreshQueue } from "../apps/desktop/ui/scan-refresh.mjs";

test("notice expires after five seconds and old callbacks cannot dismiss replacements", () => {
  const timers = [];
  let expired = 0;
  const notice = createNoticeLifetime(() => expired++, {
    schedule(callback, ms) { timers.push({ callback, ms }); return timers.length; },
    cancel() {}
  });
  notice.arm();
  notice.arm();
  assert.equal(timers[1].ms, 5000);
  timers[0].callback();
  assert.equal(expired, 0);
  timers[1].callback();
  assert.equal(expired, 1);
  notice.arm();
  notice.clear();
  timers[2].callback();
  assert.equal(expired, 1);
});

test("exclusion removes only after native success and before the authoritative scan settles", async () => {
  const initial = { repositories: [{ path: "a" }, { path: "b" }], runner_state: {} };
  let snapshot = initial;
  let resolveWrite, resolveScan;
  const write = new Promise(resolve => { resolveWrite = resolve; });
  const scan = new Promise(resolve => { resolveScan = resolve; });
  const pending = excludeConfirmedRepository("a", {
    persist: () => write,
    remove: path => { snapshot = withoutRepository(snapshot, path); },
    refresh: () => scan
  });
  assert.equal(snapshot, initial);
  resolveWrite();
  await Promise.resolve();
  assert.deepEqual(snapshot.repositories, [{ path: "b" }]);
  assert.equal(snapshot.runner_state, initial.runner_state);
  resolveScan();
  await pending;
});

test("failed native exclusion neither removes the row nor requests another scan", async () => {
  let sideEffects = 0;
  await assert.rejects(excludeConfirmedRepository("a", {
    persist: async () => { throw Error("Rejected"); },
    remove: () => sideEffects++,
    refresh: () => sideEffects++
  }), /Rejected/);
  assert.equal(sideEffects, 0);
});

test("successful exclusion invalidates a scan started before the settings write", async () => {
  let snapshot = { repositories: [{ path: "a" }, { path: "b" }] };
  const requests = [];
  const refresh = createScanRefreshQueue({
    scan: () => new Promise(resolve => requests.push(resolve)),
    publish: value => { snapshot = value; },
    onError: error => { throw error; }
  });
  const original = refresh();
  const pending = excludeConfirmedRepository("a", {
    persist: async () => {},
    remove: path => { snapshot = withoutRepository(snapshot, path); },
    refresh
  });
  await Promise.resolve();
  assert.deepEqual(snapshot.repositories, [{ path: "b" }]);
  requests[0]({ repositories: [{ path: "a" }, { path: "b" }] });
  await Promise.resolve();
  await Promise.resolve();
  assert.deepEqual(snapshot.repositories, [{ path: "b" }]);
  assert.equal(requests.length, 2);
  requests[1]({ repositories: [{ path: "b" }] });
  await Promise.all([original, pending]);
  assert.deepEqual(snapshot.repositories, [{ path: "b" }]);
});

test("inline notice is not an overlay and exclusion updates the existing row", () => {
  const css = readFileSync(new URL("../apps/desktop/ui/style.css", import.meta.url), "utf8");
  const app = readFileSync(new URL("../apps/desktop/ui/app.mjs", import.meta.url), "utf8");
  const rule = css.match(/#notice \{[^}]+\}/)?.[0] || "";
  assert.match(rule, /flex: 0 0 25px/);
  assert.doesNotMatch(rule, /position: absolute|z-index/);
  assert.match(app, /if \(row\.dataset\.repoPath === repoPath\) row\.remove\(\)/);
  assert.match(app, /snapshot = withoutRepository\(snapshot, repoPath\)/);
  assert.match(app, /noticeLifetime\.arm\(\)/);
});
