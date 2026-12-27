import test from "node:test";
import assert from "node:assert/strict";
import {
  collectRecentCompleted, createCiFailureTracker
} from "../apps/desktop/ui/ci-failure-events.mjs";

const scope = { account: "team", repositories: ["team/alpha", "team/beta"], mode: "failures" };
const run = (id, conclusion, attempt = 1) => ({
  id, run_attempt: attempt, conclusion, updated_at: "2026-10-24T18:30:00Z"
});
const snapshot = (repository, runs) => ({ repository, runs });

test("Given first completed reads When failures predate startup Then baseline is silent", () => {
  const tracker = createCiFailureTracker();
  assert.deepEqual(tracker.observe({
    ...scope, results: [
      snapshot("team/alpha", [run(1, "failure")]),
      snapshot("team/beta", [run(2, "success")])
    ]
  }), []);
  assert.deepEqual(tracker.observe({
    ...scope, results: [
      snapshot("team/alpha", [run(3, "failure"), run(1, "failure")]),
      snapshot("team/beta", [run(2, "success")])
    ]
  }), [{ repository: "team/alpha", id: 3, run_attempt: 1,
    conclusion: "failure", updated_at: "2026-10-24T18:30:00Z" }]);
  assert.deepEqual(tracker.observe({
    ...scope, results: [snapshot("team/alpha", [run(3, "failure")])]
  }), [], "repeat polls must not duplicate an alert");
});

test("Given known run When a new attempt fails Then notification is distinct", () => {
  const tracker = createCiFailureTracker();
  tracker.observe({ ...scope, results: [snapshot("team/alpha", [run(12, "failure", 1)])] });
  assert.deepEqual(tracker.observe({
    ...scope, results: [snapshot("team/alpha", [run(12, "failure", 2)])]
  }).map(alert => [alert.id, alert.run_attempt]), [[12, 2]]);
});

test("Given completed non-failures When polled Then none are notified", () => {
  const tracker = createCiFailureTracker();
  tracker.observe({ ...scope, results: [snapshot("team/alpha", [])] });
  assert.deepEqual(tracker.observe({ ...scope, results: [snapshot("team/alpha", [
    run(1, "success"), run(2, "cancelled"), run(3, "skipped"),
    run(4, "timed_out"), run(5, "action_required"), run(6, "neutral")
  ])] }), []);
});

test("Given corrected conclusion When it turns failure Then notify only once", () => {
  const tracker = createCiFailureTracker();
  tracker.observe({ ...scope, results: [
    snapshot("team/alpha", [run(10, "success")])
  ] });
  assert.deepEqual(tracker.observe({ ...scope, results: [
    snapshot("team/alpha", [run(10, "failure")])
  ] }).map(x => x.id), [10]);
  assert.deepEqual(tracker.observe({ ...scope, results: [
    snapshot("team/alpha", [run(10, "success")])
  ] }), []);
  assert.deepEqual(tracker.observe({ ...scope, results: [
    snapshot("team/alpha", [run(10, "failure")])
  ] }), []);
  assert.throws(() => tracker.observe({ ...scope, results: [
    snapshot("team/alpha", [run(11, "failure"), run(11, "success")])
  ] }), /Invalid notification run facts/);
});

test("Given changed account or repository selection When refreshed Then baseline resets", () => {
  const tracker = createCiFailureTracker();
  tracker.observe({ ...scope, results: [snapshot("team/alpha", [])] });
  assert.deepEqual(tracker.observe({
    account: "team", repositories: ["team/alpha"],
    results: [snapshot("team/alpha", [run(19, "failure")])]
  }), []);
  assert.deepEqual(tracker.observe({
    account: "other", repositories: ["other/alpha"],
    results: [snapshot("other/alpha", [run(20, "failure")])]
  }), []);
});

