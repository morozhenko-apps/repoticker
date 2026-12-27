# RepoTicker product

RepoTicker lives in the desktop system tray. It provides a compact overview of local Git repositories and optional GitHub activity.

## Local Git

Users explicitly enroll local folders. RepoTicker shows repository, branch, upstream, local-change and ahead/behind status. In the per-repository status cell, nonzero local ahead/behind counts take precedence over the last verified CI outcome; the conservative global Safe Sync counter still counts only eligible operations. Fetch updates remote-tracking references without editing the working tree. Safe synchronization checks Git state and declines operations that would need a merge, rebase, stash, force push or conflict resolution. Safe Pull also declines an incoming update that would overwrite ignored local files or directories; unrelated ignored files do not prevent an otherwise safe update.

The repository list can be expanded and searched. Manual Git actions show progress and an outcome for each repository. On each repository's completion, update its verified local status, branch and ahead/behind counts, remote failure state and aggregate Safe Sync count immediately, without waiting for the rest of the batch. If inspection fails, retain the discovered row with unknown branch, upstream, cleanliness and divergence rather than inventing a synchronized state. Keep it ineligible for Safe Sync until status is verified again; Fetch and a later authoritative scan remain available. The app does not silently schedule unattended repository changes. A temporarily inaccessible remote does not remove a local checkout. A confirmed remote-access failure uses a subdued existing row and its path tooltip; operation and CI failure indicators retain their existing meaning. Only an explicit user action can exclude a checkout, without deleting local files. After successful native persistence, remove the excluded row and recalculate action eligibility immediately, without waiting for Fetch or a complete local scan. Reconcile with a fresh authoritative scan; failed exclusion leaves the row visible. Git operation failures use a concise, dismissible, short-lived summary in normal layout flow, never a blocking overlay or raw command output. Existing row status and hover details preserve repository-specific failure context. A failed fetch must not authorize safe synchronization against stale refs. Remote-failure evidence is held for the current process; Fetch again after restarting. Folder exclusions reuse the existing settings, while excluding an explicitly enrolled root removes its enrollment. Duplicate folder names require an explicit choice in Settings.

## GitHub monitoring

An optional GitHub Device Flow connection can show authorized workflow jobs, self-hosted runners, account/repository scopes and usage summaries. Incomplete provider data remains unavailable or unknown rather than a fabricated zero. During a transient network or API rate-limit failure, display the last verified values for the same authorized scope without advancing their verification time. The existing hover details explain unavailable refreshes; no permanent card elements are added. Never use retained values for notifications or authorization decisions. A missing selected repository must not prevent monitoring independently accessible runners and repositories; incomplete aggregate task coverage remains unknown. Users can select native notifications for newly observed successful runs, failed runs, both or neither (off by default); the first successful monitor snapshot establishes a silent baseline, including after a provider outage.

GitHub access requires account permission and a network connection. Settings shows the authorized monitoring account and a Disconnect action on one row. A complete inventory containing one eligible account needs no redundant account picker or reconfirmation; multiple accounts require an explicit selection before changing the monitoring scope. An already authorized and unchanged connection must not need OK. RepoTicker does not host CI jobs or change GitHub repository permissions.

Settings maintains a persistent footer outside the scrollable form so
the confirmation and cancellation controls remain visible when sections
expand or the available window height is restricted. A switch to Simple
polling is committed only after the Worker origin and its Keyring
credential are verifiably cleared; Cancel does not modify them.

## Platforms and preferences

The undecorated Settings and About windows must remain visually separable
from similarly colored backgrounds in light, dark, and high-contrast themes.
Both use one shared theme-aware, one-pixel inside-viewport perimeter, without
resizing the windows, adding an OS titlebar, changing scroll geometry or
intercepting pointer events. Titlebar dragging, Close and keyboard behavior
remain unchanged.

Linux DEB/AppImage and Windows NSIS are supported distribution formats. The Windows installer is unsigned. Preferences are stored locally; GitHub credentials remain in the operating system's credential service. The product is free and open source under Apache 2.0.

## Reproducible Linux screenshots

Use the checksum-verified released Linux executable with an isolated desktop
session and an isolated RepoTicker configuration. Enroll only synthetic Git
repositories whose working-tree, upstream and ahead/behind states are produced
by real Git operations. Use local bare remotes so Fetch and Safe sync still
exercise the native implementation. Keep the system tray and application
rendering native. Capture English first, then the release's selectable UI
locales. Review the saved PNGs with the Marketing asset validator and preserve
the captured release and fixture revisions. Local capture does not need
production GitHub credentials. A populated Actions and runners capture needs
a separately verified synthetic provider account or supported fixture seam.

The capture helper requires Python with Pillow, PyAutoGUI, dbus-python and
PyGObject, plus Git, Xvfb, Openbox, xcompmgr, X11 utilities and Tesseract. Use
the public Linux release manifest to verify the DEB and compare the selected
binary to the one in that package. Run one locale at a time:

```bash
bash scripts/capture_store_assets.sh \
  --binary "$VERIFIED_LINUX_BINARY" --locale en --output "$RAW_OUTPUT" \
  --include-repository-sync
```

The helper runs the released UI in a private X11 session, with no external
network or credential-service activation. It generates six local workspaces
with known divergence, tracking and working-tree states. Fetch discovers a
second remote commit without changing the branch tip. Safe Sync then updates
the eligible behind and ahead branches while the dirty, diverged and local
branches retain their Git state. The original workspace is untouched.
The optional single-repository view shows only Atlas-Web updated while the
other eligible branch is still ahead. Use that view where the release
renders an untranslated GitHub menu item.
