# Verification

RepoTicker uses targeted checks during implementation and one complete
applicable stable gate before a release. A passing unit test, CI build or
packaging job does not establish native installed-app acceptance.

## Test and build gates

- JavaScript/Node tests: `node --test tests/*.test.mjs`. The maintained
  project toolchain targets Node.js 26.13.0.
- Rust: `cargo fmt --all --check`, locked core and desktop tests, and
  Clippy as required by the applicable workflow.
- Python: `python3 -m unittest discover -s tests -v` for release, CI,
  version, packaging, signature and publication source contracts.
- `Preflight` validates applicable source and Linux desktop compilation.
  The separately dispatched `Strict quality gate` runs the stable Rust,
  JS and release-contract suites.
- `Desktop acceptance candidates` builds unpublished Linux DEB/AppImage
  and Windows NSIS packages with source-provenance and checksum receipts.
  Platform-native installation, tray, settings, Git safety, credential
  handling, cancellation and clean shutdown require operator acceptance.

Focused tests are appropriate during implementation. Do not rerun the full
stable suite after every commit. An identified flaky group must be reported
and tested separately, never silently excluded from required stable checks.

## Post-merge preflight reuse

PRs retain the full applicable Preflight and required result. For ordinary
pushes, the scope job may reuse only a successful same-repository PR run
whose tested merge parents and Git tree match the actual integration and
whose five applicable jobs succeeded before merge. Direct pushes, missing
or denied evidence, skipped jobs, manual checks and release gates retain
their existing verification. The scope lookup uses bounded read-only
GitHub API calls; no added credentials, external service or storage.
A reused push does not warm trusted branch caches.

## Release and security boundaries

The version tag must match Cargo, Tauri and locked workspace versions and
target the exact approved `main` HEAD. Only the protected release workflow
may package and publish versioned files. Publication is complete only after
the public files, immutable checksums, signed APT metadata and release
receipt are verified. The Windows NSIS installer is currently unsigned.

Application, CI and bug-report logs must not contain credentials, private
repository names, personal paths, provider payloads or other private data.
Use bounded, redacted diagnostic reasons and sanitized screenshots.

A historical test run is not proof that a different source revision passed.
See [security](SECURITY.md), [architecture](ARCHITECTURE.md) and
[release](RELEASE.md) for the current durable contracts.

## Shared Settings localization contract
The custom Settings titlebar reuses the canonical `Settings` label already
provided by `CORE_TERMS` for all 20 supported locales. Feature-specific
`EXTENDED_TERMS` must not shadow this label: conflicting values cause
inconsistent WebView labels even when each translation is nonempty.
Preserve the exact locale-parity assertion and a dedicated no-shadowing
regression check. Formatting-only Rust repairs must preserve native
window behavior and pass the normal Preflight gate.

## Native QA package provenance on same-version candidates
A development acceptance DEB can have the same semantic version as the
installed production package. Running `apt install` without a reinstall
request may leave the previously installed binary intact. The unpublished
Linux QA installer must use the exact checked CI run and source SHA, verify
the DEB checksum, force a reinstall from that local DEB, and compare the
installed executable byte-for-byte with the executable inside the verified
package before launching. The package's version number alone is not
source provenance.

Installed settings and OS Keyring contents are preserved. Never bypass
the existing single-instance check or treat the existence of an executable
as proof of the candidate. If verification fails, refuse launch and keep
the diagnostic non-secret. The installer remains operator-invoked and may
replace the locally installed app only after owner acceptance of the
unpublished candidate. Do not alter release publication, signing,
protected branches or external services.

Acceptance: bash syntax, exact-package source guard, mandatory
`--reinstall`, content comparison, fail-closed mismatch, installed
runtime diagnostics and a later separate production-release gate.

## Unpublished desktop bundler diagnostics
Native acceptance is separate from the successful Rust compile and unit-test gates. On Ubuntu 24.04, a Tauri executable and DEB may build while the external AppImage `linuxdeploy` step fails. The dev-only candidate workflow sets `NO_STRIP=true` for the Linux bundling command to avoid a known incompatibility between `linuxdeploy`'s stripping tool and modern ELF relocation sections; it also enables verbose Tauri diagnostics to make future bundling failures actionable. This flag does not disable Cargo release optimization, ABI checks, or artifact integrity verification. A passing bundle still requires installed KDE acceptance.

Native Tumbleweed RPM acceptance uses an immutable linux/amd64 image
manifest from the official openSUSE registry. If upstream retires the
pinned manifest, resolve the supported replacement from the official
registry, verify the manifest digest, platform, OBS provenance and image
signature against the official openSUSE Container Signing Key before
updating the pin. Do not substitute a mutable tag, unverified mirror, or
skip the native transaction. The ordinary dev candidate workflow must
validate the replacement.

