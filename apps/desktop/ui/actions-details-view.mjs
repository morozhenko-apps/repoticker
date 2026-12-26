import { actionsDetailsModel } from "./actions-details.mjs";
import { detailText } from "./actions-details-i18n.mjs";
import { cardText } from "./card-i18n.mjs";
import { translateHoverDetails } from "./surface-i18n.mjs";

function elapsedText(seconds) {
  return seconds == null ? "—" : [Math.floor(seconds / 3600), Math.floor(seconds / 60) % 60, seconds % 60].map(n => String(n).padStart(2, "0")).join(":");
}

export function renderActionsDetails(container, state, message, locale, openJob) {
  const t = key => detailText(locale, key);
  const localizedMessage = value => translateHoverDetails({ message: value, status: "", sections: [] }, locale).message;
  const scroll = container.scrollTop;
  const focusedUrl = container.ownerDocument.activeElement?.dataset?.actionsUrl;
  let replacementFocus = null;
  container.replaceChildren();
  const append = (parent, tag, content, cls) => {
    const node = container.ownerDocument.createElement(tag);
    node.textContent = content ?? "—";
    if (cls) node.className = cls;
    parent.append(node);
    return node;
  };
  const field = (dl, title, value) => {
    append(dl, "dt", title);
    const item = append(dl, "dd", value);
    item.dir = "auto";
    return item;
  };
  const model = actionsDetailsModel(state);
  if (!model) {
    append(container, "p", message ? localizedMessage(message) : t("Monitoring data unavailable. — means unknown."));
    return;
  }
  if (message) append(container, "p", localizedMessage(message), "details-notice");
  if (model.truncated) append(container, "p", t("truncated"), "details-notice");
  const section = (name, coverage, stale, checked) => {
    const part = append(container, "section", "");
    append(part, "h3", name);
    append(part, "p", [coverage ? null : t("partial"), stale ? t("stale") : null, `${t("Checked")}: ${checked && Number.isFinite(Date.parse(checked)) ? new Date(checked).toLocaleString(locale) : "—"}`].filter(Boolean).join(" · "), "details-notice");
    return part;
  };
  const runners = section(t("Runners"), model.runnerCoverage, model.staleRunners, model.checkedAtRunners);
  for (const runner of model.runners) {
    const row = append(runners, "div", "", "details-item");
    append(row, "strong", runner.name).dir = "auto";
    const fields = append(row, "dl", "");
    field(fields, t("Runners"), runner.status === "offline" ? t("Offline") : `${t("Online")} · ${t(runner.status === "busy" ? "Busy" : "Idle")}`);
    field(fields, t("Tasks"), runner.assigned);
    field(fields, t("labels"), runner.labels?.join(", "));
  }
  if (!model.runners.length) append(runners, "p", model.runnerCoverage ? t("none") : t("partial"));
  const tasks = section(t("Tasks"), model.jobCoverage, model.staleTasks, model.checkedAtTasks);
  for (const [group, rows] of Object.entries(model.groups)) {
    append(tasks, "h4", t({running: "Running", queued: "Queued", waiting: "Waiting"}[group]));
    if (!rows.length) append(tasks, "p", model.jobCoverage ? t("none") : t("partial"));
    for (const job of rows) {
      const row = append(tasks, "div", "", "details-item");
      append(row, "strong", job.name).dir = "auto";
      const fields = append(row, "dl", "");
      field(fields, t("repository"), job.repository);
      field(fields, t("workflow"), job.workflow);
      field(fields, t("branch"), job.branch);
      field(fields, t("Runners"), [job.runner, job.lane === "selfHosted" ? t("Self-hosted") : job.lane === "githubHosted" ? t("hostedHint") : null,
        job.assignment === "unassigned" ? t("unassigned") : job.assignment === "assigned" ? t("assigned") : t("Unknown")].filter(Boolean).join(" · "));
      if (group === "running") {
        field(fields, t("step"), job.step);
        field(fields, t("elapsed"), elapsedText(job.elapsed));
      }
      field(fields, t("labels"), job.labels?.join(", "));
      if (job.url) {
        const button = append(row, "button", cardText(locale, "openGithub"), "details-link");
        button.type = "button";
        button.dataset.actionsUrl = job.url;
        if (job.url === focusedUrl) replacementFocus = button;
        button.addEventListener("click", () => openJob(job.url));
      }
    }
  }
  container.scrollTop = scroll;
  if (focusedUrl) (replacementFocus ?? container).focus({ preventScroll: true });
}
