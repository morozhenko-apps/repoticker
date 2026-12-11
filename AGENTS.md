# RepoTicker engineering contract

## Release contract

- Follow [the Release Contract](docs/RELEASE_CONTRACT.md) for all authorized releases and release pipeline changes. It supersedes legacy manual changelog/journal requirements; preserve mandatory packaging metadata and existing product-specific gates.

## Branch lifecycle and current development baseline

- Keep the full canonical `AGENTS.md` in `dev` only. In `main` (or `master` where applicable), retain the short release-branch entrypoint that directs agents to the latest `origin/dev:AGENTS.md`. During every authorized release merge, resolve changes or conflicts in `AGENTS.md` deliberately and verify that the release branch still contains only its entrypoint; never overwrite the canonical development guide with the entrypoint when synchronizing branches. This is a documentation rule, not authorization to promote changes or dispatch CI/deployment.

- Before starting each task or resuming interrupted work, fetch the remote refs and read the current agent instructions, relevant contracts, source and backlog from `origin/dev`. Treat it as the authoritative development baseline; do not rely on stale local refs or the release branch. If the remote baseline cannot be verified, report the limitation and do not assume it is current.
- For new implementation, testing, refactoring or documentation work, create a dedicated task branch from the verified latest `origin/dev`. Reuse an existing task branch only for its own unfinished work; reconcile concurrent changes without overwriting them. This workflow takes precedence over older direct-to-dev guidance. Merge into `dev` only within the authorized scope; promote `dev` to the release branch only with explicit owner approval.
- Never delete, force-push or rewrite `main`, `master`, `dev`, `staging`, `release/*`, the default branch or other permanent/protected branches. Never use blanket branch deletion or change repository protection settings as routine cleanup.
- After an authorized successful merge, fetch the actual remote state and verify that the task's complete intended changes are integrated, including squash/rebase merges. Confirm that the temporary branch belongs to the task, has no additional unmerged commits or local changes, is not used by another worktree/agent or dependent branch, and has no open PR. Only then delete its remote and local refs where available (without force); an already-deleted ref is acceptable. If safe deletion cannot be verified or completed, retain the branch and report why. Do not delete unrelated branches.
- Branch cleanup is part of task completion after integration, not permission to merge, push, publish or delete unmerged work. Preserve existing approval, testing, CI, security and release gates. Report remaining cleanup blockers concisely; do not create a cleanup journal.

## Read first

- [Product](docs/PRODUCT.md)
- [Architecture](docs/ARCHITECTURE.md)
- [Security](docs/SECURITY.md)
- [CI](docs/CI.md)
- [Release](docs/RELEASE.md)
- [Roadmap](docs/ROADMAP.md)
- [Documentation index](docs/README.md)


RepoTicker is a local-first Git and GitHub activity companion. These are operating rules for agents working in this repository.

## Source and branch ownership

- `dev` is the normal development branch. `main` is reserved for reviewed releases. Check the current head, active changes and open PRs before writing; never force-push or overwrite another agent's work.
- Use short-lived branches only when real concurrent ownership prevents safe edits on `dev`. Merge and clean up only after the unique changes are preserved.
- Keep implementation/config and documentation in separate commits. Fix root causes and document an architectural decision before changing invariants.
- Do not run the full stable suite after every small edit. Use focused validation during implementation and one final required gate after a coherent change batch.
- **When CI or another external build starts, stop checking it. Never poll GitHub Actions for status.** Record the exact commit and run URL, say what remains unverified and stop until the owner provides the result or another supported completion event occurs. Do not restart checks while a job is active.
- Documentation-only edits do not justify a CI run. Do not modify release tags, protected branches, signing credentials, hosted infrastructure or other products without explicit owner authorization.

## Product and security boundaries

- Git inspection is restricted to explicitly enrolled roots. Report actual branch, upstream, dirty, detached and ahead/behind state; don't invent a clean or synchronized state.
- Fetch does not change the checked-out branch. Conservative sync must never force-push, silently stash/rebase/reset, create an upstream or overwrite user changes. Abort uncertain or conflicting operations.
- Keep GitHub monitoring and Git authorization distinct. Missing permissions, stale responses and usage uncertainty remain unknown.
- Credentials belong in the OS store. Do not reveal secrets, access tokens, local paths, private repository names or CI runner inventory in logs, Issues or public docs.
- Release artifacts require platform-native acceptance, exact provenance, immutable checksums, signed APT metadata when applicable and owner approval.

## Documentation boundary

`README.md` is for users: motivation, capabilities, feedback and license. `docs/PRODUCT.md`, `docs/ARCHITECTURE.md`, `docs/SECURITY.md` and `docs/CI.md` are concise contracts. Do not append dated development diaries, GitHub run IDs, private hosting settings, signer custody, machine names, unreleased feature/status disclaimers or personal account configuration to current public documents.

Archived material can remain in Git history; a historical report is not current acceptance evidence. Keep broken links out of changed documentation, and preserve GPL/Apache obligations as applicable (RepoTicker itself is Apache 2.0).

Bug reports and improvement suggestions are welcome through Issues. Outside code contributions and unsolicited upstream PRs are not accepted; forks remain permitted by the license.

## Completion

State the actual changes, checks performed, and remaining unknowns. Never claim that unrun validation has passed.

## Repository hygiene and publication rules

