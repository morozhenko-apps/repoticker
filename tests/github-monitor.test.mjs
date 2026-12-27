import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import {
  listAvailableInstallations, listInstalledRepositories, collectForAccount,
  REFRESH_MS, monitorRefreshDelay, startGithubMonitoring,
  mergeMetricGroup, invalidateMetricGroup
} from "../apps/desktop/ui/github-monitor.mjs";

const installation = (id, name) => ({ id, account: { login: name, type: "Organization" } });

test("single available GitHub App installation is selected automatically", async () => {
  const paths = [];
  const get = async path => {
    paths.push(path);
    if (path.startsWith("/user/installations?"))
      return { total_count: 1, installations: [installation(14, "team")] };
    if (path.startsWith("/user/installations/14/repositories?"))
      return { repositories: [{ full_name: "team/service" }] };
    throw Error("unexpected path: " + path);
  };
  const result = await collectForAccount({
    get,
    collect: async ({ org, repositories }) => {
      assert.equal(org, "team");
      assert.deepEqual(repositories, ["team/service"]);
      return { counts: { running: 2, queued: 1 },
        coverage: { jobs: true, running: true, queue: true }, errors: [] };
    },
  });
  assert.equal(result.state.counts.running, 2);
  assert.equal(result.reason, null);
  assert.equal(REFRESH_MS, 60_000);
  assert.equal(monitorRefreshDelay(10), 120_000);
  assert.equal(monitorRefreshDelay(40), 420_000);
  assert.equal(monitorRefreshDelay(100), 1_020_000);
  assert.ok(paths.some(path => path.includes("/repositories?")));
});

test("multiple installations require explicit account choice", async () => {
  const get = async path => {
    if (path.startsWith("/user/installations?"))
      return { total_count: 2, installations: [installation(1, "one"), installation(2, "two")] };
    return { repositories: [{ full_name: "two/app" }] };
  };
  const noChoice = await collectForAccount({ get });
  assert.equal(noChoice.state, null);
  assert.match(noChoice.reason, /Select a GitHub account/);
  const selected = await collectForAccount({
    get, selected: "two",
    collect: async ({ org, repositories }) => {
      assert.equal(org, "two");
      assert.deepEqual(repositories, ["two/app"]);
      return { counts: {}, coverage: {}, errors: [] };
    }
  });
  assert.ok(selected.state);
});

test("inaccessible or missing repository list cannot fabricate zero jobs", async () => {
  const get = async path => {
    if (path.startsWith("/user/installations?"))
      return { total_count: 1, installations: [installation(5, "org")] };
    return { repositories: [] };
  };
  const result = await collectForAccount({ get });
  assert.equal(result.state, null);
  assert.match(result.reason, /No accessible repositories/);
});

test("truncated >100 repository scope forces running/queue to unknown", async () => {
  const get = async path => {
    if (path.startsWith("/user/installations?"))
      return { total_count: 1, installations: [installation(9, "org")] };
    if (path.includes("page=1")) return {
      repositories: Array.from({ length: 100 }, (_, i) => ({
        full_name: "org/repo-" + i
      }))
    };
    return { repositories: [{ full_name: "org/extra" }] };
  };
  const result = await collectForAccount({
    get,
    collect: async () => ({ counts: { running: 3, queued: 7 },
      coverage: { jobs: true, running: true, queue: true }, errors: [] })
  });
  assert.equal(result.state.counts.running, null);
  assert.equal(result.state.counts.queued, null);
  assert.equal(result.state.coverage.jobs, false);
  assert.match(result.reason, /partial/);
});

test("installation pagination preserves truncation evidence", async () => {
  const get = async path => {
    const page = Number(new URLSearchParams(path.split("?")[1]).get("page"));
    assert.ok(page >= 1 && page <= 10);
    return { total_count: 1000, installations: Array.from({ length: 100 }, (_, i) => {
      const id = (page - 1) * 100 + i + 1;
      return installation(id, "org" + id);
    }) };
  };
  const result = await listAvailableInstallations(get);
  assert.equal(result.complete, false);
  assert.equal(result.items.length, 1000);
});

test("unbounded org repository sets are not silently represented as complete", async () => {
  const get = async path => path.includes("page=1")
    ? { repositories: Array.from({ length: 100 }, (_, i) =>
      ({ full_name: "team/project" + i })) }
    : { repositories: [{ full_name: "team/project100" }] };
  const result = await listInstalledRepositories(get, "team", 23);
  assert.equal(result.complete, false);
  assert.equal(result.items.length, 100);
});

test("runner-only permission denial gives a bounded diagnostic and keeps job totals", async () => {
  const get = async path => {
    if (path.startsWith("/user/installations?"))
      return { total_count: 1, installations: [installation(14, "team")] };
    if (path.startsWith("/user/installations/14/repositories?"))
      return { repositories: [{ full_name: "team/service" }] };
    throw Error("unexpected path");
  };
  const state = { counts: { busy: null, running: 4, queued: 2 },
    coverage: { runners: false, jobs: true },
    errors: [
      { scope: "runners", reason: "permission_denied" },
      { scope: "runners", reason: "incomplete" }
    ] };
  const result = await collectForAccount({ get, collect: async () => state });
  assert.equal(result.state.counts.running, 4);
  assert.equal(result.state.counts.queued, 2);
  assert.equal(result.state.counts.busy, null);
  assert.match(result.reason, /Runner inventory access denied/);
  assert.doesNotMatch(result.reason, /team\/service|token/);
});

