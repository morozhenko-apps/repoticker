# RepoTicker releases

## Current release: v1.1.1

RepoTicker v1.1.1 was published on 13 December 2026 from the approved `main` release commit. It is the stable Linux and Windows desktop release.

- [Release notes](https://github.com/morozhenko-apps/repoticker/releases/tag/v1.1.1)
- [Linux DEB and signed APT repository](https://download.morozhenko.com/dist/RepoTicker/linux/)
- [Distribution manifest and SHA-256 hashes](https://download.morozhenko.com/dist/RepoTicker/latest.json)

The distribution contains a Linux DEB package, Linux AppImage and Windows NSIS installer. The Windows installer is **not code-signed**. Downloadable binaries are hosted in the product distribution rather than attached to the GitHub Release. Verify the published SHA-256 hash before installing.

The native RepoTicker DEB requires the operating system's Git executable,
not an optional recommendation or a bundled substitute. Declare Git as a
direct mandatory package dependency alongside the existing layer-shell
requirement. Bundle admission verifies both direct dependency relations.
The isolated Ubuntu candidate transaction checks that Git was not already
present, that package-manager installation supplies it, and that it can
initialize and resolve a synthetic checkout. Actual installed desktop
discovery remains a separate acceptance check; existing immutable packages
and publication pointers are unchanged.

## Native AppStream metadata

The next candidate includes one upstream `com.morozhenko.repoticker.metainfo.xml` for native software-center discovery. Keep the existing application ID, `repoticker.desktop`, executable and truthful tray-led interaction. The release version bump must also add its truthful AppStream release entry. Keep the candidate version, latest AppStream entry, Cargo lock and release notes aligned; bundle fixtures must use the current candidate version, not a previously published version. Validate the component offline, include identical metadata in DEB/AppImage and propagate its exact bytes and mode into the derived archive, RPM and eligible channel recipes. The previous published package and hash remain unchanged; compatibility checks for previously frozen artifacts continue to admit their exact historical inventory. Do not enable a new store or reinterpret the package format as a Flathub submission.

A separate opt-in generic desktop metadata export is available via
`python3 scripts/export_desktop_metadata.py --output <new-staging-directory>`.
It derives the reverse-DNS desktop filename, icon names and AppStream launchable
from the same current source component ID, bundled icon PNGs and release
metadata. The export validates the source identity, current release entry and
actual icon dimensions and preserves the existing source metadata except for
the launchable reference. Use it as mutually exclusive downstream packaging
input only, not as an additional installed launcher alongside the native
packages. The output contains metadata only, not binaries, installer or store
submission files. The existing native packaging and app launch, tray and
autostart behavior remain unchanged. No channel availability or approval is
implied.

## Linux archive candidate

The existing unpublished Linux acceptance job may package a TAR.GZ candidate
from the exact checksum-verified DEB payload, without compiling a second
application. Keep its executable, desktop file, icon and Tauri GStreamer
plugin unchanged, with the original license, NOTICE and a rootless launcher. Verify
architecture, package identity, explicit payload allowlist, executable modes,
and a deterministic archive/checksum. The archive requires compatible system
libraries; it is not an AppImage and does not install those dependencies or
register an automatically managed system package. Its desktop file is supplied
for future recipe-based installation, not automatically registered by the
launcher. Native launch, data-preserving update and removal must be accepted
on a supported Linux environment before enabling official delivery. Do not
change the current public v1 manifest, signed APT, protected release artifact
set, direct URLs or store submissions in this candidate stage.

The native RPM transaction runs on GitHub-hosted dev candidates and the exact-version tag-push release workflow after main-head admission; arbitrary branches, mismatched tags and non-release tag workflows remain refused. RPM and signed COPR native acceptance use the canonical fixed, Fedora-release-signed 45-1.4 x86_64 OCI archive helper, verify its exact release checksum and image config, and run only that verified local image without registry fallback. Keep the existing Fedora major, signatures, RPM checks and separate Tumbleweed gate. Review and synchronize approved new signed image bytes through [Security's distribution plan](https://github.com/morozhenko-apps/security/blob/dev/plans/DISTRIBUTION.md); archive admission is not proof of package installation.

## Linux RPM candidate

The unpublished Linux candidate may derive an amd64 RPM from the same verified
DEB and TAR.GZ bytes with a standard RPM recipe. Preserve the existing package
name, application binary, private Tauri plugin path, desktop entry, icon and
Apache license and NOTICE. Use the same offline package conformance reader and
fixtures as the other Linux candidate family. Generate ELF dependencies, including symbol-version requirements,
using RPM's dependency tooling; explicitly require the dynamically loaded tray
library and GTK/WebKit/layer-shell runtime capabilities. No maintainer scripts,
privileged installation on the build host or second application compilation.
Validate the RPM identity, files, modes, dependency metadata, checksums and
exact original payload. The hosted development candidate job uses pinned Fedora
45 and openSUSE Tumbleweed containers to check native dependency resolution,
installation, loader/symbol readback, same-version reinstall and removal.
Only the verified unsigned local candidate is exempt from a local signature
check; repository signature checks remain enabled. This does not establish
graphical launch or a real previous-version update, and cannot authorize
public download, COPR or OBS recipe submission. Candidate artifacts are retained
for one day, including verified files when a distro transaction fails. Existing DEB/AppImage, signed
APT and current public manifest remain unchanged until separate acceptance.

The next authorized forward release uses common public manifest schema 2 with
exact DEB, AppImage, verified DEB-derived TAR.GZ and RPM, and NSIS installer
descriptors, including size and SHA-256. The tag release must derive the two
additional Linux formats from the same validated DEB, verify native RPM
transactions before its aggregate gate, and transfer all exact names and
checksums. The publisher admits the full forward inventory and reads back every
immutable file before changing the pointer; historic schema 1 and schema 2
without these formats remain read-only, never rewritten at the same version. Legacy pointer admission remains read-only during transition; never
rewrite accepted same-version metadata. WinGet admission reads both existing
and new schemas and checks the exact installer descriptor; no store submission
is enabled by this source migration. TAR.GZ and RPM remain candidates only.

## Snap distribution boundary

RepoTicker remains in its native distribution channels. Snap Store, direct Snap,
Flathub and direct Flatpak delivery are excluded from the current product
distribution scope; neither Classic nor strict Snap confinement is admitted.
Preserve the complete native Git workflow instead of introducing a
reduced-functionality confined variant.

RepoTicker delegates to the user's installed Git, including enrolled working
trees, ordinary Git configuration, credential helpers and hooks. In a synthetic
Ubuntu session, a strict `home` probe could open nested repository metadata but
could not read the user's Git/SSH configuration or execute a user hook. Preserving
native Git behavior in strict confinement would require a separately designed
authority boundary. A disposable Classic prototype retained native Git authority:
the installed GUI performed Fetch and safe fast-forward pull/push and reported a
rejected hook without changing the remote. It was not a portable release candidate.
The Ubuntu 24.04 distribution WebKitGTK production library resolves helper and
injected-bundle paths to fixed system locations and lacks the developer-only
`WEBKIT_EXEC_PATH` override. Classic confinement provides no private layout to
relocate these paths; staging libraries and patching ELF RPATH/interpreters alone
cannot establish self-contained runtime parity. A separate relocated WebKit build
and maintenance would be required. Do not rely on host WebKit libraries or
unreviewed environment workarounds.

The opt-in Linux `snap-autostart` source adapter and independent `snap-portal`
credential adapter remain dormant in the ordinary native build. Preserve the
native keyring, Git behavior and OS autostart registration. If Snap is ever
reconsidered by an explicit product decision, its login registration must use
snapd's revision-owned marker and stable app command, never the transient
revision executable or the native registration. Runtime parity, portable package
and license verification, signed distribution and Store approval would remain
separate gates. No Snap or Flatpak package, pipeline, public download or Store
submission is authorized by this source preparation.

## Release contract

Release source and packages are immutable. The release workflow accepts a version tag on the exact approved `main` commit, verifies that Cargo and Tauri versions match and builds Linux and Windows packages.

The protected publisher must verify publicly readable files against their expected sizes and hashes before a version is considered published. An upload acknowledgment or a successful build alone is not publication proof. Never replace previously published versioned objects or tags.

Before an authorized release, prepare the version-bound English user-facing notes in `release/notes.json`: an object with `version` and `notes` (plain text, 1–500 Unicode characters). The tagged version and notes must match; derive changes from the actual delivered product delta and follow [the Release Contract](RELEASE_CONTRACT.md). A retry uses the same input. A missing or invalid file blocks release. Do not retain a manual notes queue.

Both platform builds must succeed before delivery. Use the exact temporary transfer artifact IDs and recheck package digests. For future releases, the text-only GitHub Release body contains the exact bounded user notes followed by deterministic version-specific Linux DEB, Linux AppImage, Linux TAR.GZ, Linux RPM and Windows installer links and their SHA-256 sidecars. Link metadata is separate from the 500-character notes limit and uses the canonical artifact filenames. No unsupported platform or mutable latest-download URL is advertised as the tagged version. Readback must confirm the expected tag, title, complete generated body, published non-draft status and absence of binary attachments. Older published notes-only releases remain unchanged; retries use their original tagged source. If it already exists and matches, do not create or edit it again; conflicting metadata requires reconciliation. Cleanup follows both public distribution verification and GitHub Release acceptance. The cleanup receipt must contain the exact five canonical packages and their checksum sidecars, including TAR.GZ and RPM; missing or extra files block deletion. It deletes only the exact temporary transfer archives. Verify the run, source revision, names and expected IDs before the first deletion. For each expected ID absent from the run listing, an exact artifact GET must establish 404 before any deletion; a partial listing cannot hide a live transfer. Each selected ID receives at most one DELETE; a direct artifact GET must then return 404, including when DELETE returns 404 for an already-removed ID. The final validated run listing may retain only stale rows whose exact identity was independently confirmed absent; any unconfirmed or mismatched release artifact blocks cleanup. Do not retry DELETE to compensate for delayed listing updates. The public updater manifest is not a temporary file.

Before the first distribution write, read the current updater pointer and both APT index representations. Reject a newer version, an equal version with a different source or package identity, and malformed or unverifiable destination state. Bind mutable writes to the exact observed object ETags. A partial publication may complete an older-to-newer transition using the original verified package bytes; do not overwrite immutable versioned files. If the existing signed APT metadata already commits to the selected indexes, verify its signature and reuse its exact bytes. When the updater pointer already identifies this release, require all immutable files and signed APT metadata to match and perform readback without rewriting the accepted distribution. An inconsistent committed release requires reconciliation. No new remote state or signature archive is created. The protected publisher remains the sole authorized writer; the separate flat index objects are not a cross-object transaction.

Keep platform-native and strict quality acceptance separate from source checks. Temporary GitHub Actions transport is public-readable and expires after one day. Upload only the exact distributable files, their checksums and a strictly validated public package descriptor. The aggregate gate freezes both artifact IDs, package SHA-256 values, source revision, version, selected platforms, disabled macOS and finalized notes in an immutable temporary manifest. Verify the manifest digest and package identities before signing or distribution; recheck the same manifest and tagged notes before GitHub metadata delivery. The publisher's verified readback receipt and metadata job result are temporary workflow state. Delete the two package archives and the manifest by exact ID after both deliveries; retries after expiry require provider reconciliation. No private signing keys, credentials, secret-bearing configuration, raw logs or debug files may enter transport. The public updater pointer remains permanent. Source and offline checks do not prove the absence of secrets inside compiled binaries or native acceptance.

Documentation of a published release is separate from confirmation that any website, installation redirect or application update is live. Those external paths must be checked independently.

## Independent COPR preparation

The product-owned `copr-release.yml` accepts an explicit completed protected
tag release run, verifies the canonical public schema 2 pointer and exact
published x86-64 TAR.GZ identity, and builds/reads back its source RPM. The
first stage is read-only except for a one-day Actions artifact containing the
verified SRPM, checksum and minimal prepared-not-submitted receipt. It cannot
publish to COPR or modify the primary release, and requires no provider
credentials. An existing legacy release or a release missing the verified
TAR.GZ must be refused, not reconstructed from a development candidate. The temporarily recovered RepoTicker 1.2.0 run is the only exception to
whole-run success: all exact build and publication jobs succeeded, the sole
failed cleanup was corrected and all temporary transfers were independently
verified absent. Pin the verified public pointer and exact run attempt; refuse
any changed pointer, job set, source or residual artifact. Remove this exception
after the next accepted release. Provider submission approval remains separate.

The separately protected first writer is manual and disabled by default. It
requires the reviewed main ref, explicit first-submit selection, an enabled
submission switch and the protected COPR environment. It consumes only the
exact prepared artifact ID and SRPM SHA, rechecks current release provenance and
an empty exact provider project, sends once and reads back the build identity.
An ambiguous submission is never retried automatically. The independent
read-only status step reports missing, pending, failed, built-unverified or
unknown; this is not repository visibility. COPR is not an enabled public
channel until provider repository readback and native acceptance succeed. The same manual workflow has a read-only
verification lane for an exact succeeded build and its original SRPM digest.
The verification lane never prepares or submits another package: it binds the
current release source, provider build, uploaded SRPM bytes, published RPM digest
and COPR signing key, then runs an isolated Fedora signed DNF transaction.
A provider response with partial source metadata is not proof of publication;
keep the precise build identity and verify available fields without repeating a POST.
Routine updates of the already verified populated RepoTicker project use the
independent workflow only after an exact successful tag-push release, with
current main, tag, repository, release metadata and public manifest identity
reconciled. The first writer remains empty-only and separately disabled.
The explicit, default-off update switch and the existing scoped protected
COPR environment admit the distinct regular writer; do not broaden provider
permissions or bypass review requirements. The owner must independently
pin the previously accepted public COPR key fingerprint. Unavailable or
changed fingerprint blocks all updates.

Admit only strict numeric upstream versions newer than every complete
provider build and current public package. Require fully paginated, stable,
known project/build inventory, an existing succeeded baseline matching the
repository metadata, no pending, unresolved, same/newer, conflicting or
unexpected records, and exact Fedora target and network policy. Recheck
the current release, exact prepared SRPM hash and inventory immediately
before the one upload. Record the release run and exact prepared public
SRPM digest in the authenticated writer job metadata and bounded intent
receipt. An existing attempt for the same release or incomplete reconciliation
blocks another POST. For earlier releases, a complete authenticated job
inventory proving that both writers were skipped is no-write evidence,
even when Actions reports the workflow as successful. A skipped upstream
job or aggregate success alone is not writer evidence. The upload is
attempted exactly once, even if its response is partial, lost or ambiguous. Use bounded read-only provider inventory comparison
against the complete pre-upload baseline: exactly one new build with
compatible returned identity is eligible for reconciliation. Missing,
contradictory, duplicate, foreign or unresolved records never establish
no-write proof. The provider may expose incomplete metadata during import;
require exact uploaded source digest before accepting the build, public
repository metadata digest and existing pinned-key signed Fedora
install/loader/removal before verified delivery.

If read-only reconciliation cannot finish in the original run, a separate
credential-free verification selects the exact failed writer run and
provider build. Re-derive the official release identity and expected SRPM
digest from the writer's authenticated run/job metadata, verify the build
and public repository through the same native gate, and bind the completed
read-only native verification job to the precise failed writer, release,
provider build and digest. A later update may proceed only with a unique
matching trusted successful receipt and no writer in that verification
run. A skipped, failed, cancelled, mismatched, replayed or foreign receipt
never clears an unresolved writer. The already independently verified
historical delivery with a legacy static writer name has one exact pinned
reconciliation outcome; no arbitrary historical exceptions. These public
identities use existing Actions run/job metadata, not a separate durable
receipt store. Only provider success plus public/native acceptance
indicates verified delivery.

The one approved catch-up for the current already published release may
use the exact original successful tag run after promotion of delivery-only
changes; verify the current main checkout is its descendant and allow only
reviewed delivery paths. Keep the same admission, single-upload and prior
attempt guards; no arbitrary historical release or manual retry lane.
Expect and reconcile each enabled store independently against its actual
version; a missing workflow, failed build or delayed acceptance is not
implicit success. Preserve the verified direct hub and existing signing. See the [common distribution
contract](https://github.com/morozhenko-apps/security/blob/dev/docs/RELEASE_CONTRACT.md#multi-channel-distribution-and-public-download-metadata).
