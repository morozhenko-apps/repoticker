# RepoTicker security

RepoTicker is a local-first Git utility with optional GitHub read-only monitoring. Security reports should use [GitHub private vulnerability reporting](https://github.com/morozhenko-apps/repoticker/security/advisories/new) when available, or a private contact method. Do not publish exploits, credentials or sensitive logs in public Issues.

## Git safety

The app inspects repositories under explicitly enrolled folders. Fetch must not modify checked-out files. Safe synchronization refuses uncertain states: local changes, missing upstream, diverged history, unfinished Git operations and unsafe remote conditions. It does not silently stash, rebase, reset, force-push or override hooks. Users remain responsible for their own backups and Git permissions.

## Credentials and provider data

GitHub OAuth access and refresh tokens are handled by the native layer and stored with the operating system's credential service. They are not copied to WebView, saved as plaintext preferences, embedded in URLs or exposed in diagnostic messages.

The optional operator-owned Hybrid relay has its own OS credential entry,
separate from GitHub authorization. The owner explicitly requested inline
secret entry instead of a separate native password dialog. A new secret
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
Native Linux/Windows acceptance and real
webhook recovery must be verified before enabling Hybrid in a release.

GitHub API input/output is restricted to approved endpoints and bounded data. Permission errors, rate limits and incomplete inventories must not become an authoritative clean status or zero usage. RepoTicker does not require a developer-run login or repository hosting service.

## Post-quantum transport readiness

Native WebSocket transport currently selects the Rustls ring provider when no default provider is installed. This does not guarantee post-quantum key exchange. The presence of an AWS-LC dependency in the lockfile does not prove which provider or TLS key-exchange group was negotiated. Before claiming post-quantum transport readiness, validate a supported hybrid ML-KEM key exchange on both GitHub HTTPS and the optional relay, including fallback behavior. Local Git HTTPS/SSH transport depends on the installed Git and SSH clients. Webhook HMAC-SHA256 authentication is distinct from transport encryption.

## Local state and external services

Repository paths and status information are processed locally. Remote requests go to Git endpoints configured by the user or to GitHub when connected. The website, downloads and support pages have a separate privacy notice.

When filing a report, remove local paths, usernames, private repository identifiers, tokens, workflow contents and other personal data from logs or screenshots. For user-facing details, see the [Privacy Policy](https://morozhenko.com/repoticker/privacy-policy).