test("rate-limited job collection shows explicit rate-limit status without fabricated zero", async () => {
  const get = async path => {
    if (path.startsWith("/user/installations?"))
      return { total_count: 1, installations: [installation(14, "team")] };
    if (path.startsWith("/user/installations/14/repositories?"))
      return { repositories: [{ full_name: "team/service" }] };
    throw Error("unexpected path");
  };
  const state = { counts: { busy: 0, running: null, queued: null },
    coverage: { runners: true, jobs: false },
    errors: [{ scope: "team/service", reason: "rate_limited" }] };
  const result = await collectForAccount({ get, collect: async () => state });
  assert.equal(result.state.counts.running, null);
  assert.match(result.reason, /API rate limited/);
});

test("monitor says Connecting after native authorization before slow data collection", async () => {
  const messages = [];
  const registered = [];
  let finishCollection;
  const collecting = new Promise(resolve => { finishCollection = resolve; });
  const collect = async () => collecting;
  const invoke = async (name, args) => {
    if (name === "github_auth_status") return { connected: true };
    if (name === "get_monitor_selection") return { github_monitor_org: "team", github_monitor_repositories: [] };
    if (name === "github_monitor_publish") {
      messages.push(args);
      return;
    }
    throw Error("unexpected command " + name);
  };
  startGithubMonitoring({
    invoke, collect,
    schedule: (callback, delay) => {
      assert.equal(delay, REFRESH_MS);
      registered.push(callback);
    },
  });
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(registered.length, 1);
  assert.deepEqual(messages.map(m => [m.connected, m.runnerState, m.message]),
    [[true, null, "Connecting to GitHub..."]]);
  finishCollection({
    state: { coverage: { jobs: true, runners: true }, counts: { running: 1 } },
    repositoryCount: 1, reason: null,
  });
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(messages.length, 2);
  assert.equal(messages[1].connected, true);
  assert.equal(messages[1].runnerState.counts.running, 1);
  assert.equal(messages[1].message, null);
});

test("disconnected native credential check never claims Connecting or authorized", async () => {
  const messages = [];
  let collectionCalls = 0;
  startGithubMonitoring({
    invoke: async (name, args) => {
      if (name === "github_auth_status") return { connected: false };
      if (name === "github_monitor_publish") messages.push(args);
      return null;
    },
    collect: async () => { collectionCalls++; },
    schedule: () => {},
  });
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(collectionCalls, 0);
  assert.deepEqual(messages.map(m => [m.connected, m.runnerState, m.message]),
    [[false, null, null]]);
});

