import test from "node:test";
import assert from "node:assert/strict";
import { buildQuotaDetails, buildHoverDetails, displayRunnerName } from "../apps/desktop/ui/quota-details.mjs";
import { safeActionsJobUrl } from "../apps/desktop/ui/model.mjs";

test("legacy billing-only entrypoint shows only account types and unknown quotas", () => {
  const result = buildQuotaDetails({ counts: { running: 3, queued: 1 }, coverage: {} }, true);
  assert.deepEqual(result.sections.map(section => section.title),
    ["Organization", "Personal account"]);
  for (const section of result.sections) {
    assert.deepEqual(section.rows.map(row => row[1]), ["—", "—", "—"]);
  }
  assert.doesNotMatch(JSON.stringify(result), /Running ·|Queued ·|Runner availability|remaining/i);
});
test("unavailable runner statistics do not erase authorization", () => {
  const result = buildHoverDetails(null, "runners", true, "GitHub data unavailable");
  assert.equal(result.connected, false);
  assert.equal(result.status, "Runners unavailable");
  assert.match(result.message, /GitHub data unavailable/);
});
test("job URL validator remains restricted even though hover window is pointer-pass-through", () => {
  const bad = [
    "javascript:alert(1)", "https://github.com.evil.test/a/b/actions/runs/1/job/2",
    "https://attacker@github.com/a/b/actions/runs/1/job/2",
    "https://github.com/a/b/settings/tokens",
    "https://github.com/a/b/actions/runs/1/job/2?token=secret",
    "https://github.com/a/b/actions/runs/1/job/2#secret",
  ];
  for (const value of bad) assert.equal(safeActionsJobUrl(value), null, value);
  assert.equal(safeActionsJobUrl("https://github.com/a/b/actions/runs/1/job/2"),
    "https://github.com/a/b/actions/runs/1/job/2");
});

test("billing hover stacks only compact verified owner fields", () => {
  const details = buildQuotaDetails(null, true, null, {
    month: "2026-10",
    organization: { state: "ready", plan: "free", included: 2000,
      reported: 2791.5, remaining: null, reason: "" },
    personal: { state: "ready", plan: "pro", included: 3000,
      reported: 0, remaining: null, reason: "" },
  });
  assert.equal(details.status, "Actions · 2026-10");
  assert.deepEqual(details.sections.map(x => x.title), ["Organization", "Personal account"]);
  assert.deepEqual(details.sections[0].rows, [
    ["Plan", "free"], ["Included min", "2,000"], ["Used min (gross)", "2,791.5"]
  ]);
  assert.deepEqual(details.sections[1].rows, [
    ["Plan", "pro"], ["Included min", "3,000"], ["Used min (gross)", "0"]
  ]);
  assert.equal(details.message, "");
  assert.ok(details.sections.every(x => x.message === null));
});

test("initial credential check and data loading say Connecting, not Connect GitHub", () => {
  for (const kind of ["runners", "tasks", "billing"]) {
    const unverified = buildHoverDetails(null, kind, false, "Checking GitHub connection...");
    assert.equal(unverified.status, "Connecting");
    assert.equal(unverified.connected, false);
    assert.match(unverified.message, /Checking GitHub connection/);
    assert.doesNotMatch(unverified.message, /Connect GitHub in Settings/);
    const authorized = buildHoverDetails(null, kind, true, "Connecting to GitHub...");
    assert.equal(authorized.status, "Connecting");
    assert.match(authorized.message, /Connecting to GitHub/);
    assert.equal(authorized.sections.length, 0);
  }
  const disconnected = buildHoverDetails(null, "runners", false, null);
  assert.equal(disconnected.status, "Not connected");
  assert.match(disconnected.message, /Connect GitHub in Settings/);
  const failed = buildHoverDetails(null, "tasks", true, "GitHub API rate limited.");
  assert.equal(failed.status, "Tasks unavailable");
  assert.match(failed.message, /rate limited/);
});


