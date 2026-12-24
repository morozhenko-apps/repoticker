import { buildHoverDetails, isHoverKind } from "./quota-details.mjs";
import { mergeMonitorPresentation } from "./monitor-presentation.mjs";
import { usageHeight } from "./quota-size.mjs";
import { createBillingCache } from "./github-billing.mjs";
import { surfaceLocale, surfaceText, translateHoverDetails } from "./surface-i18n.mjs";
import { localeDirection } from "./locale-catalog.mjs";
import { disableBrowserContextMenu } from "./browser-context-menu.mjs";

disableBrowserContextMenu(document);

const byId = id => document.getElementById(id);
const invoke = (name, args = {}) => window.__TAURI__.core.invoke(name, args);
function add(parent, tag, value, cls = "") {
  const node = document.createElement(tag);
  node.textContent = String(value);
  if (cls) node.className = cls;
  parent.append(node);
  return node;
}
function line(parent, label, value, providerName = false) {
  const row = add(parent, "div", "", "quota-line");
  const name = add(row, "span", label, "quota-line-label");
  if (providerName) name.dir = "auto";
  const count = add(row, "span", value, "quota-line-value");
  count.dir = "ltr";
}
let currentLanguage = "en";
let localeRevision = 0;
let lastRawDetails = null;
let lastRunnerNameRows = 0;
function setLocale(value) {
  currentLanguage = surfaceLocale(value);
  document.documentElement.lang = currentLanguage;
  document.documentElement.dir = localeDirection(currentLanguage);
  document.querySelector(".usage-bubble").setAttribute("aria-label",
    surfaceText(currentLanguage, "GitHub Actions and usage"));
  if (currentSnapshot) paintSnapshot(currentSnapshot);
  else if (lastRawDetails) paint(lastRawDetails, lastRunnerNameRows);
}
function paint(details, runnerNameRows = 0) {
  lastRawDetails = details;
  lastRunnerNameRows = runnerNameRows;
  details = translateHoverDetails(details, currentLanguage, runnerNameRows);
  const root = byId("quota-content");
  root.className = "quota-content kind-" + activeKind;
  const title = byId("quota-title");
  if (title) title.textContent = details.status;
  root.replaceChildren();

  if (!details.connected) add(root, "span", details.message, "quota-message");
  else {
    for (const section of details.sections) {
      const block = add(root, "section", "", "quota-section");
      if (section.title) add(block, "div", section.title, "quota-section-title");
      for (const [index, [label, value]] of (section.rows || []).entries()) {
        line(block, label, value, activeKind === "tasks" && index < runnerNameRows);
      }
      if (section.message) add(block, "span", section.message, "quota-message");
    }
    if (details.message) add(root, "span", details.message, "quota-message");
  }
  // Small for disconnected state, expands only this *separate* popup when
  // there are more details. Main card always stays 390x122.
  // A disconnected tooltip is two short messages, not a scrollable 320px
  // panel. For richer connected data measure an unconstrained clone:
  // measuring the *existing* flex viewport feeds its previous size back
  // into window resizing and causes the balloon to grow indefinitely.
  let targetHeight = usageHeight(0, []);
  if (details.connected) {
    const probe = root.cloneNode(true);
    probe.removeAttribute("id");
    Object.assign(probe.style, {
      position: "fixed",
      visibility: "hidden",
      pointerEvents: "none",
      width: root.getBoundingClientRect().width + "px",
      height: "auto",
      maxHeight: "none",
      overflow: "visible",
      flex: "none",
      top: "0",
      left: "-10000px",
    });
    document.body.append(probe);
    const naturalHeight = probe.getBoundingClientRect().height;
    probe.remove();
    targetHeight = usageHeight(
      document.querySelector(".quota-header").getBoundingClientRect().height,
      [naturalHeight]
    );
  }
  void invoke("resize_usage_popup", { height: targetHeight }).catch(() => {});
}
// The hover balloon is its own Tauri WebView. Its event permission is
// deliberately scoped to usage-events.json rather than inherited from main.
let refreshId = 0;
let activeKind = "billing";
let currentSnapshot = null;
let billingState = null;
let billingScope = null;
let billingFetch = null;
let billingVersion = 0;
let subscriptionsAvailable = true;
function invalidateBilling() {
  billingVersion++;
  billingCache.clear();
  billingState = null;
  billingFetch = null;
}
const billingCache = createBillingCache({
  get: path => invoke("github_api_get", { path }),
});
function statusUnavailable(message) {
  currentSnapshot = null;
  billingScope = null;
  invalidateBilling();
  paint({ connected: false, status: "Status unavailable", message, sections: [] });
}
/** Respect explicit Settings selection; auto-selected installation lives
 * in the validated native monitor snapshot, not necessarily in config. */
