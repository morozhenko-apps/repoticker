# RepoTicker architecture

RepoTicker uses Tauri 2 with a Rust native desktop layer, a WebView interface and a shared Rust Git core. The app is designed for manual, local-first Git workflows and read-only GitHub monitoring.

## Local Git domain

The core inspects explicitly enrolled repository roots through installed Git. Git operations are bounded and evaluate current branch, upstream, working-tree and remote-ref state before mutation. Fetch and safe synchronization are separate actions. Safe Pull uses fast-forward-only behavior and explicitly prohibits overwriting ignored paths in the final Git merge. Unrelated ignored files do not make a checkout ineligible. A collision stops the operation without advancing the checked-out branch or changing working-tree contents or staged entries. Git's native bookkeeping (including ORIG_HEAD) may still change; do not rewrite it on failure. Safe Push must not bypass remote state or Git hooks. Pin the exact fetched upstream commit, strictly-ahead local commit, destination branch and matching fetch/push route; prove strict ancestry over the actual immutable Git objects, without replacement refs or grafts. Use an explicit destination-specific expected-old-commit lease only as a compare-and-swap constraint, never to permit a non-fast-forward or to create a missing branch. The final push retains normal Git hooks and an explicit branch-only refspec. A changed or absent remote target must not be modified; if the same local commit was independently published, report that it is already current rather than claiming a push. No retry, force refspec, wildcard lease or history rewrite.

A timed-out inherited Git output pipe triggers the existing bounded
owned-group termination and drain check. Confirmation of a signal request
and pipe closure does not certify that every descendant has already been
reaped; the operation remains an error with an unknown outcome. On Linux,
the regression checks termination of the original helper within the existing
cleanup deadline, not an instantaneous process-state sample. Concurrent Cancel requests must target each registered process group only once within their own Fetch operation. Unrelated or untargeted signal exits retain their original outcome; cancellation must not erase a successful or ordinary failed exit.

## Native desktop

Rust owns native windows, system tray, Git processes, OS notifications, settings persistence, platform autostart and secure credential access. The interface presents snapshots and user commands without direct access to credential material or arbitrary filesystem/network privileges.

### Non-secret preference persistence

The shared JSON store serializes per-process read/modify/write operations.
A valid primary remains authoritative even if its backup is unreadable.
Only absence or invalid JSON/schema permits recovery from a valid backup;
other I/O errors, failed serialization or a poisoned transaction lock fail
closed. Recovery preserves the exact backup bytes and quarantines existing
invalid primary bytes before replacement. A no-op or rejected mutation must
not rotate valid snapshots; a required read recovery is independent of the
subsequent mutation. A failed atomic rename removes only its owned staging
file. Synthetic filesystem regression fixtures exercise these boundaries and
private file permissions without using real settings or credential stores.
Physical storage exhaustion and platform-native credential/release acceptance
remain independent of these preferences tests.

## GitHub integration

GitHub Device Flow, token handling, HTTPS requests, response validation, permissions, pagination, rate limiting and conditional caching are owned by the native layer. Only bounded projected data is sent to the interface. The native monitor cache accepts the main window's display snapshot and reconstructs an allowlisted projection: only the counts, coverage, verification clocks, scope owner and bounded runner/job display fields consumed by the card and hover surface are retained. Extra properties are discarded recursively; malformed recognized values reject the whole update before mutation. Status messages use a fixed vocabulary and a bounded retry deadline. Disconnect clears the cached metrics. Native HTTPS and WSS share an explicitly initialized AWS-LC Rustls provider with hybrid ML-KEM key exchange preferred and classical fallback retained; certificate and hostname validation remain mandatory. Workflows, jobs, runners and usage data retain independent completeness states so unavailable API information is never treated as zero. Keep last verified presentation separately from live collection state, scoped to the current authorization and repository identities. Preserve it only for transient failures; clear affected data on authorization or scope changes and on verified access failures. Keep the existing verification timestamps and localize the failure explanation in the existing hover details. Rate-limit responses preserve conditional cache entries; authorization failures still invalidate them. Polling should respect the remaining provider budget and reset deadline in addition to the existing per-repository interval. Separate Git operation completion from local status refresh; revalidate affected checkouts before admitting another mutation. Each bounded Fetch worker records its own outcome and inspects its checkout before reporting completion; sequential Safe Sync does the same. The existing progress event carries the bounded repository presentation, not command output. Update only the affected enrolled row and preserve newer per-row results against scans started earlier. A final authoritative scan still reconciles membership and state; mutations remain subject to the native operation lock and safety checks. Show the pending post-operation reconciliation explicitly on Safe Sync until the current snapshot is published; keep Fetch available after operation completion. Do not report the reconciliation as Git progress or enable a mutation from an unverified snapshot. Reuse existing folder-exclusion settings and keep remote-access state independent of CI and local Git cleanliness. Validate transient failures, scope transitions, incomplete inventories, fetch recovery, exclusion and refresh races with regression tests before publication. In per-checkout reconciliation, test that a failed inspection newer than a scan retains unknown tracking state, that an authoritative later scan can recover it, and that reconciliation consumes only completed updates at or before its own start revision. Invalid completion identities must not advance that revision.