test("GitHub monitor uses config-only scope without invoking the local Git scan", async () => {
  const native = readFileSync(
    new URL("../apps/desktop/src-tauri/src/main.rs", import.meta.url), "utf8");
  const getter = native.match(/fn get_monitor_selection\([\s\S]*?\n\}/)?.[0];
  assert.ok(getter, "read-only native monitor scope command must exist");
  assert.match(getter, /read_config\(&app\)\?/);
  assert.doesNotMatch(getter, /scan\(|git::discover|git::inspect/);
  assert.match(native, /generate_handler!\[[\s\S]*?get_monitor_selection,/);

  const commands = [];
  const published = [];
  let selectedFromCollector = null;
  startGithubMonitoring({
    invoke: async (name, args) => {
      commands.push(name);
      if (name === "github_auth_status") return { connected: true };
      if (name === "get_monitor_selection") return { github_monitor_org: "team", github_monitor_repositories: [] };
      if (name === "github_monitor_publish") {
        published.push(args);
        return;
      }
      if (name === "get_snapshot")
        throw Error("Local Git scanning must not gate remote monitoring");
      throw Error("Unexpected IPC: " + name);
    },
    collect: async ({ selected }) => {
      selectedFromCollector = selected;
      return { state: null, reason: "No accessible repositories." };
    },
    schedule: () => {},
  });
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(selectedFromCollector, "team");
  assert.equal(commands.filter(name => name === "get_monitor_selection").length, 1);
  assert.equal(commands.includes("get_snapshot"), false);
  assert.deepEqual(published.map(p => p.message),
    ["Connecting to GitHub...", "No accessible repositories."]);
});

test("first monitor startup reports only allowlisted nonsecret milestones in order", async () => {
  const stages = [];
  const pending = [];
  let release;
  const collect = () => new Promise(resolve => { release = resolve; });
  startGithubMonitoring({
    invoke: async (command, args) => {
      if (command === "github_auth_status") return { connected: true };
      if (command === "get_monitor_selection") return {
        github_monitor_org: "team", github_monitor_repositories: []
      };
      if (command === "github_monitor_publish") {
        pending.push(args);
        return null;
      }
      throw Error("Unexpected command: " + command);
    },
    collect, schedule: () => {}, onStage: stage => stages.push(stage)
  });
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(stages, ["monitor.auth_start", "monitor.auth_ready", "monitor.scope_ready"]);
  release({ state: null, reason: "No accessible repositories." });
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(stages, [
    "monitor.auth_start", "monitor.auth_ready",
    "monitor.scope_ready", "monitor.collect_ready"
  ]);
  assert.equal(pending.at(-1).message, "No accessible repositories.");
});

test("429 backoff prevents timer and forced card refresh from hitting GitHub early", async () => {
  let clock = 1000;
  let attempts = 0;
  const messages = [];
  const scheduleCallbacks = [];
  const invoke = async (name, args) => {
    if (name === "github_auth_status") return { connected: true };
    if (name === "get_monitor_selection") return { github_monitor_org: "team", github_monitor_repositories: [] };
    if (name === "github_api_cooldown_seconds") return 180;
    if (name === "github_monitor_publish") { messages.push(args); return null; }
    throw Error("Unexpected command: " + name);
  };
  const refresh = startGithubMonitoring({
    invoke, now: () => clock, schedule: fn => { scheduleCallbacks.push(fn); },
    collect: async () => {
      attempts++;
      if (attempts === 1) throw Error("GitHub API rate limited.");
      return { state: { coverage: { jobs: true }, counts: { running: 2 } },
        repositoryCount: 1, reason: null };
    }
  });
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(attempts, 1);
  assert.equal(messages.at(-1).runnerState, null);
  assert.match(messages.at(-1).message, /rate limited/);
  await refresh(true);
  assert.equal(attempts, 1, "forced refresh cannot bypass server cooldown");
  clock += 179_000;
  await refresh(true);
  assert.equal(attempts, 1);
  clock += 1_000;
  await refresh(true);
  assert.equal(attempts, 2);
  assert.equal(messages.at(-1).runnerState.counts.running, 2);
  assert.equal(scheduleCallbacks.length, 1);
});

test("partially rate-limited collection carries covered counts and honors cooldown", async () => {
  let clock = 1000;
  let calls = 0;
  const messages = [];
  const invoke = async (name, args) => {
    if (name === "github_auth_status") return { connected: true };
    if (name === "get_monitor_selection") return { github_monitor_org: "team", github_monitor_repositories: [] };
    if (name === "github_api_cooldown_seconds") return 90;
    if (name === "github_monitor_publish") { messages.push(args); return; }
    throw Error("Unexpected command: " + name);
  };
  const refresh = startGithubMonitoring({
    invoke, now: () => clock, schedule: () => {},
    collect: async () => {
      calls++;
      return { state: { counts: { busy: 1, running: null, queued: null },
        coverage: { runners: true, jobs: false } },
        failure: "rate_limited", repositoryCount: 1,
        reason: "GitHub API rate limited. Monitoring will retry on its normal schedule." };
    }
  });
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(calls, 1);
  assert.equal(messages.at(-1).runnerState.counts.busy, 1);
  assert.equal(messages.at(-1).runnerState.counts.queued, null);
  clock += 60_000;
  await refresh(true);
  assert.equal(calls, 1);
});

test("offline errors retain verified display counts without new verification", async () => {
  let calls = 0;
  const messages = [];
  const refresh = startGithubMonitoring({
    invoke: async (name, args) => {
      if (name === "github_auth_status") return { connected: true };
      if (name === "get_monitor_selection") return { github_monitor_org: "team", github_monitor_repositories: [] };
      if (name === "github_monitor_publish") { messages.push(args); return null; }
      throw Error("Unexpected command " + name);
    },
    now: () => 200_000, schedule: () => {},
    collect: async () => {
      calls++;
      if (calls === 1) return {
        state: { counts: { running: 4 }, coverage: { jobs: true } },
        repositoryCount: 1, reason: null
      };
      throw Error("GitHub API network error.");
    }
  });
  await new Promise(resolve => setImmediate(resolve));
  await refresh(true);
  assert.equal(calls, 2);
  assert.equal(messages.at(-1).connected, true);
  assert.equal(messages.at(-1).runnerState.counts.running, 4);
  assert.equal(messages.at(-1).runnerState.staleTasks, true);
  assert.match(messages.at(-1).message, /network unavailable/);
});

test("native disconnect remains immediate while REST cooldown is active", async () => {
  let connected = true;
  let attempts = 0;
  let clock = 1000;
  const listeners = new Map();
  const messages = [];
  startGithubMonitoring({
    now: () => clock, schedule: () => {},
    event: { listen: (name, callback) => { listeners.set(name, callback); } },
    invoke: async (name, args) => {
      if (name === "github_auth_status") return { connected };
      if (name === "get_monitor_selection") return { github_monitor_org: "team", github_monitor_repositories: [] };
      if (name === "github_api_cooldown_seconds") return 180;
      if (name === "github_monitor_publish") { messages.push(args); return; }
      throw Error("Unexpected command " + name);
    },
    collect: async () => {
      attempts++;
      throw Error("GitHub API rate limited.");
    }
  });
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(attempts, 1);
  connected = false;
  listeners.get("repoticker-github-auth")({ payload: { status: "disconnected" } });
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(messages.at(-1).connected, false);
  assert.equal(messages.at(-1).runnerState, null);
  assert.equal(attempts, 1, "disconnect must not request more GitHub REST data");
});

test("slow prior Monitor account response cannot overwrite newly selected account", async () => {
  const listeners = new Map();
  const pending = [];
  const selected = ["old", "new"];
  const publications = [];
  const started = [];
  const invoke = async (name, args) => {
    if (name === "github_auth_status") return { connected: true };
    if (name === "get_monitor_selection") return { github_monitor_org: selected.shift() ?? "new", github_monitor_repositories: [] };
    if (name === "github_monitor_publish") { publications.push(args); return; }
    throw Error("Unexpected IPC " + name);
  };
  startGithubMonitoring({
    invoke, schedule: () => {},
    event: { listen: (name, callback) => listeners.set(name, callback) },
    collect: ({ selected: scope }) => {
      started.push(scope);
      return new Promise(resolve => pending.push(resolve));
    }
  });
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(started, ["old"]);
  listeners.get("repoticker-github-scope-changed")();
  pending.shift()({
    state: { counts: { running: 900 }, coverage: { jobs: true } },
    repositoryCount: 1, reason: null
  });
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(started, ["old", "new"]);
  assert.ok(!publications.some(p => p.runnerState?.counts?.running === 900),
    "old account data must never become visible after scope change");
  pending.shift()({
    state: { counts: { running: 2 }, coverage: { jobs: true } },
    repositoryCount: 1, reason: null
  });
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(publications.at(-1).runnerState.counts.running, 2);
});

for (const transition of ["disconnect", "scope change"]) {
  test(`Monitor stops old installation pagination after ${transition}`, async () => {
    let connected = true;
    let selected = "old";
    let releaseFirst;
    let firstStarted;
    const started = new Promise(resolve => { firstStarted = resolve; });
    const calls = [];
    const publications = [];
    const listeners = new Map();
    const oldPage = { total_count: 101, installations: Array.from({ length: 100 }, (_, i) =>
      installation(i + 1, "old" + i)) };
    startGithubMonitoring({
      schedule: () => {},
      event: { listen: (name, callback) => listeners.set(name, callback) },
      invoke: async (name, args) => {
        if (name === "github_auth_status") return { connected };
        if (name === "get_monitor_selection") return {
          github_monitor_org: selected, github_monitor_repositories: []
        };
        if (name === "github_monitor_publish") { publications.push(args); return; }
        if (name === "relay_connection_status") return "offline";
        if (name === "github_api_monitor_interval_seconds") return 0;
        if (name === "github_api_get") {
          calls.push(args.path);
          if (calls.length === 1) {
            firstStarted();
            return new Promise(resolve => { releaseFirst = resolve; });
          }
          if (args.path === "/user/installations?per_page=100&page=1")
            return { total_count: 1, installations: [installation(101, "new")] };
          if (args.path.startsWith("/user/installations/101/repositories?"))
            return { repositories: [] };
          return oldPage;
        }
        throw Error("Unexpected IPC " + name);
      }
    });
    await started;
    if (transition === "disconnect") {
      connected = false;
      listeners.get("repoticker-github-auth")({ payload: { status: "disconnected" } });
    } else {
      selected = "new";
      listeners.get("repoticker-github-scope-changed")();
    }
    releaseFirst(oldPage);
    await new Promise(resolve => setImmediate(resolve));
    const first = "/user/installations?per_page=100&page=1";
    assert.deepEqual(calls, transition === "disconnect" ? [first] : [
      first, first, "/user/installations/101/repositories?per_page=100&page=1"
    ]);
    assert.equal(publications.at(-1).connected, transition !== "disconnect");
    assert.equal(publications.at(-1).runnerState, null);
    assert.ok(!publications.some(p => p.message?.includes("installation list incomplete")));
  });
}

test("late failed collector cannot replace disconnected auth state", async () => {
  let connected = true;
  let release;
  const messages = [];
  const listeners = new Map();
  startGithubMonitoring({
    invoke: async (name, args) => {
      if (name === "github_auth_status") return { connected };
      if (name === "get_monitor_selection") return { github_monitor_org: "team", github_monitor_repositories: [] };
      if (name === "github_monitor_publish") { messages.push(args); return; }
      throw Error("Unexpected IPC " + name);
    },
    event: { listen: (name, cb) => listeners.set(name, cb) },
    schedule: () => {},
    collect: () => new Promise((resolve, reject) => { release = reject; })
  });
  await new Promise(resolve => setImmediate(resolve));
  connected = false;
  listeners.get("repoticker-github-auth")({ payload: { status: "disconnected" } });
  release(Error("GitHub API network error."));
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(messages.at(-1).connected, false);
  assert.equal(messages.at(-1).runnerState, null);
  assert.ok(!messages.some(p => p.message?.includes("network unavailable")),
    "old errors must not replace the current disconnected presentation");
});

test("disconnect clears previous counts without waiting for a blocked collector", async () => {
  let authorized = true;
  let collectCalls = 0;
  let releaseOld;
  const writes = [];
  const handlers = new Map();
  const refresh = startGithubMonitoring({
    invoke: async (name, args) => {
      if (name === "github_auth_status") return { connected: authorized };
      if (name === "get_monitor_selection") return { github_monitor_org: "team", github_monitor_repositories: [] };
      if (name === "github_monitor_publish") { writes.push(args); return; }
      throw Error("Unexpected IPC: " + name);
    },
    event: { listen: (name, handler) => handlers.set(name, handler) },
    schedule: () => {},
    collect: async () => {
      collectCalls++;
      if (collectCalls === 1) return {
        state: { coverage: { jobs: true }, counts: { running: 4 } },
        repositoryCount: 1, reason: null
      };
      return new Promise(resolve => { releaseOld = resolve; });
    }
  });
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(writes.at(-1).runnerState.counts.running, 4);
  const pending = refresh(true);
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(typeof releaseOld, "function");
  authorized = false;
  handlers.get("repoticker-github-auth")({ payload: { status: "disconnected" } });
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(writes.at(-1).connected, false);
  assert.equal(writes.at(-1).runnerState, null);
  assert.equal(writes.at(-1).message, null);
  assert.equal(collectCalls, 2, "clearing status cannot start a second REST collection");
  releaseOld({
    state: { coverage: { jobs: true }, counts: { running: 900 } },
    repositoryCount: 1, reason: null
  });
  await pending;
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(writes.at(-1).connected, false);
  assert.ok(!writes.some(w => w.runnerState?.counts?.running === 900));
});

test("scope switch immediately clears other account counts while collection remains blocked", async () => {
  let account = "old";
  let collectCalls = 0;
  let releaseOld;
  const writes = [];
  const handlers = new Map();
  const refresh = startGithubMonitoring({
    invoke: async (name, args) => {
      if (name === "github_auth_status") return { connected: true };
      if (name === "get_monitor_selection") return { github_monitor_org: account, github_monitor_repositories: [] };
      if (name === "github_monitor_publish") { writes.push(args); return; }
      throw Error("Unexpected IPC: " + name);
    },
    event: { listen: (name, handler) => handlers.set(name, handler) },
    schedule: () => {},
    collect: async ({ selected }) => {
      collectCalls++;
      if (collectCalls === 1) return {
        state: { coverage: { jobs: true }, counts: { running: 4 } },
        repositoryCount: 1, reason: null
      };
      if (selected === "old") return new Promise(resolve => { releaseOld = resolve; });
      return { state: { coverage: { jobs: true }, counts: { running: 2 } },
        repositoryCount: 1, reason: null };
    }
  });
  await new Promise(resolve => setImmediate(resolve));
  const pending = refresh(true);
  await new Promise(resolve => setImmediate(resolve));
  account = "new";
  handlers.get("repoticker-github-scope-changed")();
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(writes.at(-1).runnerState, null);
  assert.equal(writes.at(-1).message, "Checking GitHub connection...");
  assert.equal(collectCalls, 2, "scope switch must not wait for old collector to clear metrics");
  releaseOld({
    state: { coverage: { jobs: true }, counts: { running: 900 } },
    repositoryCount: 1, reason: null
  });
  await pending;
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(writes.at(-1).runnerState.counts.running, 2);
  assert.ok(!writes.some(w => w.runnerState?.counts?.running === 900));
});

test("delayed native publication cannot overwrite later disconnect", async () => {
  let authorized = true;
  let releaseFirstWrite;
  const writes = [];
  const handlers = new Map();
  startGithubMonitoring({
    invoke: async (name, args) => {
      if (name === "github_auth_status") return { connected: authorized };
      if (name === "get_monitor_selection") return { github_monitor_org: "team", github_monitor_repositories: [] };
      if (name === "github_monitor_publish") {
        if (!releaseFirstWrite) {
          return new Promise(resolve => {
            releaseFirstWrite = () => { writes.push(args); resolve(); };
          });
        }
        writes.push(args);
        return;
      }
      throw Error("Unexpected IPC: " + name);
    },
    event: { listen: (name, handler) => handlers.set(name, handler) },
    schedule: () => {},
    collect: async () => {
      throw Error("Old collection must not be reached after disconnect");
    }
  });
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(typeof releaseFirstWrite, "function");
  authorized = false;
  handlers.get("repoticker-github-auth")({ payload: { status: "disconnected" } });
  releaseFirstWrite();
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(writes.at(-1).connected, false);
  assert.equal(writes.at(-1).runnerState, null);
  assert.ok(!writes.some(w => w.runnerState?.counts?.running === 900));
});

test("scope changes during async cooldown read cannot publish old account result", async () => {
  const listeners = new Map();
  const writes = [];
  let account = "old";
  let clock = 1_000;
  let resolveCooldown;
  const getScope = () => account;
  const refresh = startGithubMonitoring({
    now: () => clock,
    invoke: async (name, args) => {
      if (name === "github_auth_status") return { connected: true };
      if (name === "get_monitor_selection") return { github_monitor_org: getScope(), github_monitor_repositories: [] };
      if (name === "github_api_cooldown_seconds")
        return new Promise(resolve => { resolveCooldown = resolve; });
      if (name === "github_monitor_publish") { writes.push(args); return; }
      throw Error("Unexpected IPC: " + name);
    },
    event: { listen: (name, callback) => listeners.set(name, callback) },
    schedule: () => {},
    collect: async ({ selected }) => selected === "old"
      ? { state: { coverage: { jobs: false }, counts: { running: 900 } },
          failure: "rate_limited", repositoryCount: 1, reason: "Limited" }
      : { state: { coverage: { jobs: true }, counts: { running: 2 } },
          repositoryCount: 1, reason: null }
  });
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(typeof resolveCooldown, "function");
  account = "new";
  listeners.get("repoticker-github-scope-changed")();
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(writes.at(-1).runnerState, null);
  resolveCooldown(90);
  await new Promise(resolve => setImmediate(resolve));
  assert.ok(!writes.some(w => w.runnerState?.counts?.running === 900));
  // The native rate limit is global to this GitHub credential, so the
  // new account also remains unknown until the server cooldown expires.
  assert.equal(writes.at(-1).runnerState, null);
  clock += 90_000;
  await refresh(true);
  assert.equal(writes.at(-1).runnerState.counts.running, 2);
});

test("selected repositories filter Actions calls before counting jobs", async () => {
  const observed = [];
  const get = async path => {
    if (path.startsWith("/user/installations?"))
      return { total_count: 1, installations: [installation(3, "team")] };
    if (path.startsWith("/user/installations/3/repositories?"))
      return { repositories: [
        { full_name: "team/one" }, { full_name: "team/two" }
      ] };
    throw Error("Unexpected REST path");
  };
  const result = await collectForAccount({
    get, selected: "team", selectedRepositories: ["team/two"],
    collect: async ({ org, repositories }) => {
      observed.push([org, ...repositories]);
      return { counts: { running: 1, queued: 0 },
        coverage: { jobs: true }, errors: [] };
    }
  });
  assert.deepEqual(observed, [["team", "team/two"]]);
  assert.equal(result.state.counts.running, 1);
  assert.equal(result.repositoryCount, 1);
});

test("revoked selected repository never fabricates complete job counts", async () => {
  const get = async path => path.startsWith("/user/installations?")
    ? { total_count: 1, installations: [installation(3, "team")] }
    : { repositories: [{ full_name: "team/one" }] };
  let collected = false;
  const result = await collectForAccount({
    get, selected: "team", selectedRepositories: ["team/one", "team/revoked"],
    collect: async ({ repositories }) => {
      collected = true;
      assert.deepEqual(repositories, ["team/one"]);
      return { counts: { running: 0, queued: 0, idle: 2 },
        coverage: { jobs: true, runners: true }, errors: [] };
    }
  });
  assert.equal(collected, true);
  assert.equal(result.state.counts.running, null);
  assert.equal(result.state.coverage.jobs, false);
  assert.equal(result.state.counts.idle, 2);
  assert.equal(result.state.coverage.runners, true);
  assert.match(result.reason, /unavailable/);
});

test("selected repo outside first 100 remains addressable within authorized pagination", async () => {
  const get = async path => {
    if (path.startsWith("/user/installations?"))
      return { total_count: 1, installations: [installation(3, "team")] };
    if (/[?&]page=1(?:&|$)/.test(path))
      return { repositories: Array.from({ length: 100 }, (_, i) =>
        ({ full_name: "team/project" + i })) };
    return { repositories: [{ full_name: "team/target" }] };
  };
  const result = await collectForAccount({
    get, selected: "team", selectedRepositories: ["team/target"],
    collect: async ({ repositories }) => {
      assert.deepEqual(repositories, ["team/target"]);
      return { counts: { running: 0, queued: 0 },
        coverage: { jobs: true }, errors: [] };
    }
  });
  assert.equal(result.state.counts.queued, 0);
});

test("native persisted selection defaults to all and validates account ownership", () => {
  const source = readFileSync(
    new URL("../apps/desktop/src-tauri/src/main.rs", import.meta.url), "utf8"
  );
  assert.match(source, /#\[serde\(default\)\]\s*github_monitor_repositories: Vec<String>/);
  assert.match(source, /fn get_monitor_selection\([\s\S]*?read_config\(&app\)\?/);
  assert.match(source, /fn github_set_monitor_org\([\s\S]*?validate_monitor_repositories/);
  assert.match(source, /fn validate_monitor_repositories\([\s\S]*?eq_ignore_ascii_case/);
  assert.match(source, /config\.github_monitor_repositories = selected/);
  assert.match(source, /changed_account => Vec::new\(\)/);
  assert.match(source, /generate_handler!\[[\s\S]*?get_monitor_selection,/);
});


test("targeted metric merge preserves unrelated coverage, totals and checked time", () => {
  const previous = {
    scope: { organization: "team", repositories: ["team/repo"] },
    runners: [{ id: 1, name: "Old" }],
    runningJobs: [{ id: 4 }],
    queuedJobs: [{ id: 5 }],
    waitingJobs: [],
    runningByLane: { selfHosted: [{ id: 4 }] },
    queuedByLane: {},
    counts: { busy: 1, idle: 0, offline: 2, running: 3, queued: 4,
      runningSelfHosted: 2, runningGitHubHosted: 1, queuedObserved: 4 },
    coverage: { runners: true, jobs: true, running: true, queue: true,
      runningLanes: true, queuedLanes: true, unmatchedSelfHosted: 0 },
    checkedAt: "2026-10-20T12:00:00Z",
    checkedAtRunners: "2026-10-20T12:00:00Z",
    checkedAtTasks: "2026-10-20T12:10:00Z",
  };
  const runnerOnly = {
    ...previous, runners: [{ id: 2, name: "New" }],
    counts: { ...previous.counts, busy: 0, idle: 2, offline: 0,
      running: null, queued: null },
    coverage: { ...previous.coverage, jobs: false },
    checkedAtRunners: "2026-10-20T13:00:00Z",
  };
  const merged = mergeMetricGroup(previous, runnerOnly, "runners");
  assert.equal(merged.counts.busy, 0);
  assert.equal(merged.counts.running, 3);
  assert.equal(merged.counts.queued, 4);
  assert.equal(merged.coverage.jobs, true);
  assert.equal(merged.checkedAtTasks, "2026-10-20T12:10:00Z");
  assert.deepEqual(merged.runners, [{ id: 2, name: "New" }]);
  const denied = invalidateMetricGroup(merged, "tasks");
  assert.equal(denied.coverage.runners, true);
  assert.equal(denied.counts.busy, 0);
  assert.equal(denied.counts.running, null);
  assert.equal(denied.checkedAtTasks, null);
  assert.equal(denied.checkedAtRunners, "2026-10-20T13:00:00Z");
  assert.equal(invalidateMetricGroup(merged, "all"), null);
});

test("manual refresh under active cooldown does not bypass GitHub rate gate", async () => {
  let attempt = 0;
  const messages = [];
  let clock = 1000;
  const refresh = startGithubMonitoring({
    now: () => clock, schedule: () => {},
    invoke: async (name, args) => {
      if (name === "github_auth_status") return { connected: true };
      if (name === "get_monitor_selection") return { github_monitor_org: "team", github_monitor_repositories: [] };
      if (name === "github_api_cooldown_seconds") return 600;
      if (name === "github_monitor_publish") { messages.push(args); return; }
      throw Error("Unexpected command " + name);
    },
    collect: async () => {
      attempt++;
      return { repositoryCount: 1, state: {
        coverage: { runners: false, jobs: false },
        counts: { busy: null, running: null, queued: null },
        scope: { organization: "team", repositories: ["team/repo"] },
        checkedAtRunners: null, checkedAtTasks: null
      }, failure: "rate_limited", reason: "Rate limited" };
    }
  });
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(attempt, 1);
  await refresh(true, "runners");
  await refresh(true, "tasks");
  assert.equal(attempt, 1);
  assert.ok(messages.length >= 2);
  clock += 600_000;
  await refresh(true, "tasks");
  assert.equal(attempt, 2);
});


test("targeted updates preserve explicitly unknown clock without legacy fallback", () => {
  const prev = {
    checkedAt: "2026-10-20T12:00:00Z",
    checkedAtRunners: null,
    checkedAtTasks: "2026-10-20T12:15:00Z",
    runners: [], runningJobs: [], queuedJobs: [],
    counts: { busy: null, running: 1, queued: 0 },
    coverage: { runners: false, jobs: true },
  };
  const next = {
    ...prev, checkedAt: "2026-10-20T12:45:00Z",
    checkedAtTasks: "2026-10-20T12:45:00Z",
  };
  assert.equal(mergeMetricGroup(prev, next, "tasks").checkedAtRunners, null);
  assert.equal(invalidateMetricGroup(next, "runners").checkedAtRunners, null);
});

test("manual metric refresh never merges identities from a different account", () => {
  const older = {
    scope: { organization: "one", repositories: ["one/private"] },
    runners: [{ id: 10, name: "Sensitive" }],
    counts: { busy: 1, queued: 3, running: 2 },
    coverage: { runners: true, jobs: true },
    checkedAtRunners: "2026-10-20T10:00:00Z",
    checkedAtTasks: "2026-10-20T10:00:00Z",
  };
  const updated = {
    scope: { organization: "two", repositories: ["two/repo"] },
    runners: [], counts: { busy: null, queued: null, running: null },
    coverage: { runners: false, jobs: false },
    checkedAtRunners: null, checkedAtTasks: null,
  };
  assert.deepEqual(mergeMetricGroup(older, updated, "tasks"), updated);
  assert.deepEqual(mergeMetricGroup(older, updated, "runners"), updated);
});

test("provider budget extends automatic polling but manual refresh remains explicit", async () => {
  let clock = 1000;
  let collections = 0;
  const refresh = startGithubMonitoring({
    invoke: async (name) => {
      if (name === "github_auth_status") return { connected: true };
      if (name === "get_monitor_selection") return { github_monitor_org: "team", github_monitor_repositories: [] };
      if (name === "github_api_monitor_interval_seconds") return 900;
      if (name === "github_monitor_publish") return null;
      throw Error("Unexpected command " + name);
    },
    now: () => clock, schedule: () => {},
    collect: async () => {
      collections++;
      return { state: { counts: { running: 1 }, coverage: { jobs: true } }, repositoryCount: 1 };
    }
  });
  await new Promise(resolve => setImmediate(resolve));
  clock += 120_000;
  await refresh();
  assert.equal(collections, 1);
  clock += 780_000;
  await refresh();
  assert.equal(collections, 2);
  await refresh(true);
  assert.equal(collections, 3);
});

test("CI monitor delivers twelve observed notifications once across three ordinary refreshes", async () => {
  const delivered = [];
  let runs = [];
  let completedReads = 0;
  let collections = 0;
  const errors = [];
  const refresh = startGithubMonitoring({
    schedule: () => {},
    onError: error => errors.push(error),
    invoke: async (name, args) => {
      if (name === "github_auth_status") return { connected: true };
      if (name === "get_monitor_selection") return {
        github_monitor_org: "team", github_monitor_repositories: ["team/repo"],
        ci_notification_mode: "both"
      };
      if (name === "relay_connection_status") return "offline";
      if (name === "github_api_monitor_interval_seconds") return 0;
      if (name === "github_monitor_publish") return null;
      if (name === "github_api_get") {
        assert.match(args.path, /\/repos\/team\/repo\/actions\/runs\?status=completed/);
        completedReads++;
        return { workflow_runs: runs };
      }
      if (name === "ci_run_notify") { delivered.push(args); return true; }
      throw Error("Unexpected command " + name);
    },
    collect: async () => {
      collections++;
      return { repositoryCount: 1, state: {
        scope: { organization: "team", repositories: ["team/repo"] },
        coverage: { jobs: true, runners: true },
        counts: { running: 0, queued: 0, busy: 0 }, errors: [],
        checkedAtTasks: "2026-10-24T18:30:00Z",
        checkedAtRunners: "2026-10-24T18:30:00Z"
      } };
    }
  });
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(completedReads, 1);
  assert.deepEqual(delivered, []);
  runs = Array.from({ length: 12 }, (_, i) => ({
    id: i + 1, run_attempt: 1, conclusion: i % 2 ? "success" : "failure",
    updated_at: "2026-10-24T18:30:00Z"
  }));
  await refresh(true);
  assert.equal(delivered.length, 5);
  await refresh(true);
  assert.equal(delivered.length, 10);
  await refresh(true);
  assert.deepEqual(delivered.map(x => x.runId), runs.map(x => x.id));
  await refresh(true);
  assert.equal(delivered.length, 12);
  assert.equal(completedReads, 5);
  assert.equal(collections, 5);
  assert.deepEqual(errors, []);
});

test("CI monitor discards queued alerts immediately when scope changes during native notification IPC", async () => {
  const handlers = new Map();
  const delivered = [];
  let runs = [];
  let account = "team";
  let completedReads = 0;
  let changed = false;
  const refresh = startGithubMonitoring({
    schedule: () => {},
    event: { listen: (name, handler) => handlers.set(name, handler) },
    invoke: async (name, args) => {
      if (name === "github_auth_status") return { connected: true };
      if (name === "get_monitor_selection") return {
        github_monitor_org: account, github_monitor_repositories: [account + "/repo"],
        ci_notification_mode: "both"
      };
      if (name === "relay_connection_status") return "offline";
      if (name === "github_api_monitor_interval_seconds") return 0;
      if (name === "github_monitor_publish") return null;
      if (name === "github_api_get") {
        completedReads++;
        return { workflow_runs: account === "team" ? runs : [] };
      }
      if (name === "ci_run_notify") {
        delivered.push(args);
        if (!changed) {
          changed = true;
          account = "other";
          handlers.get("repoticker-github-scope-changed")();
          return false;
        }
        throw Error("Unexpected notification after scope change");
      }
      throw Error("Unexpected command " + name);
    },
    collect: async () => ({
      repositoryCount: 1, state: {
        scope: { organization: account, repositories: [account + "/repo"] },
        coverage: { jobs: true, runners: true },
        counts: { running: 0, queued: 0, busy: 0 }, errors: [],
        checkedAtTasks: "2026-10-24T18:30:00Z",
        checkedAtRunners: "2026-10-24T18:30:00Z"
      }
    })
  });
  await new Promise(resolve => setImmediate(resolve));
  runs = Array.from({ length: 12 }, (_, i) => ({
    id: i + 1, run_attempt: 1, conclusion: "failure",
    updated_at: "2026-10-24T18:30:00Z"
  }));
  await refresh(true);
  await new Promise(resolve => setImmediate(resolve));
  await refresh(true);
  assert.deepEqual(delivered.map(x => [x.repository, x.runId]), [["team/repo", 1]]);
  assert.equal(completedReads, 4, "only ordinary refresh and explicit scope reconciliation");
});
