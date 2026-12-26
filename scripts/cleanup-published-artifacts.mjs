#!/usr/bin/env node
// Release-only finalizer. The R2 publisher emits the receipt ONLY after
// public GET readback verifies the exact bytes. The workflow also requires
// verified GitHub Release metadata before invoking this finalizer.
import {readFileSync} from "node:fs";
import {fileURLToPath} from "node:url";
import path from "node:path";

const REPO = "morozhenko-apps/repoticker";
const BASE = "https://download.morozhenko.com/dist/RepoTicker/";
const NAMES = new Set(["repoticker-linux", "repoticker-windows"]);
const TRANSPORT_NAMES = new Set([...NAMES, "repoticker-manifest"]);
const isSha = value => typeof value === "string" && /^[0-9a-f]{64}$/.test(value);

export function validateR2Receipt(receipt) {
  if (!receipt || receipt.schema !== 1 || receipt.product !== "RepoTicker" ||
      receipt.base_url !== BASE ||
      !/^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/.test(receipt.version ?? "") ||
      !/^[0-9a-f]{40}$/.test(receipt.commit ?? "") ||
      !Array.isArray(receipt.artifacts) || receipt.artifacts.length !== 2 ||
      new Set(receipt.artifacts.map(item => item.name)).size !== 2 ||
      receipt.artifacts.some(item => !NAMES.has(item.name))) {
    throw Error("Invalid RepoTicker publication receipt or artifact scope");
  }
  // The mutable latest pointer is the final publication commit point.
  // Without verified GET body/size/checksum, no temporary source archives
  // can be deleted, even if platform binaries were already uploaded.
  const latest=receipt.latest;
  if (!latest || latest.url !== BASE + "latest.json" ||
      !isSha(latest.sha256) || latest.readback_sha256 !== latest.sha256 ||
      !Number.isSafeInteger(latest.size) || latest.size < 1 ||
      latest.readback_size !== latest.size || latest.readback_status !== 200) {
    throw Error("Missing verified final latest.json publication readback");
  }
  // r2_release.py emits one GitHub release run for BOTH handoff
  // archives; a receipt cannot splice archives from unrelated workflows.
  if (new Set(receipt.artifacts.map(item => item.run_id)).size !== 1) {
    throw Error("RepoTicker receipt archives must share the same source run");
  }
  // Only the exact artifacts emitted by r2_release.py can authorize
  // destruction of their temporary GitHub handoff archives. The public
  // R2 URL prefix alone does not prove the full platform payload exists.
  const version = receipt.version;
  const approved = {
    "repoticker-linux": [
      "linux/repoticker_" + version + "_amd64.deb",
      "linux/repoticker_" + version + "_amd64.deb.sha256",
      "linux/RepoTicker-" + version + "-linux-x64.AppImage",
      "linux/RepoTicker-" + version + "-linux-x64.AppImage.sha256",
      "linux/RepoTicker-" + version + "-linux-x64.tar.gz",
      "linux/RepoTicker-" + version + "-linux-x64.tar.gz.sha256",
      "linux/repoticker-" + version + "-1.x86_64.rpm",
      "linux/repoticker-" + version + "-1.x86_64.rpm.sha256"
    ],
    "repoticker-windows": [
      "windows/RepoTicker-Setup-" + version + "-win-x64.exe",
      "windows/RepoTicker-Setup-" + version + "-win-x64.exe.sha256"
    ]
  };
  for (const item of receipt.artifacts) {
    if (!Number.isSafeInteger(item.run_id) || item.run_id < 1 ||
        !Array.isArray(item.files) || item.files.length < 1) {
      throw Error("Missing verified R2 release files or source run");
    }
    const expectedUrls = approved[item.name].map(relative => BASE + relative);
    const actualUrls = item.files.map(file => file?.url);
    if (actualUrls.length !== expectedUrls.length ||
        new Set(actualUrls).size !== expectedUrls.length ||
        expectedUrls.some(url => !actualUrls.includes(url))) {
      throw Error("Incomplete or mismatched RepoTicker R2 platform receipt");
    }
    for (const file of item.files) {
      if (typeof file.url !== "string" ||
          !file.url.startsWith(BASE + (item.name === "repoticker-linux" ? "linux/" : "windows/")) ||
          !isSha(file.sha256) || file.readback_sha256 !== file.sha256 ||
          !Number.isSafeInteger(file.size) || file.size < 1 ||
          file.readback_size !== file.size || file.readback_status !== 200) {
        throw Error("Missing verified public R2 readback for a release file");
      }
    }
  }
  return receipt;
}

async function listRunArtifacts(run, token, request) {
  const result = [];
  for (let page = 1; page <= 10; page++) {
    const url = "https://api.github.com/repos/" + REPO +
      "/actions/runs/" + run + "/artifacts?per_page=100&page=" + page;
    const response = await request(url, {
      headers: {Authorization: "Bearer " + token, Accept:"application/vnd.github+json"},
      cache:"no-store", redirect:"error"
    });
    if (response.status !== 200) throw Error("Could not list GitHub Actions artifacts");
    const payload = await response.json();
    if (!Array.isArray(payload.artifacts) || payload.artifacts.length > 100)
      throw Error("Malformed GitHub artifact listing");
    result.push(...payload.artifacts);
    if (payload.artifacts.length < 100) return result;
  }
  throw Error("Too many artifacts for safe cleanup");
}