The Windows NSIS candidate depends on Tauri's verified external NSIS toolchain download. An upstream HTTP 5xx is a packaging dependency failure, not a proven application defect. Preserve Tauri's tool verification, the full NSIS build, required checksums, provenance sidecars, and fail-closed artifact upload conditions. Investigate persistent download failures rather than using unverified mirrors or skipping the packaging gate. Unpublished candidate validation never authorizes publishing or changing release branches.

## Build toolchain integrity

External GitHub Actions must reference reviewed full commit SHAs.
Keep explicit, aligned Rust and Node toolchain versions and an exact
locked Tauri CLI version across acceptance and release workflows.
Review compatible upgrades deliberately rather than allowing a mutable
action or a broad CLI version range to change the build without review.
Use the same checked Tauri CLI installer for acceptance and release. It
downloads the exact registry source archive, verifies its digest and original
lockfile, applies the reviewed lockfile-only patch, verifies the patched
digest, and installs the local source with Cargo's locked mode. Fail closed
on mismatches; never fall back to an unreviewed resolution. A CLI upgrade
requires a new archive and lockfile review, compatible dependency updates,
and native candidate validation. Remaining upstream findings must be assessed
against the enabled package formats and tracked privately.
The relay build uses a committed npm lockfile, `npm ci` and the installed
local Wrangler binary; no implicit npx installation. Keep publication Python
requirements fully version-pinned and validate the installed dependency graph.
The CLI, npm/Python graphs, system packages and external bundlers remain
separate audit scopes.

## Compatible native dependency maintenance
Keep Cargo lock changes compatible with current manifests, features and
application contracts. Use complete exact-source Preflight and re-audit the
resolved graph. Upstream maintenance and glib unsoundness warnings remain open.

## Operator signing-key backup

`scripts/provision_apt_key.sh` is an explicit local operator procedure,
not an unattended CI job. Set `REPOTICKER_SIGNING_BACKUP_DIR` to an existing
absolute path inside a currently mounted backup filesystem before invoking
the script. No personal path or default destination is embedded in source.

The provisioning script must fail closed if the variable is empty,
relative, missing or resolves to an ordinary local filesystem. A mounted
FUSE or network filesystem is required; simply finding a directory on
disk does not prove the remote backup is mounted. The script never creates
a substitute local directory. It encrypts the complete signing-key backup
before allowing a validated signing subkey to be sent to protected
GitHub environment secrets. Never print signing credentials, passphrases,
private paths or secret bytes in logs.

## WinGet updates

WinGet is an independent distribution channel. Its reusable workflow admits
only an exact successful release run and a matching public versioned installer.
Resolve the version ref as a direct commit or one annotated tag whose object ID,
tag name and commit target match the requested version and successful release
run. Reject malformed, nested or mismatched tag objects before generation.
It checks the accepted upstream catalog baseline, generates manifests with the
reviewed Microsoft manifest creator, verifies the published SHA-256 and runs
native install, upgrade, uninstall and reinstall checks on an isolated Windows
runner. A missing initial catalog entry, a current/newer catalog version or an
open submission does not authorize another submission.

The shared update gate requires the default locale manifest to retain the
canonical language-neutral product privacy policy URL (`PrivacyUrl`). Resolve
that stable URL from the product identity, verify the existing catalog
manifest and generated candidate, and reject a missing, different, or
non-HTTPS URL. Preserve any localized policy field exactly as previously
accepted. Before generation, make one bounded credential-free HTTPS check of
the canonical policy URL; verify the rendered product-specific content when
a policy or route is first introduced or changes. An HTTP success alone does
not prove policy content. Never manufacture a new binary or rewrite an accepted
version to repair missing catalog metadata; resolve it through the ordinary
metadata review before the next update.

The candidate stage has no submission credential. The optional submission job
revalidates the public release, accepted manifest baseline and exact tested
candidate. It uses a deterministic fork branch, refuses divergent mirror
history or force updates, and reconciles ambiguous responses against exact
upstream PR files. Only validated public manifests are transferred between jobs;
the exact temporary artifact is removed after verified submission.

The first pilot is manually dispatched after initial catalog acceptance.
Post-release execution and submission remain disabled until separately enabled
by the owner after pilot validation. Reuse the reviewed workflow and helper at
the same pinned implementation revision for other eligible packages. Keep
product-specific metadata in the owning backlog. An upstream PR is not catalog
acceptance, and a WinGet failure does not invalidate a successfully published
product release.