export function selectedOrganization(snapshot) {
  const configured = typeof snapshot?.github_monitor_org === "string"
    ? snapshot.github_monitor_org : "";
  const monitored = typeof snapshot?.runner_state?.scope?.organization === "string"
    ? snapshot.runner_state.scope.organization : "";
  // The lightweight monitor event may arrive before its config-change
  // event. Never bill an old configured owner for a different owner's
  // newly published runner snapshot. Prefer unknown until they agree.
  if (configured && monitored &&
      configured.toLowerCase() !== monitored.toLowerCase()) return "";
  return configured || monitored;
}
function paintSnapshot(snapshot) {
  const source = snapshot.runner_state;
  const runnerNameRows = source?.coverage?.runners === true &&
    Array.isArray(source.runners) ? Math.min(source.runners.length, 4) : 0;
  paint(buildHoverDetails(source, activeKind, snapshot.connected,
    snapshot.monitor_message, billingState, currentLanguage), runnerNameRows);
}
function scheduleBilling(snapshot) {
  if (activeKind !== "billing" || snapshot.connected !== true) return;
  const scope = selectedOrganization(snapshot);
  if (billingFetch?.scope === scope) return;
  const currentVersion = billingVersion;
  const request = billingCache.load(scope, true);
  billingFetch = { scope, request };
  void request.then(value => {
    if (currentVersion === billingVersion && billingScope === scope && value) {
      billingState = value;
      if (activeKind === "billing" && currentSnapshot?.connected)
        paintSnapshot(currentSnapshot);
    }
  }).catch(() => {
    // No raw provider error crosses into a tooltip.
    if (currentVersion === billingVersion && billingScope === scope) billingState = null;
  }).finally(() => {
    if (billingFetch?.request === request) billingFetch = null;
  });
}
async function refresh() {
  if (!subscriptionsAvailable) return;
  const id = ++refreshId;
  const startLocaleRevision = localeRevision;
  try {
    // The detached popup needs only the GitHub monitor cache and
    // the persisted account selection, not a full local Git scan.
    const [remote, configuredOrg, localeConfig] = await Promise.all([
      invoke("github_monitor_snapshot"), invoke("get_monitor_scope"),
      invoke("get_settings_config").catch(() => ({ language: "en" }))
    ]);
    if (configuredOrg !== null && typeof configuredOrg !== "string")
      throw Error("Invalid monitored organization.");
    // The native hover choice is authoritative; read it last so a
    // transition during either lightweight IPC read is not undone.
    const nativeKind = await invoke("get_usage_popup_kind");
    if (id !== refreshId) return;
    if (startLocaleRevision === localeRevision)
      setLocale(localeConfig?.language);
    if (isHoverKind(nativeKind)) activeKind = nativeKind;
    currentSnapshot = mergeMonitorPresentation(currentSnapshot || {
      github_monitor_org: null, connected: false,
      runner_state: null, monitor_message: null,
    }, remote);
    currentSnapshot.github_monitor_org = configuredOrg;
    const scope = currentSnapshot.connected === true
      ? selectedOrganization(currentSnapshot) : null;
    if (billingScope !== scope || !currentSnapshot.connected) {
      invalidateBilling();
      billingScope = scope;
    }
    paintSnapshot(currentSnapshot);
    scheduleBilling(currentSnapshot);
  } catch {
    if (id === refreshId)
      statusUnavailable("Cannot read GitHub status. Reopen the balloon to retry.");
  }
}