- AGENTS.md is the sole repository-wide agent instruction file. Do not create AGENT.md, another agent guide or duplicate handbook. Keep only enduring instructions and links here; no task progress, historical checkpoints, release receipts, test counts, commit lists, CI run IDs, consumed approvals or infrastructure inventories. Technical contracts, durable decisions, current open risks and minimal acceptance evidence belong in their canonical topic owners.

- Never generate full repository dumps, rolling snapshots or copies of ignored/local state for routine handoffs. Preserve necessary product fixtures, provenance and release evidence without copying raw agent work logs or creating a report per run.

- Keep provider metadata to necessary logical roles, required configuration variable names and concise acceptance outcomes. Do not duplicate account/project/resource/deployment identifiers, audience values, service identities, private topology, personal paths or credential custody details in docs, comments, examples, commits, ordinary logs, attachments or replies. Preserve required executable configuration without duplication. Use existing approved restricted custody for indispensable sensitive evidence; never request secret values or private identifiers in chat, create unapproved credentials or broaden permissions to bypass missing access.

- For operational telemetry and diagnostics, collect only the minimum necessary bounded, redacted event categories, status and aggregate evidence. Do not emit raw sensitive payloads, private identifiers, credentials or arbitrary provider/exception bodies in ordinary logs. Preserve authorized product data, necessary test evidence and required security audit controls; report actual redaction gaps rather than hiding failures.

These rules bind agents, contributors and automated processes. Preserve existing
engineering, Mode A/Mode B, architecture, testing and release requirements.

- One subject has one canonical document. Update its current contract and status
  in place. Do not add session journals, intermediate reports, CI/run histories,
  command transcripts or duplicate handoffs. Create a document only for a distinct
  durable contract, decision or necessary instruction. Consolidate/remove obsolete
  material after preserving decisions, open risks, necessary reproduction evidence
  and live links/anchors; do not move unnecessary content into archive folders.
- Issues are a product backlog: one concrete defect or missing capability, impact,
  safe reproduction, expected/actual behavior, acceptance and current status.
  Closed Issues retain the problem, concise result and material verification limits.
  PRs describe the resulting change and relevant validation. Update only when the
  result changes; close completed/obsolete operational work without hiding defects.
- Never publish agent prompts/transcripts, owner operational requests, unnecessary
  internal architecture discussions, raw terminal/diagnostic logs, repeated CI
  histories, exhaustive commit/build lists or private maintenance/release procedures
  in Issues, PRs, comments or other public material.
- Review code/comments/config, documentation, Wiki, Issues, PRs, Discussions,
  commit messages, release notes, CI logs/artifacts, screenshots and attachments.
  Exclude personal machine/user names and paths, private addresses/device IDs,
  private or unrelated projects, runner/server/storage topology, cloud resource
  and account identifiers, credential names/custody details without a necessary
  public integration purpose, secret values, PII, sensitive diagnostics and
  instructions for exploiting unfixed vulnerabilities. Do not remove required
  runtime configuration as a documentation cleanup.
- Preserve public product URLs, supported platforms, necessary setup/development
  instructions, authorship, licensing, useful contributions and upstream attribution.
  Store necessary sensitive audit/operational evidence only in an approved private
  security record or restricted storage. Never store secret values in Git, even
  private Git. Keep only the smallest useful reproducibility evidence.
- Before every commit or external update, inspect actual text, staged diff and
  attachments for exposure, duplication, stale/unverified claims and unnecessary
  infrastructure references. Stop spreading an actual exposure and notify the
  owner without quoting secret values; identify required revocation/rotation.
- Cleanup authority covers only verified owner-authored unnecessary material.
  Preserve third-party reports, useful discussion and contributions; obtain separate
  permission before deleting/rewriting them. Preserve necessary conclusions in
  their canonical owner before removing comments, and retain referenced Issue IDs.
- Check historical edits, Git history, old CI logs/artifacts and release notes
  separately. Editing or closing current records does not erase old revisions,
  clones, caches or notifications. Record inaccessible/remaining surfaces. Never
  force-push, rewrite shared history or delete releases/tags without separate
  authorization. Verify authorship and exact scope before any authorized deletion.
- Hygiene never weakens implementation, tests/coverage, reproducibility, risk
  analysis, known limitations, artifact integrity or release gates. Source checks,
  compilation, tests, advisory results and actual runtime acceptance are separate
  evidence; never report an unexecuted gate as passed.
- Audit every applicable dependency stack, including runtime, development, tests,
  build, packaging, deployment, CI and retained legacy tools. Use current advisories;
  distinguish version matches from reachable product impact. Record dependency
  paths, severity, fixed versions, upgrade risks and regression requirements in the
  private security record. Apply scoped compatible fixes, update affected lockfiles
  and re-audit; do not use blind upgrades, unjustified overrides or hidden findings.
- Review architecture-relevant source risks and CI least privilege, Action pinning,
  untrusted execution, secrets and artifact integrity. Do not add periodic workflows,
  external services or automatic checks without authorization; never disable required
  protections for a green result. Prefer controlled local review at least monthly,
  before release, after material dependency/CI/architecture/security changes and on
  relevant advisories. Review cadence does not authorize scheduled automation.
- Keep dated scope, checked revisions, tools/versions, confirmed findings, fixes,
  residuals, verification limits and next actions in the existing approved private
  security record. Do not publish detailed audit findings or add a report per run.
  Completion requires the applicable stable gates and explicit current/historical
  coverage; disclose missing evidence and known flaky checks separately.
