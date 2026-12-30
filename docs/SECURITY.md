# RepoTicker security

RepoTicker is a local-first Git utility with optional GitHub read-only monitoring. Security reports should use [GitHub private vulnerability reporting](https://github.com/morozhenko-apps/repoticker/security/advisories/new) when available, or a private contact method. Do not publish exploits, credentials or sensitive logs in public Issues.

## Git safety

The app inspects repositories under explicitly enrolled folders. Git subprocesses resolve each selected checkout from its own repository metadata rather than inheriting repository-local environment overrides for another checkout, index, object database or command-local configuration. Normal user Git configuration and authentication remain available. Fetch must not modify checked-out files. Safe synchronization refuses uncertain states: local changes, missing upstream, diverged history, unfinished Git operations and unsafe remote conditions. This includes bisect sessions that retain the checked-out branch and clean files (such as no-checkout bisect); resolve their markers in the selected worktree and permit synchronization again only after Git clears them. An existing operation marker blocks synchronization even if it is a dangling or cyclic symbolic link. If marker metadata cannot be inspected for a reason other than absence, the repository state remains unknown and synchronization is refused. It does not silently stash, rebase, reset, force-push or override hooks. A strict fast-forward Safe Push uses only an exact branch-and-old-commit lease after an independent ancestry proof that ignores replacement and graft history. This lease rejects a remote branch change rather than authorizing forced history replacement. Users remain responsible for their own backups and Git permissions.

## Credentials and provider data

GitHub OAuth access and refresh tokens are handled by the native layer and stored with the operating system's credential service. They are not copied to WebView, saved as plaintext preferences, embedded in URLs or exposed in diagnostic messages.

The optional operator-owned Hybrid relay has its own OS credential entry,
separate from GitHub authorization. A new relay secret
briefly resides in the trusted Settings WebView and crosses an allowlisted
Settings-only IPC call on explicit OK. This weakens the previous native-only
boundary; JavaScript memory cannot be reliably zeroized. Neither the
candidate nor the real stored secret may be revealed, logged, sent to a
URL or persisted in browser storage. The saved credential remains OS-only. Changes are held in a zeroizing
native-memory Settings draft and committed to the OS credential store only
after explicit Settings OK; Cancel and window close discard uncommitted values.
The secret is never stored in `config.json`, events, URLs or logs. The OS
credential store and regular configuration are separate persistence systems:
failed writes must not be presented as a successful Hybrid activation, and
REST fallback remains available. Explicit OK with Simple polling selected
removes the saved Worker origin and the separate relay Keyring credential;
Cancel does not. Since the config store and Keyring are independent,
failure to delete the credential after switching to polling must keep
Settings open for an explicit retry, never report successful cleanup and
never reconnect the relay. GitHub OAuth credentials are not affected.
On Windows, explicit uninstaller Delete application data removes both exact
app-owned Generic credential entries (GitHub and Relay), independently of
whether the other exists. Unchecked removal and upgrade retain both. Never
enumerate or delete unrelated credentials; an unsuccessful deletion other
than absence must be reported without claiming successful cleanup.
Native Linux/Windows acceptance and real
webhook recovery must be verified before enabling Hybrid in a release.

GitHub API input/output is restricted to approved endpoints and bounded data. Permission errors, rate limits and incomplete inventories must not become an authoritative clean status or zero usage. RepoTicker does not require a developer-run login or repository hosting service.

## Confined Snap credential adapter

The optional Linux-only `snap-portal` build (`--no-default-features
--features snap-portal`) excludes the default native keyring dependency and
keeps the GitHub OAuth lease (access and refresh together) and relay credential
in distinct fixed-purpose
entries within the per-application encrypted libsecret file backend. It is not
a native keyring replacement and is not enabled in the ordinary desktop build.
The confined entrypoint must select this backend explicitly, keep HOME and
XDG configuration within the Snap revision and XDG data within the
revision-independent private directory, and reject libsecret test overrides.
Never fall back to the host Secret Service, plaintext, or native credentials.
Require explicit readback on replacement and removal; an unavailable portal
or login keyring fails closed, preserving existing authentication and Settings
transaction boundaries. A confined installation connects afresh.

This source preparation does not enable Snap packaging or distribution. Git
repository access, Git/SSH configuration and child-process authority, installed
tray, autostart, cross-revision data and signed release acceptance remain
separate gates. The ordinary Linux/Windows credential integration and Git
operations remain unchanged.

## Post-quantum transport readiness

Native HTTPS and WSS must use a consistent Rustls provider that prefers hybrid ML-KEM key exchange while preserving certificate and hostname verification and compatibility with classical-only servers. Provider configuration alone does not establish a negotiated post-quantum session. Verify actual TLS negotiation on both supported transports before making readiness claims. Local Git HTTPS/SSH transport depends on the installed Git and SSH clients. Webhook HMAC-SHA256 authentication is distinct from transport encryption.

## Local state and external services

Repository paths and status information are processed locally. Remote requests go to Git endpoints configured by the user or to GitHub when connected. The website, downloads and support pages have a separate privacy notice.

When filing a report, remove local paths, usernames, private repository identifiers, tokens, workflow contents and other personal data from logs or screenshots. For user-facing details, see the [Privacy Policy](https://morozhenko.com/repoticker/privacy-policy).

## Native diagnostics policy

Normal operation should not emit verbose hover, geometry or startup timing
traces. UI diagnostics are enabled only by an explicit
`REPOTICKER_UI_DEBUG=1` value; merely defining the variable (including
`0`) must not enable them. The separate startup and relay diagnostic flags
remain opt-in.

Native warnings may report a finite operation/stage identifier so a failed
action remains diagnosable, but must not interpolate arbitrary OS, Git,
network, provider or filesystem error strings into stderr. Redaction must not
change the action's return value, cancellation behavior, user-visible error
state or safe fallback path.

Settings command failures use a finite exact-match allowlist of public
error labels or a localized operation-specific fallback. Unexpected native
error bodies are not copied into the WebView, retained localized state or
diagnostics. Preserve failed-operation draft/retry behavior, and report
cleanup verification failure explicitly rather than claiming success.


For implementation admission, check all native warning call sites for
variable error interpolation and guard unintended debug branches.
Use focused contract tests for these invariants and one applicable final
stable/CI gate after the complete change. Do not weaken existing relay
phase/error diagnostic contracts.
