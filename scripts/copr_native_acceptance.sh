#!/usr/bin/env bash
# Read-only provider acceptance on an isolated GitHub-hosted Fedora container.
set -Eeuo pipefail
refuse() { printf 'COPR acceptance refused: %s\n' "$1" >&2; exit 1; }
valid_version() { [[ "$1" =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ && ${#1} -le 32 ]]; }
valid_sha() { [[ "$1" =~ ^[0-9a-f]{64}$ ]]; }
valid_key() { [[ "$1" =~ ^[0-9A-F]{40}$ ]]; }
inside() {
  [[ $# == 3 && -f /.dockerenv && $(id -u) == 0 ]] || refuse 'container only'
  local version=$1 sha=$2 fpr=$3
  valid_version "$version" && valid_sha "$sha" && valid_key "$fpr" || refuse 'bad identity'
  . /etc/os-release
  [[ "$ID" == fedora && "$VERSION_ID" == 45 ]] || refuse 'unexpected Fedora major version'
  dnf -y --setopt=install_weak_deps=False install curl gnupg2
  local base='https://download.copr.fedorainfracloud.org/results/morozhenko/repoticker'
  local release='1.copr.fc45' repo='repoticker-copr-verified'
  local name="repoticker-$version-$release.x86_64"
  local work
  work=$(mktemp -d /tmp/copr-acceptance.XXXXXX)
  local cleanup_command
  # Bind only these proven container-owned paths now, while locals are in scope.
  # EXIT runs after this function returns; a deferred reference to locals becomes unset.
  printf -v cleanup_command 'rm -rf -- %q; rm -f -- %q' "$work" "/etc/yum.repos.d/$repo.repo"
  trap "$cleanup_command" EXIT
  mkdir -m 700 "$work/gnupg"
  curl -fsS --proto '=https' --max-time 60 "$base/pubkey.gpg" -o "$work/pubkey.gpg"
  local actual
  actual=$(GNUPGHOME="$work/gnupg" gpg --batch --show-keys --with-colons "$work/pubkey.gpg" | awk -F: '$1=="fpr"{print $10}')
  [[ "$actual" == "$fpr" ]] || refuse 'unexpected key fingerprint'
  rpmkeys --import "$work/pubkey.gpg"
  curl -fsSL --proto '=https' --proto-redir '=https' --max-time 90 "$base/fedora-45-x86_64/Packages/r/$name.rpm" -o "$work/package.rpm"
  printf '%s  %s\n' "$sha" "$work/package.rpm" | sha256sum --check --status || refuse 'published package digest mismatch'
  local expected="repoticker|$version|$release|x86_64" fmt='%{NAME}|%{VERSION}|%{RELEASE}|%{ARCH}'
  [[ $(rpm -qp --qf "$fmt" "$work/package.rpm") == "$expected" ]] || refuse 'unexpected RPM NEVRA'
  mkdir -m 700 "$work/rpmdb"
  rpmkeys --dbpath "$work/rpmdb" --import "$work/pubkey.gpg"
  local signature
  signature=$(rpmkeys --dbpath "$work/rpmdb" --checksig --verbose "$work/package.rpm")
  grep -Ei 'signature.*OK' <<< "$signature" || refuse 'COPR package signature not verified'
  cat > "/etc/yum.repos.d/$repo.repo" <<REPO
[$repo]
name=RepoTicker verified COPR
baseurl=$base/fedora-45-x86_64/
enabled=1
gpgcheck=1
gpgkey=file://$work/pubkey.gpg
skip_if_unavailable=False
REPO
  local location
  location=$(dnf -q repoquery --repo="$repo" --location "$name")
  [[ "$location" == "$base/fedora-45-x86_64/Packages/r/$name.rpm" ]] || refuse 'unexpected repository package location'
  ! rpm -q repoticker >/dev/null 2>&1 || refuse 'package preinstalled'
  dnf -y --setopt=install_weak_deps=False install "$name"
  [[ $(rpm -q --qf "$fmt" repoticker) == "$expected" ]] || refuse 'unexpected installed RPM'
  rpm -V repoticker
  local f output
  for f in /usr/bin/repoticker /usr/lib/repoticker/gstreamer-1.0/libgsttauriasset.so; do
    [[ -f "$f" ]] || refuse 'installed runtime missing'
    output=$(ldd -r "$f" 2>&1) || refuse 'loader check failed'
    ! grep -Eiq 'not found|undefined symbol' <<< "$output" || refuse 'runtime libraries missing'
  done
  dnf -y remove repoticker
  ! rpm -q repoticker >/dev/null 2>&1 || refuse 'removal failed'
  rm -rf -- "$work"
  rm -f -- "/etc/yum.repos.d/$repo.repo"
  [[ ! -e "$work" && ! -L "$work" && ! -e "/etc/yum.repos.d/$repo.repo" ]] || refuse 'temporary files remain'
  trap - EXIT
  printf 'PASS signed COPR RPM, exact DNF repository install, loader verification and removal\n'
}
if [[ ${1:-} == --inside ]]; then shift; inside "$@"; exit; fi
[[ $# == 3 && ${GITHUB_ACTIONS:-} == true && ${RUNNER_ENVIRONMENT:-} == github-hosted ]] || refuse 'GitHub-hosted verification only'
[[ ${GITHUB_WORKFLOW_REF:-} == morozhenko-apps/repoticker/.github/workflows/copr-release.yml@refs/heads/* ]] || refuse 'unexpected workflow'
valid_version "$1" && valid_sha "$2" && valid_key "$3" || refuse 'bad identity'
[[ ${GITHUB_RUN_ID:-} =~ ^[0-9]+$ && ${GITHUB_RUN_ATTEMPT:-} =~ ^[0-9]+$ ]] || refuse 'missing run identity'
owner="$GITHUB_RUN_ID-$GITHUB_RUN_ATTEMPT"; name="copr-acceptance-$owner"
script=$(realpath "$0")
fedora_helper="$(dirname "$script")/fedora_release_image.sh"
FEDORA=$(bash "$fedora_helper" prepare copr)
trap 'bash "$fedora_helper" cleanup copr' EXIT
if ! timeout --signal=TERM --kill-after=30s 20m docker run --rm --platform linux/amd64 --pull=never --name "$name" \
    --security-opt=no-new-privileges --label "org.copr-acceptance.owner=$owner" \
    --mount "type=bind,source=$script,target=/acceptance.sh,readonly" \
    --entrypoint /bin/bash "$FEDORA" /acceptance.sh --inside "$@"; then
  if docker container inspect "$name" >/dev/null 2>&1; then
    [[ $(docker container inspect --format '{{ index .Config.Labels "org.copr-acceptance.owner" }}' "$name") == "$owner" ]] || refuse 'unexpected container ownership'
    docker container rm -f "$name" >/dev/null
  fi
  refuse 'native transaction failed'
fi
bash "$fedora_helper" cleanup copr
trap - EXIT
