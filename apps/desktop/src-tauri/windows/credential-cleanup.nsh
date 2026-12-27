; RepoTicker: remove the application's own Windows Generic credentials only
; when the user explicitly checks "Delete the application data".
;
; Tauri's bundled NSIS template defines DeleteAppDataCheckboxState and
; UpdateMode and inserts POSTUNINSTALL after removing the two AppData
; directories. Do not run this during upgrade/reinstallation.
;
; Keyring v1 Windows target names are user.service:
; github_native.rs (GitHub) and relay_secret.rs (Relay).
; No CredRead, enumeration, shell processes, or network calls.

!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $UpdateMode <> 1
    Push $0
    Push $1
    Push $2
    StrCpy $2 0
    ; CRED_TYPE_GENERIC = 1, Flags = 0. Capture the call's last error
    ; immediately (?e), including when the entry has never existed.
    System::Call 'advapi32::CredDeleteW(w "github-app-user-token-v1.com.morozhenko.repoticker.github", i 1, i 0) i .r0 ?e'
    Pop $1
    ${If} $0 = 0
    ${AndIf} $1 <> 1168
      DetailPrint "RepoTicker: GitHub credential cleanup failed (Windows error $1)."
      StrCpy $2 1
    ${EndIf}

    ; Always attempt the independently owned Relay credential too.
    System::Call 'advapi32::CredDeleteW(w "personal-hybrid-client-v1.com.morozhenko.repoticker.relay", i 1, i 0) i .r0 ?e'
    Pop $1
    ${If} $0 = 0
    ${AndIf} $1 <> 1168
      DetailPrint "RepoTicker: Relay credential cleanup failed (Windows error $1)."
      StrCpy $2 1
    ${EndIf}

    ${If} $2 = 1
      SetErrorLevel 1
      ${IfNot} ${Silent}
        MessageBox MB_OK|MB_ICONEXCLAMATION "RepoTicker could not remove one or more of its credentials from Windows Credential Manager. Application files were removed, but a RepoTicker credential may remain. Remove the remaining RepoTicker credential manually from Windows Credential Manager before sharing this Windows account."
      ${EndIf}
    ${EndIf}
    Pop $2
    Pop $1
    Pop $0
  ${EndIf}
!macroend