test("Given failed or missing source When first successful poll arrives Then no fabricated failures", () => {
  const tracker = createCiFailureTracker();
  assert.deepEqual(tracker.observe({
    ...scope, results: [{ repository: "team/alpha", error: "unavailable" }]
  }), []);
  assert.deepEqual(tracker.observe({
    ...scope, results: [snapshot("team/alpha", [run(10, "failure")])]
  }), [], "newly recovered repository gets a silent baseline");
  assert.deepEqual(tracker.observe({
    ...scope, results: [snapshot("team/alpha", [run(11, "failure")])]
  }).map(x => x.id), [11]);
  tracker.reset();
  assert.deepEqual(tracker.observe({
    ...scope, results: [snapshot("team/alpha", [run(12, "failure")])]
  }), []);
});

test("Given invalid observations When evaluated Then history is not partially changed", () => {
  const tracker = createCiFailureTracker();
  tracker.observe({ ...scope, results: [snapshot("team/alpha", [])] });
  assert.throws(() => tracker.observe({
    ...scope, results: [
      snapshot("team/alpha", [run(7, "failure")]),
      snapshot("team/beta", [{ ...run(8, "failure"), id: Number.MAX_SAFE_INTEGER + 1 }])
    ]
  }), /Invalid notification run facts/);
  assert.deepEqual(tracker.observe({
    ...scope, results: [snapshot("team/alpha", [run(7, "failure")])]
  }).map(x => x.id), [7]);
  for (const value of [
    { ...run(1, "failure"), conclusion: "unknown" },
    { ...run(1, "failure"), run_attempt: 0 },
    { ...run(1, "failure"), updated_at: "not-a-date" },
    { ...run(1, "failure"), updated_at: "2026-02-31T00:00:00Z" }
  ]) {
    assert.throws(() => tracker.observe({
      ...scope, results: [snapshot("team/alpha", [value])]
    }), /Invalid notification run facts/);
  }
});

test("Given unsafe scope or configuration When collecting Then no request is made", async () => {
  let calls = 0;
  const get = async () => { calls++; return { workflow_runs: [] }; };
  for (const repositories of [
    ["team/../oops"], ["other/private"], ["team/alpha?token=secret"],
    []
  ]) {
    await assert.rejects(collectRecentCompleted({
      get, account: "team", repositories
    }), /Invalid notification/);
  }
  await assert.rejects(collectRecentCompleted({
    get, account: "team", repositories: ["team/alpha", "TEAM/ALPHA"]
  }), /Duplicate notification repository/);
  await assert.rejects(collectRecentCompleted({
    get, account: "team", repositories: ["team/alpha"], concurrency: 100
  }), /Invalid notification collector/);
  assert.equal(calls, 0);
});

test("Given completed API When paginated Then limits and per-repository errors are isolated", async () => {
  const paths = [];
  const get = async path => {
    paths.push(path);
    if (path.startsWith("/repos/team/beta/")) throw Error("offline");
    return { workflow_runs: path.endsWith("page=1")
      ? Array.from({ length: 100 }, (_, i) => run(i + 1, "success"))
      : [run(101, "failure")] };
  };
  const observations = await collectRecentCompleted({ get, ...scope });
  assert.equal(observations[0].runs.length, 101);
  assert.deepEqual(observations[1], { repository: "team/beta", error: "unavailable" });
  assert.equal(paths.filter(path => path.includes("team/alpha")).length, 2);
  assert.equal(paths.filter(path => path.includes("team/beta")).length, 1);
  const tracker = createCiFailureTracker();
  assert.deepEqual(tracker.observe({ ...scope, results: observations }), []);
});

test("Given oversized or malformed API response When reading Then no alert candidate is accepted", async () => {
  for (const payload of [
    { workflow_runs: [{ ...run(1, "failure"), actor: "untrusted", id: -1 }] },
    { workflow_runs: Array.from({ length: 101 }, (_, i) => run(i + 1, "failure")) },
    { workflow_runs: null }
  ]) {
    const result = await collectRecentCompleted({
      get: async () => payload, account: "team", repositories: ["team/alpha"]
    });
    assert.equal(result[0].error, "unavailable");
    assert.equal(result[0].runs, undefined);
  }
});