Settings separates the GitHub credential from the selected monitoring installation. A complete one-account installation inventory may initialize an absent monitoring scope automatically only for a previously authenticated session; an in-progress new Device Flow remains provisional until Settings OK so Cancel can revoke its new credential. Existing matching scopes are never rewritten on open. Multiple or incomplete inventories cannot be treated as proof of a unique account; an explicit scope change remains a draft until OK. Account data and Disconnect occupy one row; avoid duplicate authorized-status fields. Late inventory responses and failed account writes must not fabricate an active monitoring scope.


### Unfinished Actions coverage

The existing authorized account/repository collector queries every documented
nonterminal workflow-run status (queued, in_progress, requested, waiting,
pending) on the same read-only repository endpoint. Deduplicate run IDs
across separate status queries before fetching their latest jobs. Repeated or
invalid identities within a single paginated listing invalidate completeness,
even when the raw row count matches the provider total; retain observed rows
without reporting authoritative totals. The same job ID appearing in two job listings for different run or repository scopes also invalidates task completeness, even if its summary fields agree. An identical observed ID is not a second known job. Count jobs, not runs;
never invent jobs for a run that has not exposed them. If a status query or
bounded page is incomplete, job coverage remains unknown without erasing
independent runner inventory. Increase both existing request-budget estimates
for the additional status filters; keep the same global concurrency limit,
ETag cache, backoff and Hybrid reconciliation. Display waiting jobs separately
from queued and running in the existing task hover, with unknown on incomplete
coverage. No new account permissions, endpoint family, external service,
independent polling loop or persistent monitoring data.

### Actions detail drawer

