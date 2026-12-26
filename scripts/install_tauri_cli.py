#!/usr/bin/env python3
"""Install the exact reviewed Tauri CLI graph on Linux and Windows."""
import hashlib
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import urllib.request

VERSION = "2.13.0"
ARCHIVE_SHA256 = "a2388e1c127edafac0a8cf3bfaf9e973d3b86e8aa610b78d8e8526c1cbcf93c9"
ORIGINAL_LOCK_SHA256 = "866ecfe3fc9e56f3ff4e933bd604b5115c308c4a0208c06d64f13ff84b4282f7"
PATCH_SHA256 = "b2921025cafd85b068859324023c089060a642189da5502b57d12cbe11512f9c"
PATCHED_LOCK_SHA256 = "7a0a99c4ecbb23d8404dbd342c26ce830f35abeb8755373caccfecd20ec5ce3c"
PATCH = Path(__file__).with_name("tauri-cli-lock.patch")
ARCHIVE_LIMIT = 64 * 1024 * 1024


def verify_digest(data, expected, label):
    if hashlib.sha256(data).hexdigest() != expected:
        raise ValueError(f"{label} digest mismatch")


def apply_lock_patch(source, patch, original_sha, patched_sha):
    lock = source / "Cargo.lock"
    verify_digest(lock.read_bytes(), original_sha, "Original CLI lock")
    command = ["git", "-c", "core.autocrlf=false", "-c", "core.eol=lf",
               "apply", "--no-index", "-p0"]
    subprocess.run([*command, "--check", "-"], cwd=source, input=patch, check=True)
    subprocess.run([*command, "-"], cwd=source, input=patch, check=True)
    verify_digest(lock.read_bytes(), patched_sha, "Patched CLI lock")


def install():
    patch = PATCH.read_bytes().replace(b"\r\n", b"\n")
    verify_digest(patch, PATCH_SHA256, "CLI lock patch")
    with tempfile.TemporaryDirectory(prefix="tauri-cli-") as directory:
        root = Path(directory)
        archive = root / "cli.crate"
        url = f"https://static.crates.io/crates/tauri-cli/tauri-cli-{VERSION}.crate"
        with urllib.request.urlopen(url, timeout=60) as response:
            data = response.read(ARCHIVE_LIMIT + 1)
        if len(data) > ARCHIVE_LIMIT:
            raise ValueError("CLI archive exceeds size limit")
        verify_digest(data, ARCHIVE_SHA256, "CLI source archive")
        archive.write_bytes(data)
        source = root / f"tauri-cli-{VERSION}"
        with tarfile.open(archive, "r:gz") as tar:
            tar.extractall(root, filter="data")
        apply_lock_patch(source, patch, ORIGINAL_LOCK_SHA256, PATCHED_LOCK_SHA256)
        subprocess.run(["cargo", "install", "--path", ".", "--locked", "--force"],
                       cwd=source, check=True)
        verify_digest((source / "Cargo.lock").read_bytes(),
                      PATCHED_LOCK_SHA256, "Installed CLI lock")
    print(f"Installed reviewed Tauri CLI {VERSION}")


if __name__ == "__main__":
    try:
        install()
    except (OSError, ValueError, tarfile.TarError, subprocess.CalledProcessError):
        sys.exit("Reviewed Tauri CLI installation failed")
