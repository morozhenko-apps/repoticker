import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const read = file => readFileSync(new URL("../" + file, import.meta.url), "utf8");
const config = JSON.parse(read("apps/desktop/src-tauri/tauri.conf.json"));
const hook = read("apps/desktop/src-tauri/windows/credential-cleanup.nsh");
const executableHook = hook.split("\n").filter(line => !line.trim().startsWith(";")).join("\n");
const credentialSource = read("apps/desktop/src-tauri/src/github_native.rs");
const sessionSource = read("apps/desktop/src-tauri/src/github_session.rs");
const relaySource = read("apps/desktop/src-tauri/src/relay_secret.rs");

const service = credentialSource.match(/const KEYRING_SERVICE: &str = "([^"]+)"/)?.[1];
const username = credentialSource.match(/const KEYRING_USER: &str = "([^"]+)"/)?.[1];
const relayService = relaySource.match(/const SERVICE: &str = "([^"]+)"/)?.[1];
const relayAccount = relaySource.match(/const ACCOUNT: &str = "([^"]+)"/)?.[1];

test("NSIS uses the official post-uninstall hook without forking Tauri's template", () => {
  assert.equal(config.bundle.windows.nsis.installerHooks, "./windows/credential-cleanup.nsh");
  assert.ok(!config.bundle.windows.nsis.template, "upstream installer must remain in use");
  assert.deepEqual([...hook.matchAll(/^!macro (NSIS_HOOK_[A-Z]+)$/gm)]
    .map(match => match[1]), ["NSIS_HOOK_POSTUNINSTALL"]);
  assert.match(hook, /!macroend\s*$/);
  assert.doesNotMatch(hook, /NSIS_HOOK_PREINSTALL|NSIS_HOOK_POSTINSTALL|NSIS_HOOK_PREUNINSTALL/);
});

test("cleanup is gated on explicit delete-data consent AND never runs on upgrades", () => {
  const opening = hook.slice(hook.indexOf("!macro NSIS_HOOK_POSTUNINSTALL"),
    hook.indexOf("System::Call"));
  assert.match(opening, /\$\{If\} \$DeleteAppDataCheckboxState = 1/);
  assert.match(opening, /\$\{AndIf\} \$UpdateMode <> 1/);
  assert.equal((hook.match(/\$\{If\} \$DeleteAppDataCheckboxState = 1/g) ?? []).length, 1);
  assert.equal((hook.match(/\$\{AndIf\} \$UpdateMode <> 1/g) ?? []).length, 1);
  assert.doesNotMatch(hook, /\/UPDATE\b|ExecWait|Exec\b|CreateProcess|cmdkey|powershell|revoke/i);
});

test("deletion targets precisely both v1 Windows Credential Manager user.service entries", () => {
  assert.equal(service, "com.morozhenko.repoticker.github");
  assert.equal(username, "github-app-user-token-v1");
  assert.equal(relayService, "com.morozhenko.repoticker.relay");
  assert.equal(relayAccount, "personal-hybrid-client-v1");
  const calls = [...hook.matchAll(/System::Call 'advapi32::CredDeleteW\(w "([^"]+)", i (\d+), i (\d+)\) i \.r0 \?e'/g)];
  assert.equal(calls.length, 2, "exactly the two owned CredDeleteW calls must exist");
  assert.deepEqual(calls.map(call => call.slice(1)), [
    [username + "." + service, "1", "0"],
    [relayAccount + "." + relayService, "1", "0"]
  ]);
  assert.doesNotMatch(executableHook, /CredEnumerate|CredRead|TargetName.*\*|\/delete:|HKLM|DeleteRegKey|RmDir|RmDir \/r/);
  assert.match(credentialSource, /keyring::Entry::new\(KEYRING_SERVICE, KEYRING_USER\)/);
  assert.match(credentialSource, /entry\.delete_credential\(\)/);
  assert.match(relaySource, /keyring::Entry::new\(SERVICE, ACCOUNT\)/);
  assert.match(relaySource, /entry\(\)\?\.delete_credential\(\)/);
});

test("both deletion attempts are independent; absence is idempotent and any failure remains visible", () => {
  const cases = [...executableHook.matchAll(/System::Call 'advapi32::CredDeleteW[^\n]+\?e'\n\s*Pop \$1\n\s*\$\{If\} \$0 = 0\n\s*\$\{AndIf\} \$1 <> 1168\n\s*DetailPrint "[^"]+"\n\s*StrCpy \$2 1\n\s*\$\{EndIf\}/g)];
  assert.equal(cases.length, 2, "capture each call's last error immediately, ignore only ERROR_NOT_FOUND");
  assert.match(executableHook, /Push \$0\n\s*Push \$1\n\s*Push \$2\n\s*StrCpy \$2 0/);
  const summary = executableHook.indexOf("${If} $2 = 1");
  assert.ok(cases[0].index < cases[1].index && cases[1].index < summary,
    "perform both deletions before the single aggregate error result");
  assert.equal((executableHook.match(/StrCpy \$2 0/g) ?? []).length, 1, "do not erase the first failure");
  assert.equal((executableHook.match(/SetErrorLevel 1/g) ?? []).length, 1);
  assert.match(executableHook.slice(summary), /SetErrorLevel 1\n\s*\$\{IfNot\} \$\{Silent\}\n\s*MessageBox MB_OK\|MB_ICONEXCLAMATION/);
  assert.match(executableHook, /Pop \$2\n\s*Pop \$1\n\s*Pop \$0/);
  assert.doesNotMatch(executableHook, /(?:^|\n)\s*(?:Abort|Quit|Goto)\b|CredRead|AccessToken|refresh_token|access_token|CredentialBlob/);
});

test("normal Settings Disconnect remains the native credential deletion path", () => {
  assert.match(sessionSource, /pub async fn github_disconnect\(app: AppHandle\)/);
  assert.match(sessionSource, /delete_credential\(\)\.await\.map_err\(public_error\)/);
  assert.match(sessionSource, /publish\(&app, "disconnected"\)/);
  assert.equal(config.identifier, "com.morozhenko.repoticker");
});
