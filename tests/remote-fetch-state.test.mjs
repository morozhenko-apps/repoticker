import test from "node:test";
import assert from "node:assert/strict";
import { syncReadyCommitCount } from "../apps/desktop/ui/view.mjs";

test("failed Fetch excludes a checkout from Safe Sync until recovery", () => {
  const repo = { upstream: "origin/dev", dirty: false, ahead: 0, behind: 3, sync_state: "behind 3" };
  assert.equal(syncReadyCommitCount([repo]), 3);
  assert.equal(syncReadyCommitCount([{ ...repo, fetch_required: true }]), 0);
  assert.equal(syncReadyCommitCount([{ ...repo, fetch_required: true }, repo]), 3);
  assert.equal(syncReadyCommitCount([{ ...repo, fetch_required: false }]), 3);
});
