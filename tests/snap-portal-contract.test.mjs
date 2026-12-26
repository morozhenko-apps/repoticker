import test from "node:test";
import assert from "node:assert/strict";
import {readFileSync} from "node:fs";

const read = path => readFileSync(new URL("../" + path, import.meta.url), "utf8");
test("confined Secret portal is Linux opt-in and separate from native packaging", () => {
  const cargo = read("apps/desktop/src-tauri/Cargo.toml");
  const main = read("apps/desktop/src-tauri/src/main.rs");
  const portal = read("apps/desktop/src-tauri/src/snap_portal.rs");
  const preflight = read(".github/workflows/preflight.yml");
  assert.match(cargo, /snap-portal = \["dep:libsecret", "dep:zeroize"\]/);
  assert.match(cargo, /libsecret = \{[^}]*optional = true/);
  assert.match(cargo, /default = \["native-keyring"\]/);
  assert.match(cargo, /native-keyring = \["dep:keyring"\]/);
  assert.match(cargo, /keyring = \{[^}]*optional = true/);
  assert.doesNotMatch(cargo, /default\s*=\s*\[[^\]]*snap-portal/);
  assert.match(main, /#\[cfg\(all\(feature = "snap-portal", target_os = "linux"\)\)\]\s*mod snap_portal/);
  assert.match(preflight, /cargo test --locked -p repoticker --no-default-features --features snap-portal snap_portal::tests/);
  for (const path of [".github/workflows/desktop-release-candidates.yml", ".github/workflows/desktop-acceptance-candidates.yml"]) {
    assert.doesNotMatch(read(path), /snap-portal/);
  }
  const implementation = portal.split("#[cfg(test)]")[0];
  assert.doesNotMatch(implementation, /keyring::Entry|SECRET_BACKEND.*service/);
  assert.match(implementation, /get\("SECRET_BACKEND"\).*OsStr::new\("file"\)/);
  assert.match(portal, /SECRET_FILE_TEST_PASSWORD/);
  assert.match(portal, /SECRET_FILE_TEST_PATH/);
});

test("both credential domains route separately and cannot fall back to the native wallet", () => {
  for (const [file, purpose] of [["github_native.rs", "GithubLease"], ["relay_secret.rs", "RelaySecret"]]) {
    const source = read("apps/desktop/src-tauri/src/" + file);
    assert.match(source, /#\[cfg\(not\(feature = "snap-portal"\)\)\]\s*fn entry\(/);
    for (const operation of ["read", "store", "erase"]) {
      assert.match(source, new RegExp(`crate::snap_portal::${operation}\\(crate::snap_portal::Purpose::${purpose}`));
    }
  }
});