// A manual Runners/Tasks refresh changes only the native monitor cache.
// The popup must not trigger full local Git inspection to display it.
async function refreshMonitorOnly() {
  if (!subscriptionsAvailable) return;
  if (!currentSnapshot) return refresh();
  const id = ++refreshId;
  try {
    const remote = await invoke("github_monitor_snapshot");
    const nativeKind = await invoke("get_usage_popup_kind");
    if (id !== refreshId) return;
    if (isHoverKind(nativeKind)) activeKind = nativeKind;
    currentSnapshot = mergeMonitorPresentation(currentSnapshot || {
      github_monitor_org: null, connected: false,
      runner_state: null, monitor_message: null,
    }, remote);
    const scope = currentSnapshot.connected === true
      ? selectedOrganization(currentSnapshot) : null;
    if (billingScope !== scope || !currentSnapshot.connected) {
      invalidateBilling();
      billingScope = scope;
    }
    paintSnapshot(currentSnapshot);
    scheduleBilling(currentSnapshot);
  } catch {
    if (id === refreshId) statusUnavailable("Cannot read refreshed GitHub status.");
  }
}

// Settings language changes should repaint the existing trusted model only;
// they never trigger GitHub API reads or repository scans.
async function refreshLocale() {
  const revision = ++localeRevision;
  let language = "en";
  try {
    const config = await invoke("get_settings_config");
    language = config?.language;
  } catch {
    // Keep status available with the English fallback.
  }
  if (revision === localeRevision) setLocale(language);
}

function subscriptionUnavailable(message) {
  subscriptionsAvailable = false;
  refreshId++;
  statusUnavailable(message);
}
function subscribe(eventName, handler = refresh) {
  if (!subscriptionsAvailable) return;
  const listen = window.__TAURI__?.event?.listen;
  if (typeof listen !== "function") {
    subscriptionUnavailable("GitHub Actions updates are unavailable in this window.");
    return;
  }
  void Promise.resolve()
    .then(() => listen(eventName, handler))
    .catch(() => {
      // Failed event permissions must never be displayed as a missing
      // GitHub authorization.
      subscriptionUnavailable("GitHub Actions updates cannot be subscribed to.");
    });
}
// The Rust command both stores the selected kind and explicitly evaluates
// this callback in the relocated WebView. The event is a secondary path.
function applyHoverKind(kind) {
  if (!subscriptionsAvailable || !isHoverKind(kind)) return;
  if (activeKind === kind && currentSnapshot) return;
  activeKind = kind;
  if (currentSnapshot) {
    paintSnapshot(currentSnapshot);
    scheduleBilling(currentSnapshot);
  } else {
    void refresh();
  }
}
window.__repotickerSetHoverKind = applyHoverKind;

async function onUsageShown() {
  if (!subscriptionsAvailable) return;
  // An older queued event must never repaint a newer hover selection.
  try { applyHoverKind(await invoke("get_usage_popup_kind")); }
  catch { /* Failed reconciliation is not fabricated as billing data. */ }
}
subscribe("repoticker-usage-shown", onUsageShown);
subscribe("repoticker-monitor-updated", refreshMonitorOnly);
function refreshIdentity() {
  if (!subscriptionsAvailable) return;
  statusUnavailable("Checking connection...");
  void refresh();
}
subscribe("repoticker-github-auth", refreshIdentity);
subscribe("repoticker-github-scope-changed", refreshIdentity);
subscribe("repoticker-config-changed", refreshLocale);
void refresh();