test("runner names truncate by Unicode graphemes, not UTF-16 code units", () => {
  const complex = "👩‍💻";
  const combining = "e\u0301";
  assert.equal(displayRunnerName(""), "Unnamed runner");
  assert.equal(displayRunnerName(null), "Unnamed runner");
  assert.equal(displayRunnerName("  runner/東京  "), "runner/東京");
  assert.equal(displayRunnerName("a".repeat(37) + complex + "overflow"),
    "a".repeat(37) + complex);
  assert.equal(displayRunnerName("a".repeat(37) + combining + "overflow"),
    "a".repeat(37) + combining);
  assert.equal(displayRunnerName("あ".repeat(39)), "あ".repeat(38));
  assert.equal(displayRunnerName("b".repeat(45)), "b".repeat(38));
  const original = "r".repeat(37) + complex + "-private-tail";
  const state = {
    coverage: { runners: true, jobs: true },
    counts: { busy: 1, idle: 0, offline: 0, running: 1,
      queued: 0, runningGitHubHosted: 0 },
    runners: [{ id: 7, name: original }],
    runningJobs: [{ runner_id: 7 }],
  };
  const details = buildHoverDetails(state, "tasks", true);
  assert.equal(details.sections[0].rows[0][0], "r".repeat(37) + complex);
  assert.equal(details.sections[0].rows[0][1], "1");
  assert.equal(state.runners[0].name, original, "provider model must remain untouched");
});

test("task preview records fallback provenance without altering runner identities", () => {
  const state = {
    coverage: { runners: true, jobs: true },
    counts: { busy: 2, idle: 2, offline: 0, running: 2, queued: 0, runningGitHubHosted: 0 },
    runners: [
      { id: 11, name: null }, { id: 12, name: "Unnamed runner" },
      { id: 13, name: "Online" }, { id: 14, name: "  " },
      { id: 15, name: "fifth-hidden" }
    ],
    runningJobs: [{ runner_id: 11 }, { runner_id: 13 }]
  };
  const original = structuredClone(state);
  const result = buildHoverDetails(state, "tasks", true);
  const section = result.sections[0];
  assert.deepEqual(section.runnerLabelKinds, ["fallback", "provider", "provider", "fallback"]);
  assert.deepEqual(section.rows.slice(0, 4), [
    ["Unnamed runner", "1"], ["Unnamed runner", "0"],
    ["Online", "1"], ["Unnamed runner", "0"]
  ]);
  assert.deepEqual(section.rows.at(-1), ["GitHub-hosted", "0"]);
  assert.deepEqual(state, original);
  assert.equal(section.runnerLabelKinds.length, 4);
});

test("unavailable runner inventory does not synthesize an unnamed runner", () => {
  const state = { coverage: { runners: false, jobs: false },
    counts: {}, runners: [{ id: 1, name: null }], runningJobs: [] };
  const section = buildHoverDetails(state, "tasks", true).sections[0];
  assert.deepEqual(section.runnerLabelKinds, []);
  assert.deepEqual(section.rows, [["Self-hosted", "—"], ["Waiting", "—"], ["GitHub-hosted", "—"]]);
});

test("GivenWaitingJobs_WhenTaskHoverBuilt_ThenSeparateCountIsCoverageAware", () => {
  for (const [coverage, expected] of [[true, "3"], [false, "—"]]) {
    const state = { coverage: { runners: true, jobs: coverage }, counts: { waiting: 3, running: 1, queued: 2 }, runners: [], runningJobs: [] };
    const details = buildHoverDetails(state, "tasks", true);
    assert.deepEqual(details.sections[0].rows.find(([label]) => label === "Waiting"), ["Waiting", expected]);
    assert.equal(details.status, coverage ? "Tasks · Running 1 / Queued 2" : "Tasks · Running — / Queued —");
  }
});

test("GivenWaitingLabel_WhenLocalized_ThenEverySupportedLocaleHasOwnText", async () => {
  const { LOCALE_ROSTER } = await import("../apps/desktop/ui/locale-catalog.mjs");
  const { translateHoverDetails } = await import("../apps/desktop/ui/surface-i18n.mjs");
  const details = { status: "Tasks · Running 1 / Queued 2", sections: [{ title: "", rows: [["Waiting", "1"], ["Waiting", "3"]], runnerLabelKinds: ["provider"] }] };
  for (const {code} of LOCALE_ROSTER) {
    const localized = translateHoverDetails(details, code);
    assert.deepEqual(localized.sections[0].rows[0], ["Waiting", "1"]);
    assert.equal(localized.sections[0].rows[1][1], "3");
    assert.equal(localized.sections[0].rows[1][0] === "Waiting", code === "en", code);
  }
});