test("Given many repositories When reading Then concurrency stays bounded", async () => {
  let active = 0;
  let maximum = 0;
  const repositories = Array.from({ length: 20 }, (_, index) => "team/repo" + index);
  const result = await collectRecentCompleted({
    account: "team", repositories, concurrency: 3,
    get: async () => {
      active++;
      maximum = Math.max(maximum, active);
      await Promise.resolve();
      active--;
      return { workflow_runs: [] };
    }
  });
  assert.equal(result.length, 20);
  assert.ok(maximum <= 3);
});

test("Mode B: impossible calendar dates and normalized UTC timestamps never enter CI history", () => {
  const tracker = createCiFailureTracker();
  tracker.observe({ ...scope, results: [snapshot("team/alpha", [])] });
  for (const invalid of [
    "2026-02-29T00:00:00Z",
    "2026-02-30T00:00:00Z",
    "2026-02-31T00:00:00Z",
    "2026-04-31T12:00:00Z",
    "2026-12-32T00:00:00Z",
    "2026-01-00T00:00:00Z",
    "2026-01-01T24:00:00Z",
    "2026-01-01T00:60:00Z",
  ]) {
    assert.throws(() => tracker.observe({
      ...scope,
      results: [snapshot("team/alpha", [{ ...run(42, "failure"), updated_at: invalid }])]
    }), /Invalid notification run facts/, invalid);
  }
  assert.deepEqual(tracker.observe({
    ...scope, results: [snapshot("team/alpha", [run(42, "failure")])]
  }).map(entry => entry.id), [42], "invalid timestamps must not mutate history");
});

test("Mode B: real leap-day UTC timestamp remains accepted without changing notification semantics", () => {
  const tracker = createCiFailureTracker();
  const timestamp = "2024-02-29T23:59:59Z";
  tracker.observe({
    ...scope, results: [snapshot("team/alpha", [{ ...run(11, "success"), updated_at: timestamp }])]
  });
  const alerts = tracker.observe({
    ...scope, results: [snapshot("team/alpha", [{ ...run(11, "failure"), updated_at: timestamp }])]
  });
  assert.equal(alerts.length, 1);
  assert.equal(alerts[0].updated_at, timestamp);
});

test("Mode defaults off and never emits unselected completed conclusions", () => {
  const tracker = createCiFailureTracker();
  const selected = { account: "team", repositories: ["team/alpha"] };
  tracker.observe({ ...selected, results: [snapshot("team/alpha", [])] });
  assert.deepEqual(tracker.observe({ ...selected, results: [
    snapshot("team/alpha", [run(1, "success"), run(2, "failure")])
  ] }), []);
  assert.throws(() => tracker.observe({ ...selected, mode: "unknown",
    results: [snapshot("team/alpha", [])] }), /Invalid notification mode/);
});

test("Successes mode is silent on baseline and emits a new success only once", () => {
  const tracker = createCiFailureTracker();
  const selected = { account: "team", repositories: ["team/alpha"], mode: "successes" };
  assert.deepEqual(tracker.observe({ ...selected, results: [
    snapshot("team/alpha", [run(1, "success")])
  ] }), []);
  const next = [run(2, "failure"), run(3, "success"), run(1, "success")];
  assert.deepEqual(tracker.observe({ ...selected, results: [
    snapshot("team/alpha", next)
  ] }).map(x => [x.id, x.conclusion]), [[3, "success"]]);
  assert.deepEqual(tracker.observe({ ...selected, results: [
    snapshot("team/alpha", next)
  ] }), []);
});

