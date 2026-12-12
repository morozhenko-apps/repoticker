# RepoTicker releases

## Current release: v1.1.0

RepoTicker v1.1.0 was published on 17 November 2026 from the approved `main` release commit. It is the stable Linux and Windows desktop release.

- [Release notes](https://github.com/morozhenko-apps/repoticker/releases/tag/v1.1.0)
- [Linux DEB and signed APT repository](https://download.morozhenko.com/dist/RepoTicker/linux/)
- [Distribution manifest and SHA-256 hashes](https://download.morozhenko.com/dist/RepoTicker/latest.json)

The distribution contains a Linux DEB package, Linux AppImage and Windows NSIS installer. The Windows installer is **not code-signed**. Downloadable binaries are hosted in the product distribution rather than attached to the GitHub Release. Verify the published SHA-256 hash before installing.

## Release contract

Release source and packages are immutable. The release workflow accepts a version tag on the exact approved `main` commit, verifies that Cargo and Tauri versions match and builds Linux and Windows packages.

The protected publisher must verify publicly readable files against their expected sizes and hashes before a version is considered published. An upload acknowledgment or a successful build alone is not publication proof. Never replace previously published versioned objects or tags.

Before an authorized release, prepare the version-bound English user-facing notes in `release/notes.json`: an object with `version` and `notes` (plain text, 1–500 Unicode characters). The tagged version and notes must match; derive changes from the actual delivered product delta and follow [the Release Contract](RELEASE_CONTRACT.md). A retry uses the same input. A missing or invalid file blocks release. Do not retain a manual notes queue.

Both platform builds must succeed before delivery. Use the exact temporary transfer artifact IDs and recheck package digests. The text-only GitHub Release is accepted only after readback confirms the expected tag, title, notes, published non-draft status and absence of binary attachments. If it already exists and matches, do not create or edit it again; conflicting metadata requires reconciliation. Cleanup follows both public distribution verification and GitHub Release acceptance. It deletes only the exact temporary transfer archives and verifies their removal; the public updater manifest is not a temporary file.

Before the first distribution write, read the current updater pointer and both APT index representations. Reject a newer version, an equal version with a different source or package identity, and malformed or unverifiable destination state. Bind mutable writes to the exact observed object ETags. A partial publication may complete an older-to-newer transition using the original verified package bytes; do not overwrite immutable versioned files. If the existing signed APT metadata already commits to the selected indexes, verify its signature and reuse its exact bytes. When the updater pointer already identifies this release, require all immutable files and signed APT metadata to match and perform readback without rewriting the accepted distribution. An inconsistent committed release requires reconciliation. No new remote state or signature archive is created. The protected publisher remains the sole authorized writer; the separate flat index objects are not a cross-object transaction.

Keep platform-native and strict quality acceptance separate from source checks. Existing one-day transfer retention is unchanged. Do not add a public temporary manifest or expand release artifact visibility. A release must have an approved transport consistent with the shared release contract.

Documentation of a published release is separate from confirmation that any website, installation redirect or application update is live. Those external paths must be checked independently.