function selectReleaseArtifacts(artifacts, expectedIds, runId, commit) {
  const approved = [];
  for (const name of TRANSPORT_NAMES) {
    const target = {name};
    const matches = artifacts.filter(a => a.name === target.name);
    if (matches.length > 1) throw Error("Ambiguous release artifact; refusing deletion");
    if (!matches.length) continue; // idempotent after a successful prior cleanup
    const artifact = matches[0];
    if (!Number.isSafeInteger(artifact.id) || artifact.id < 1 ||
        artifact.workflow_run?.id !== runId ||
        artifact.workflow_run?.head_sha !== commit) {
      throw Error("Artifact belongs to a different build; refusing deletion");
    }
    approved.push({target, artifact});
  }
  if (new Set(approved.map(item => item.artifact.id)).size !== approved.length) {
    throw Error("Ambiguous release artifact; refusing deletion");
  }

  // Check all IDs before deleting either archive, including a renamed ID.
  for (const [name, id] of Object.entries(expectedIds)) {
    if (artifacts.some(a => a.id === id && a.name !== name) ||
        approved.some(({target, artifact}) => target.name === name && artifact.id !== id)) {
      throw Error("Release artifact identity mismatch; refusing deletion");
    }
  }
  return approved;
}

export async function deletePublishedArtifacts(receipt, token, request = fetch, expectedIds) {
  validateR2Receipt(receipt); // no DELETE without verified readback proof
  if (!token) throw Error("Missing Actions-write cleanup token");
  if (!expectedIds || Object.keys(expectedIds).length !== TRANSPORT_NAMES.size ||
      [...TRANSPORT_NAMES].some(name => !Number.isSafeInteger(expectedIds[name]) || expectedIds[name] < 1) ||
      new Set(Object.values(expectedIds)).size !== TRANSPORT_NAMES.size) {
    throw Error("Missing or ambiguous exact transfer artifact IDs");
  }
  const runId = receipt.artifacts[0].run_id;
  // Validate the complete inventory before any destructive request.
  const approved = selectReleaseArtifacts(await listRunArtifacts(runId, token, request), expectedIds, runId, receipt.commit);
  const headers = {Authorization:"Bearer " + token,Accept:"application/vnd.github+json"};
  const artifactUrl = id => "https://api.github.com/repos/" + REPO + "/actions/artifacts/" + id;
  const confirmed = new Set();
  async function confirmAbsent(id) {
    // The independently addressed endpoint, not the potentially stale run
    // inventory, must prove absence. Never accept redirects or cached results.
    const direct = await request(artifactUrl(id), {method:"GET", headers, cache:"no-store", redirect:"error"});
    if (direct.status !== 404) throw Error("Exact artifact remains or absence is unconfirmed");
    confirmed.add(id);
  }

  // A partial inventory must not authorize success while hiding a live
  // frozen ID. Verify all absent IDs before the first destructive request.
  const listed = new Set(approved.map(({artifact}) => artifact.id));
  for (const id of Object.values(expectedIds)) {
    if (!listed.has(id)) await confirmAbsent(id);
  }

  let removed = 0;
  for (const {artifact} of approved) {
    const response = await request(artifactUrl(artifact.id), {method:"DELETE", headers, redirect:"error"});
    if (response.status !== 204 && response.status !== 404) throw Error("GitHub Actions artifact cleanup failed");
    await confirmAbsent(artifact.id);
    if (response.status === 204) removed++;
  }
  const remaining = selectReleaseArtifacts(await listRunArtifacts(runId, token, request), expectedIds, runId, receipt.commit);
  if (remaining.some(({artifact}) => !confirmed.has(artifact.id))) {
    throw Error("Unconfirmed release artifact remains in GitHub Actions listing");
  }
  return removed;
}

async function main() {
  if (process.argv.length !== 4 || process.argv[2] !== "--verified-receipt") {
    throw Error("Usage: node scripts/cleanup-published-artifacts.mjs --verified-receipt PATH");
  }
  const receipt = JSON.parse(readFileSync(process.argv[3], "utf8"));
  if (String(receipt.artifacts?.[0]?.run_id) !== process.env.GITHUB_RUN_ID ||
      receipt.commit !== process.env.GITHUB_SHA ||
      "v" + receipt.version !== process.env.GITHUB_REF_NAME) {
    throw Error("Receipt does not belong to this exact release run");
  }
  const expectedIds = {"repoticker-linux": Number(process.env.LINUX_ARTIFACT_ID),
    "repoticker-windows": Number(process.env.WINDOWS_ARTIFACT_ID),
    "repoticker-manifest": Number(process.env.MANIFEST_ARTIFACT_ID)};
  const removed = await deletePublishedArtifacts(receipt, process.env.GH_TOKEN, fetch, expectedIds);
  console.log("RepoTicker: removed " + removed + " temporary GitHub archives after verified deliveries");
}
if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch(err => {console.error(err.message);process.exitCode=1;});
}