test("Both mode retains distinct success/failure facts through stale API alternation", () => {
  const tracker = createCiFailureTracker();
  const selected = { account: "team", repositories: ["team/alpha"], mode: "both" };
  tracker.observe({ ...selected, results: [snapshot("team/alpha", [])] });
  assert.deepEqual(tracker.observe({ ...selected, results: [
    snapshot("team/alpha", [run(4, "failure")])
  ] }).map(x => x.conclusion), ["failure"]);
  assert.deepEqual(tracker.observe({ ...selected, results: [
    snapshot("team/alpha", [run(4, "success")])
  ] }).map(x => x.conclusion), ["success"]);
  assert.deepEqual(tracker.observe({ ...selected, results: [
    snapshot("team/alpha", [run(4, "failure")])
  ] }), []);
  assert.deepEqual(tracker.observe({ ...selected, results: [
    snapshot("team/alpha", [run(4, "success")])
  ] }), []);
});

test("Switching notification mode does not replay old runs", () => {
  const tracker = createCiFailureTracker();
  const base = { account: "team", repositories: ["team/alpha"] };
  tracker.observe({ ...base, mode: "failures", results: [
    snapshot("team/alpha", [run(1, "success")])
  ] });
  assert.deepEqual(tracker.observe({ ...base, mode: "both", results: [
    snapshot("team/alpha", [run(1, "success"), run(2, "failure")])
  ] }), []);
  assert.deepEqual(tracker.observe({ ...base, mode: "both", results: [
    snapshot("team/alpha", [run(3, "success"), run(1, "success")])
  ] }).map(x => [x.id, x.conclusion]), [[3, "success"]]);
});

test("Given prior baseline and a failed provider read When recovered Then missing interval is silent", () => {
  const tracker = createCiFailureTracker();
  const selected = { account: "team", repositories: ["team/alpha"], mode: "both" };
  tracker.observe({ ...selected, results: [
    snapshot("team/alpha", [run(1, "success")])
  ] });
  assert.deepEqual(tracker.observe({ ...selected, results: [
    { repository: "team/alpha", error: "unavailable" }
  ] }), []);
  assert.deepEqual(tracker.observe({ ...selected, results: [
    snapshot("team/alpha", [run(2, "failure"), run(3, "success")])
  ] }), [], "recovered repository reestablishes a silent baseline");
  assert.deepEqual(tracker.observe({ ...selected, results: [
    snapshot("team/alpha", [run(4, "success"), run(2, "failure")])
  ] }).map(x => [x.id, x.conclusion]), [[4, "success"]]);
});

test("Given one repository fails When another succeeds Then healthy history stays intact", () => {
  const tracker = createCiFailureTracker();
  const selected = { ...scope, mode: "both" };
  tracker.observe({ ...selected, results: [
    snapshot("team/alpha", [run(1, "success")]),
    snapshot("team/beta", [run(8, "failure")])
  ] });
  const alerts = tracker.observe({ ...selected, results: [
    { repository: "team/alpha", error: "unavailable" },
    snapshot("team/beta", [run(9, "success"), run(8, "failure")])
  ] });
  assert.deepEqual(alerts.map(x => [x.repository, x.id, x.conclusion]),
    [["team/beta", 9, "success"]]);
  assert.deepEqual(tracker.observe({ ...selected, results: [
    snapshot("team/alpha", [run(2, "failure")]),
    snapshot("team/beta", [run(9, "success")])
  ] }), []);
});