The compact information control also opens a keyboard-accessible detail
drawer in the existing main WebView; pending hover transitions close before
opening the drawer. Regular popup expansion remains within the available
monitor work area when bottom anchoring would move content off-screen.
The billing hover and independent
metric refresh actions remain unchanged. The collector uses the same scoped
job pages and retains bounded job metadata from verified repository/run
requests. Only display fields (name, workflow, branch, start time, unique
active step, runner name and required labels) are projected. Derive job
links from validated repository/run/job IDs, not provider URLs; use the
existing native GitHub Actions link allowlist. Keep detail data in the
authorized main view, not the shared hover cache, and clear it immediately
on scope or authorization changes. Preserve independent runner/job coverage
and verification times; mark incomplete and stale results explicitly, never
assert an unknown assignment, queue position or scheduling cause. Elapsed
time is measured at the checked snapshot; hosted labels are a classification
hint, not proof of scheduling. Recognize only exact standard labels documented
by [GitHub](https://docs.github.com/en/actions/reference/runners/github-hosted-runners),
not arbitrary runner names that resemble an OS image. Maintain the bounded
label catalog with provider documentation; known self-hosted runner identity
or an explicit self-hosted label takes precedence, and all other labels remain
unclassified. Bound display rows and explicitly report
truncation. There is no new network route, write permission, window capability,
background poll, storage, or diagnostic payload.

Both Monitor and Settings reject a repository inventory page with a missing
or non-string projected repository identity. Such a page cannot prove an
empty or exhaustive scope, even when other rows match an explicit selection.
Continue filtering unsupported string identities and never request an
unverified repository.

An installation inventory is complete only after a short terminal page and
a consistent provider `total_count` matching the number of unique validated
installations. Missing, invalid or changing totals leave coverage incomplete;
identical overlaps never count twice. The bounded page ceiling and conflicting
identity rejection remain unchanged.

Settings installation and repository pagination belongs to its current
authorization/owner generation. Once that generation is invalidated,
discard the in-flight response and stop before requesting another page.
A new owner cannot reuse an old installation identifier or tentative
repository inventory. The active bounded page limits and persisted-draft
semantics are unchanged.

Each Monitor refresh uses the same generation boundary for every REST
request, including inventory, active jobs and completed CI observations.
An invalidated refresh may finish an already dispatched native request,
but must discard its response and never dispatch a further REST request.
The replacement refresh independently resolves the current authorization
and scope. Existing global API cooldown and page limits remain unchanged.

The detached monitor popup invalidates its old snapshot and pending billing
generation immediately on authorization/scope changes or failed monitor
reads. No old hover selection or late billing response may restore the
unverified presentation. Recover a lost snapshot only through the current
lightweight native account scope and status reads. Missing or rejected
required event subscriptions leave the popup unavailable until a new
WebView initializes; do not convert monitoring failure to disconnected or
zero usage.

Completed CI notifications retain eligible, observed run-attempt-conclusion
identities in a process-local FIFO until an ordinary trusted CI observation
can deliver the next batch of at most five. No additional polling, storage,
or provider permission is needed. A scope, mode, account or authorization
reset clears pending observations; a failed individual repository read
discards only its pending entries and requires a silent new baseline.
Native delivery still checks the current approved scope. An attempted
delivery is not automatically retried after rejection or error.

Bound the backlog by the existing maximum remembered run/attempt
identities and two eligible conclusions per identity. If the bound would
be exceeded, preserve already admitted pending entries, refuse admitting
the new observation, and surface the overflow once until admission
recovers. Unadmitted runs are not marked seen. The recent provider window
and process-local lifetime do not guarantee delivery of arbitrarily many
events during sustained overload, disconnect or exit.

## Relay authorization scope

The operator's `ALLOWED_REPOSITORIES` secret accepts exact GitHub
`owner/repo` entries or a deliberate `owner/*` entry for one GitHub
account/organization. There is no global wildcard. All paths are
canonicalized and bounded; signed webhook HMAC and raw-body validation
remain mandatory, and Worker/DO ingress, historic replay and broadcast
must use the same authorization predicate. An owner-level entry explicitly
trusts **all** current and future repositories owned by that account;
it is not equivalent to the user's narrower desktop monitoring selection.
The desktop still verifies scope through GitHub REST. A single
organization-level `workflow_run` webhook can cover future repos
without GitHub credentials, org repo inventory or automated webhook
management in the Worker.

## Operator-owned Hybrid source and UI contract

Installed desktop clients must show where to obtain their optional
Cloudflare Worker, not imply that the Worker is bundled with a DEB.
Settings shows **fixed** links to the exact GitHub Worker source directory
and deployment guide, opened in the system browser through a settings-only
native allowlist, never via a WebView-provided arbitrary URL.
During QA these links point to `dev`; switch to the reviewed `main`
source and verify them before shipping Hybrid publicly.

Settings is nonselectable except text-entry fields, the displayed
`openssl rand -hex 32` command, and the GitHub Device Flow code whose
manual copy fallback must remain usable. The relay credential mask is
never selectable or revealable. Present relay field placeholders in the
normal UI font without excessive letter spacing; provide readable
help text contrast across light, dark and high-contrast themes.

## Relay status and safe Settings locking

The GitHub org webhook and the native authenticated WebSocket are separate
trust boundaries. A native `relay_connection_status` value of `online`
only proves that the desktop established its authenticated WSS connection
to the configured Worker. It **does not prove** GitHub webhook delivery,
valid `WEBHOOK_SECRET`, or a successful workflow event. Do not show a
"webhook healthy" indicator based on the native transport phase. Failed
GitHub webhook deliveries (including ping returning HTTP 401) must be
diagnosed separately in GitHub's Recent Deliveries and the Worker ingress
HMAC validation. A stored Keyring bearer or configured URL is not proof
of a successful connection.

Settings subscribes once to the native `repoticker-relay-state` event and
reads the initial native status when opened. Ignore any late initial
read superseded by a newer event, and any result from an older Settings
open generation. Unknown/missing native IPC must never produce a connected
state. Display a clearly labeled Worker/WSS transport status in Hybrid
settings, with an accessible text label. On authenticated `online`
and when the current draft is exactly the persisted Hybrid URL with a
confirmed stored bearer, lock both the Worker URL and nonrevealable
credential mask. Leave the existing explicit Disconnect action available
(and transactional until OK). If the transport is `connecting`,
`fallback`, `polling` or unknown, unlock only the Worker URL so a user
can repair a failed endpoint; never enable viewing or changing a stored
credential in WebView. Do not auto-save edits or silently disable Simple
REST fallback.

Add regression tests for startup, transitions, late initial-state IPC,
draft URL edits, disconnected state and correct button/credential custody.
Localization must remain complete in all supported Settings locales.
Review exact-source Preflight and physical KDE/Windows Settings acceptance
before release. Keep the Worker ingress and client protocol unchanged
for this presentation-only feature.

## Relay failure classification and native Settings window

Relay transport must report only a closed set of non-sensitive failure reasons,
not raw HTTP bodies, URLs, bearer tokens, private repository names, headers
or provider error messages. Its native event and one initial status snapshot
should carry a synchronized phase and reason. Distinguish missing bearer,
Keyring failure, invalid endpoint, missing GitHub authorization/monitor scope,
HTTP 401/403/404/426/5xx, timeout/TLS/network and malformed WebSocket frames.
Use the HTTP response status from a failed WSS upgrade when available.
Record a single stable, non-secret diagnostic log line on a state/reason
transition, rather than emitting repeated logs for reconnection attempts.
Use an explicit generic desktop User-Agent for the native WebSocket handshake
so infrastructure does not classify it as an unidentified automation client.
Do not claim any particular class is the cause without native evidence.

The Settings status conveys which leg failed: desktop to Worker transport,
not GitHub webhook delivery. Remove the unrelated tooltip that only tells
users that a successful WebSocket cannot validate GitHub webhooks. A missing
Keyring secret must be distinguishable from an HTTP 401 rejection, and a
Cloudflare-side service health screenshot does not prove WSS success.
Keep independent REST CI polling fully available in Hybrid mode.

Stored Keyring credentials and current UI drafts remain distinct.
The Disconnect action must stay available whenever a stored secret exists,
regardless of transport health or source selection, and must only stage
removal until explicit Settings OK. A cancelled Settings session retains
the prior saved credential. Pending removal must never silently switch
the user's selected Hybrid source to Polling. Explicit GitHub disconnection from
a saved Hybrid configuration must not depend on relay connectivity or secret
availability when the valid saved Worker origin and relay draft are unchanged.
Commit the GitHub disconnect only on OK; preserve the independent Hybrid mode,
origin and relay credential. Do not waive validation for new or edited relay
configuration, or start a new sign-in while disconnection is pending.

On desktops where the KDE server-side titlebar still displays window-manager
minimize controls despite Tauri minimizable=false, use a small application
titlebar with only a Close control, native authenticated window drag, and
Cancel-equivalent semantics for closing. A window-manager close request must route to the same Settings Cancel controller while the window is still visible; only successful cancellation may hide it. This invalidates provisional Device Flow and releases its uncommitted credential while retaining committed authentication, and does not interrupt an active OK transaction. Failed cancellation keeps Settings open for recovery. Retain keyboard accessibility,
screen-reader labels and drafts-on-close cleanup. Size the Settings window
to show the whole normal form on common desktop work areas while clamping
its logical height to the scaled available work area on smaller screens.
No fixed height minimum may exceed that area. Keep the existing fixed width,
titlebar and footer; scroll the form independently. If the area cannot fit
the pinned chrome, form padding and one control, scroll the whole window so
all essential controls remain reachable. Keep the window within the vertical
work area where platform positioning is available.
Do not make the window impossible to reposition or close on Wayland.

## Settings information architecture and acceptance criteria

Settings must prioritize direct tasks, use consistent field/control dimensions,
and avoid redundant explanatory text, duplicated authorization widgets and nested
card borders. Organize settings by purpose: General, Local repositories, GitHub
monitoring, Event delivery and CI notifications. Conditional Worker configuration
belongs inside Event delivery, not inside a nested GitHub credential panel.
A single external deployment-guide link is sufficient. Source retrieval and
credential generation belong in that guide, not inside the application.
Labels are visible and concise; help is supplied only when a user must
complete an unfamiliar external step. All interactive controls remain
keyboard accessible, properly labelled, and contrast-safe.

Use separate facts for the two relay legs: authenticated client-to-Worker WSS
and verified GitHub-to-Worker event delivery. Do **not** display a combined
healthy state from an online WebSocket alone, a stored bearer, or the
existence of past history. A quiet organization with no recent workflow
events is *unverified*, not necessarily broken. A health endpoint would
need to expose only bounded non-sensitive receipt metadata, authenticated
with the existing bearer. The UI must distinguish unknown/unavailable from
verified, and degrade to REST without hiding the selected Hybrid mode.

The owner explicitly selected inline masked relay-secret entry instead of a
second native dialog, superseding the native-only WebView boundary. One
candidate may reside briefly in the trusted Settings WebView and cross a
Settings-only IPC boundary exactly once at explicit OK. This is a conscious
confidentiality tradeoff: JavaScript memory cannot be wiped as reliably as
Rust-owned native buffers. Never send the candidate in events, URLs, logs,
browser storage, diagnostics or responses. Clear the input immediately after
staging; the Rust draft retains OS Keyring-only persistence and zeroization.

The deployed Worker currently exposes no authenticated receipt-health
metadata. Until a new authenticated health contract is reviewed and deployed,
desktop must report webhook verification as unknown, not infer it from an
online WebSocket.

## Distribution

Linux DEB/AppImage and Windows NSIS are assembled by the release workflow. A protected signing process produces Linux APT metadata and checks immutable downloads by byte size and SHA-256. The public application does not require a developer-operated backend to manage local repositories.