test("Given twelve eligible attempts When draining trusted observations Then all arrive once in bounded FIFO batches", () => {
  const tracker = createCiFailureTracker();
  const selected = { ...scope, mode: "both" };
  const observations = [snapshot("team/alpha", [run(1, "success")]),
    snapshot("team/beta", [run(1, "success")])];
  tracker.observe({ ...selected, results: observations });
  assert.deepEqual(tracker.takePending(), []);
  const next = [snapshot("team/alpha", Array.from({ length: 6 }, (_, i) =>
    run(i + 2, i % 2 ? "success" : "failure"))),
    snapshot("team/beta", Array.from({ length: 6 }, (_, i) =>
      run(i + 2, "failure", 2)))];
  const expected = tracker.observe({ ...selected, results: next });
  assert.equal(expected.length, 12);
  const drained = [...tracker.takePending()];
  assert.equal(drained.length, 5);
  assert.deepEqual(tracker.observe({ ...selected, results: next }), []);
  const second = tracker.takePending();
  assert.equal(second.length, 5);
  tracker.observe({ ...selected, results: next });
  const third = tracker.takePending();
  assert.equal(third.length, 2);
  assert.deepEqual([...drained, ...second, ...third], expected);
  tracker.observe({ ...selected, results: next });
  assert.deepEqual(tracker.takePending(), []);
});

test("Given pending alerts When repository read is unavailable or missing Then only freshly authorized entries drain", () => {
  const tracker = createCiFailureTracker();
  const selected = { ...scope, mode: "both" };
  tracker.observe({ ...selected, results: [snapshot("team/alpha", []), snapshot("team/beta", [])] });
  tracker.observe({ ...selected, results: [snapshot("team/alpha", [run(11, "failure")]),
    snapshot("team/beta", [run(12, "success")])] });
  tracker.observe({ ...selected, results: [snapshot("team/beta", [run(12, "success")])] });
  assert.deepEqual(tracker.takePending().map(x => x.id), [12]);
  tracker.observe({ ...selected, results: [{ repository: "team/alpha", error: "unavailable" },
    snapshot("team/beta", [run(12, "success"), run(13, "failure")])] });
  assert.deepEqual(tracker.takePending().map(x => x.id), [13]);
  tracker.observe({ ...selected, results: [snapshot("team/alpha", [run(11, "failure")])] });
  assert.deepEqual(tracker.takePending(), [], "failed repository must silently rebaseline");
});

for (const transition of ["reset", "mode", "repository", "account"]) {
  test("Given pending alerts When " + transition + " changes Then old pending data is invalidated", () => {
    const tracker = createCiFailureTracker();
    const selected = { ...scope, mode: "both" };
    tracker.observe({ ...selected, results: [snapshot("team/alpha", [])] });
    tracker.observe({ ...selected, results: [snapshot("team/alpha", [run(15, "failure")])] });
    if (transition === "reset") tracker.reset();
    else {
      const replacement = transition === "mode" ? { ...selected, mode: "successes" } :
        transition === "repository" ? { ...selected, repositories: ["team/beta"] } :
        { ...selected, account: "other", repositories: ["other/new"] };
      tracker.observe({ ...replacement, results: [snapshot(replacement.repositories[0], [])] });
    }
    assert.deepEqual(tracker.takePending(), []);
  });
}

test("Given full backlog When new observation cannot fit Then no unadmitted run is marked seen", () => {
  const tracker = createCiFailureTracker({ maxPending: 6 });
  const selected = { ...scope, mode: "both" };
  tracker.observe({ ...selected, results: [snapshot("team/alpha", [])] });
  const six = Array.from({ length: 6 }, (_, i) => run(i + 1, "failure"));
  tracker.observe({ ...selected, results: [snapshot("team/alpha", six)] });
  const seven = [...six, run(7, "success")];
  assert.throws(() => tracker.observe({
    ...selected, results: [snapshot("team/alpha", seven)]
  }), /notification backlog is full/);
  assert.deepEqual(tracker.takePending().map(x => x.id), [1, 2, 3, 4, 5]);
  assert.deepEqual(tracker.observe({
    ...selected, results: [snapshot("team/alpha", seven)]
  }).map(x => x.id), [7]);
  assert.deepEqual(tracker.takePending().map(x => x.id), [6, 7]);
  assert.deepEqual(tracker.observe({
    ...selected, results: [snapshot("team/alpha", seven)]
  }), []);
  assert.deepEqual(tracker.takePending(), []);
});
