; RL-UI : installeur Windows (NSIS 3, Unicode), par utilisateur, sans droits administrateur.
;
; Remplace sur place la v2 (Electron, installée par electron-builder) : même dossier, même clé de désinstallation
; (une seule ligne dans « Applications installées »), mêmes raccourcis, même AppUserModelID (les épingles de la barre
; des tâches restent valables). Les données (%APPDATA%\RL-UI) ne sont jamais touchées, ni à l'installation ni à la
; désinstallation.
;
; Compilé par tools/installer.js (npm run installer), qui écrit aussi latest.yml :
;   makensis /DVERSION=3.0.0 /DVERSION4=3.0.0.0 /DEXE=…\RL-UI.exe /DICON=…\rl-ui.ico /DOUT=…\RL-UI-Setup-3.0.0.exe build\installer.nsi
;
; Arguments (ceux qu'electron-updater passe à la v2, repris par la mise à jour de la v3, updater.rs INSTALL_ARGS) :
;   /S            silencieux
;   --updated     mise à jour : l'application quitte d'elle-même, le raccourci du bureau n'est recréé que s'il existe
;   --force-run   relancer RL-UI après une installation silencieuse
;   /D=dossier    autre dossier d'installation (dernier argument, sans guillemets)
;
; Les emplacements (dossier, clés du registre, raccourcis, caches) sont des !define surchargeables : les tests
; d'installation tournent dans des dossiers et des clés de test, jamais sur l'installation réelle.

Unicode true
ManifestDPIAware true
RequestExecutionLevel user
SetCompressor /SOLID lzma

!include MUI2.nsh
!include LogicLib.nsh
!include FileFunc.nsh

!macro REQUIRE D
  !ifndef ${D}
    !error "${D} manquant : tools/installer.js passe VERSION, VERSION4, EXE, ICON et OUT"
  !endif
!macroend
!insertmacro REQUIRE VERSION
!insertmacro REQUIRE VERSION4
!insertmacro REQUIRE EXE
!insertmacro REQUIRE ICON
!insertmacro REQUIRE OUT

!define NAME "RL-UI"
!define PUBLISHER "Zoxam"
!define APP_EXE "RL-UI.exe"
; même nom que updater.rs UNINSTALLER : sa présence à côté de l'exe fait passer la v3 en mode « installée »
!define UNINSTALLER "Uninstall RL-UI.exe"
; appId de la v2 (electron-builder), repris par la v3 (desktop::APP_USER_MODEL_ID) et par la valeur Run
!define APP_ID "com.zoxam.rlui"
!define RUN_NAME "com.zoxam.rlui"
!define URL "https://github.com/MaximeKwk/rl-ui"

; Emplacements réels (surchargés par les tests)
!ifndef INSTALL_DIR
  !define INSTALL_DIR "$LOCALAPPDATA\Programs\rl-ui"
!endif
!ifndef UNINSTALL_KEY
  !define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\9788a4c3-72bb-57b7-8ac1-350c73c9f836"
!endif
!ifndef APP_KEY
  !define APP_KEY "Software\9788a4c3-72bb-57b7-8ac1-350c73c9f836"
!endif
!ifndef RUN_KEY
  !define RUN_KEY "Software\Microsoft\Windows\CurrentVersion\Run"
!endif
!ifndef PROTOCOL_KEY
  !define PROTOCOL_KEY "Software\Classes\rlui"
!endif
!ifndef DESKTOP_DIR
  !define DESKTOP_DIR "$DESKTOP"
!endif
!ifndef STARTMENU_DIR
  !define STARTMENU_DIR "$SMPROGRAMS"
!endif
; cache de la v3 (pages web extraites, mises à jour téléchargées), main.rs local_dir()
!ifndef CACHE_DIR
  !define CACHE_DIR "$LOCALAPPDATA\RL-UI-v3"
!endif
; cache de la mise à jour de la v2 (electron-updater, updaterCacheDirName)
!ifndef V2_UPDATER_DIR
  !define V2_UPDATER_DIR "$LOCALAPPDATA\rl-ui-updater"
!endif

Name "${NAME}"
OutFile "${OUT}"
InstallDir "${INSTALL_DIR}"
InstallDirRegKey HKCU "${APP_KEY}" InstallLocation
BrandingText "${NAME} ${VERSION}"
ShowInstDetails nevershow
ShowUninstDetails nevershow
AutoCloseWindow true

!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "French"

LangString AppRunning ${LANG_ENGLISH} "RL-UI is open. It will be closed to continue."
LangString AppRunning ${LANG_FRENCH} "RL-UI est ouvert. Il va être fermé pour continuer."
LangString CantClose ${LANG_ENGLISH} "RL-UI could not be closed. Quit it (icon in the notification area > Quit), then retry."
LangString CantClose ${LANG_FRENCH} "Impossible de fermer RL-UI. Quitte-le (icône dans la zone de notification > Quitter), puis réessaie."

VIProductVersion "${VERSION4}"
VIFileVersion "${VERSION4}"
VIAddVersionKey "ProductName" "${NAME}"
VIAddVersionKey "CompanyName" "${PUBLISHER}"
VIAddVersionKey "FileDescription" "${NAME} Setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "Copyright (C) 2026 ${PUBLISHER}"

Var Updated
Var ForceRun

; ---------------------------------------------------------------------------------------------------------------
; Fermeture de l'application : seulement les processus lancés depuis $INSTDIR (jamais par nom de processus, un autre
; RL-UI.exe, portable ou d'un autre dossier, n'est pas touché).

!macro APP_FUNCTIONS UN
; $R9 = 1 si $INSTDIR\RL-UI.exe est en cours d'exécution (fichier verrouillé en écriture)
Function ${UN}IsLocked
  StrCpy $R9 0
  ${If} ${FileExists} "$INSTDIR\${APP_EXE}"
    ClearErrors
    FileOpen $R8 "$INSTDIR\${APP_EXE}" a
    ${If} ${Errors}
      StrCpy $R9 1
    ${Else}
      FileClose $R8
    ${EndIf}
  ${EndIf}
FunctionEnd

; attend au plus $R7 × 250 ms que l'exe se libère ($R9 = 0 s'il est libre)
Function ${UN}WaitFree
  ${Do}
    Call ${UN}IsLocked
    ${If} $R9 == 0
    ${OrIf} $R7 <= 0
      ${Break}
    ${EndIf}
    Sleep 250
    IntOp $R7 $R7 - 1
  ${Loop}
FunctionEnd

; arrête les processus dont l'exécutable est dans $INSTDIR (sauf l'installeur lui-même) ; le dossier et le PID passent
; par l'environnement, pour ne rien avoir à échapper dans la commande
Function ${UN}StopApp
  System::Call 'kernel32::GetCurrentProcessId() i .R8'
  System::Call 'kernel32::SetEnvironmentVariable(w "RLUI_SETUP_DIR", w "$INSTDIR") i'
  System::Call 'kernel32::SetEnvironmentVariable(w "RLUI_SETUP_PID", w "$R8") i'
  nsExec::Exec `"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "$$d = $$env:RLUI_SETUP_DIR.TrimEnd([char]92) + [char]92; Get-CimInstance Win32_Process | Where-Object { $$_.ExecutablePath -and $$_.ExecutablePath.StartsWith($$d, [StringComparison]::OrdinalIgnoreCase) -and $$_.ProcessId -ne [int]$$env:RLUI_SETUP_PID } | ForEach-Object { Stop-Process -Id $$_.ProcessId -Force -ErrorAction SilentlyContinue }"`
  Pop $R8
FunctionEnd

; ferme RL-UI s'il tourne depuis $INSTDIR : en mise à jour il quitte de lui-même (on l'attend), sinon on prévient ;
; s'il reste ouvert, ses processus sont arrêtés ; en dernier recours, on abandonne (code de sortie 2)
Function ${UN}CloseApp
  Call ${UN}IsLocked
  ${If} $R9 == 0
    Return
  ${EndIf}
  ${If} $Updated == 1
    StrCpy $R7 40
    Call ${UN}WaitFree
    ${If} $R9 == 0
      Return
    ${EndIf}
  ${ElseIf} ${Cmd} `MessageBox MB_OKCANCEL|MB_ICONINFORMATION "$(AppRunning)" /SD IDOK IDCANCEL`
    SetErrorLevel 2
    Quit
  ${EndIf}
  ${Do}
    Call ${UN}StopApp
    StrCpy $R7 20
    Call ${UN}WaitFree
    ${If} $R9 == 0
      Return
    ${EndIf}
    ${If} ${Cmd} `MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(CantClose)" /SD IDCANCEL IDCANCEL`
      SetErrorLevel 2
      Quit
    ${EndIf}
  ${Loop}
FunctionEnd
!macroend
!insertmacro APP_FUNCTIONS ""
!insertmacro APP_FUNCTIONS "un."

; ---------------------------------------------------------------------------------------------------------------
; AppUserModelID du raccourci (pile : chemin du .lnk) : le même que celui de l'application, pour que la barre des
; tâches regroupe la fenêtre avec ses raccourcis et épingles. Sans effet si un appel COM échoue.
!define CLSID_ShellLink "{00021401-0000-0000-C000-000000000046}"
!define IID_IShellLinkW "{000214F9-0000-0000-C000-000000000046}"
!define IID_IPersistFile "{0000010B-0000-0000-C000-000000000046}"
!define IID_IPropertyStore "{886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99}"
!define PKEY_AppUserModel_ID "{9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3}"

Function SetAppId
  Exch $R0
  Push $R1
  Push $R2
  Push $R3
  Push $R4
  Push $R5
  Push $R6
  Push $R7
  StrCpy $R1 0
  StrCpy $R2 0
  StrCpy $R3 0
  System::Call 'ole32::CoCreateInstance(g "${CLSID_ShellLink}", p 0, i 1, g "${IID_IShellLinkW}", *p .R1) i .R7'
  ${If} $R7 = 0
    System::Call '$R1->0(g "${IID_IPersistFile}", *p .R2) i .R7'
  ${EndIf}
  ${If} $R7 = 0
    ; IPersistFile::Load(chemin, STGM_READWRITE)
    System::Call '$R2->5(w R0, i 2) i .R7'
  ${EndIf}
  ${If} $R7 = 0
    System::Call '$R1->0(g "${IID_IPropertyStore}", *p .R3) i .R7'
  ${EndIf}
  ${If} $R7 = 0
    ; PROPERTYKEY { fmtid, pid 5 } et PROPVARIANT { VT_LPWSTR (31), texte }
    System::Call '*(&g16 "${PKEY_AppUserModel_ID}", i 5) p .R4'
    System::Call '*(&w64 "${APP_ID}") p .R6'
    System::Call '*(&i2 31, &i2 0, &i2 0, &i2 0, p R6, p 0) p .R5'
    ; IPropertyStore::SetValue, Commit, puis IPersistFile::Save(NULL, TRUE)
    System::Call '$R3->6(p R4, p R5) i .R7'
    ${If} $R7 = 0
      System::Call '$R3->7() i .R7'
    ${EndIf}
    ${If} $R7 = 0
      System::Call '$R2->6(p 0, i 1) i .R7'
    ${EndIf}
    System::Free $R5
    System::Free $R6
    System::Free $R4
  ${EndIf}
  ${If} $R3 <> 0
    System::Call '$R3->2()'
  ${EndIf}
  ${If} $R2 <> 0
    System::Call '$R2->2()'
  ${EndIf}
  ${If} $R1 <> 0
    System::Call '$R1->2()'
  ${EndIf}
  Pop $R7
  Pop $R6
  Pop $R5
  Pop $R4
  Pop $R3
  Pop $R2
  Pop $R1
  Pop $R0
FunctionEnd

!macro SHORTCUT DIR
  CreateDirectory "${DIR}"
  CreateShortCut "${DIR}\${NAME}.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\${APP_EXE}" 0
  Push "${DIR}\${NAME}.lnk"
  Call SetAppId
!macroend

; ---------------------------------------------------------------------------------------------------------------
; Fichiers de la v2 (Electron) : retirés un par un (jamais le dossier entier), seulement s'ils sont là
!macro V2_FILE F
  Delete "$INSTDIR\${F}"
!macroend

Function RemoveV2
  RMDir /r "$INSTDIR\resources"
  RMDir /r "$INSTDIR\locales"
  RMDir /r "$INSTDIR\swiftshader"
  !insertmacro V2_FILE "LICENSE.electron.txt"
  !insertmacro V2_FILE "LICENSES.chromium.html"
  !insertmacro V2_FILE "chrome_100_percent.pak"
  !insertmacro V2_FILE "chrome_200_percent.pak"
  !insertmacro V2_FILE "resources.pak"
  !insertmacro V2_FILE "icudtl.dat"
  !insertmacro V2_FILE "snapshot_blob.bin"
  !insertmacro V2_FILE "v8_context_snapshot.bin"
  !insertmacro V2_FILE "d3dcompiler_47.dll"
  !insertmacro V2_FILE "dxcompiler.dll"
  !insertmacro V2_FILE "dxil.dll"
  !insertmacro V2_FILE "ffmpeg.dll"
  !insertmacro V2_FILE "libEGL.dll"
  !insertmacro V2_FILE "libGLESv2.dll"
  !insertmacro V2_FILE "vk_swiftshader.dll"
  !insertmacro V2_FILE "vk_swiftshader_icd.json"
  !insertmacro V2_FILE "vulkan-1.dll"
FunctionEnd

; ---------------------------------------------------------------------------------------------------------------
; $R0 = commande du registre (ex. "C:\…\RL-UI.exe" --hidden) → $R0 = 1 si elle lance $INSTDIR\RL-UI.exe, sinon 0
Function un.PointsHere
  Push $R1
  Push $R2
  StrCpy $R1 $R0 1
  ${If} $R1 == '"'
    StrCpy $R0 $R0 "" 1
  ${EndIf}
  StrLen $R2 "$INSTDIR\${APP_EXE}"
  StrCpy $R1 $R0 $R2
  ${If} $R1 == "$INSTDIR\${APP_EXE}"
    StrCpy $R1 $R0 1 $R2
    ${If} $R1 == '"'
    ${OrIf} $R1 == ' '
    ${OrIf} $R1 == ''
      StrCpy $R0 1
    ${Else}
      StrCpy $R0 0
    ${EndIf}
  ${Else}
    StrCpy $R0 0
  ${EndIf}
  Pop $R2
  Pop $R1
FunctionEnd

; ---------------------------------------------------------------------------------------------------------------

Function .onInit
  ${GetParameters} $R0
  ClearErrors
  ${GetOptions} $R0 "--updated" $R1
  ${IfNot} ${Errors}
    StrCpy $Updated 1
  ${EndIf}
  ClearErrors
  ${GetOptions} $R0 "--force-run" $R1
  ${IfNot} ${Errors}
    StrCpy $ForceRun 1
  ${EndIf}
FunctionEnd

Section "RL-UI"
  SetShellVarContext current
  Call CloseApp

  ; la v2 est remplacée sur place : ses fichiers Electron partent, le dossier et ses raccourcis restent
  ${If} ${FileExists} "$INSTDIR\resources\app.asar"
    Call RemoveV2
  ${EndIf}

  SetOutPath "$INSTDIR"
  File "/oname=${APP_EXE}" "${EXE}"
  WriteUninstaller "$INSTDIR\${UNINSTALLER}"

  ${GetSize} "$INSTDIR" "/S=0K /G=0" $R0 $R1 $R2
  WriteRegStr HKCU "${APP_KEY}" InstallLocation "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" DisplayName "${NAME}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" DisplayVersion "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" Publisher "${PUBLISHER}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" DisplayIcon "$INSTDIR\${APP_EXE},0"
  WriteRegStr HKCU "${UNINSTALL_KEY}" InstallLocation "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" UninstallString '"$INSTDIR\${UNINSTALLER}"'
  WriteRegStr HKCU "${UNINSTALL_KEY}" QuietUninstallString '"$INSTDIR\${UNINSTALLER}" /S'
  WriteRegStr HKCU "${UNINSTALL_KEY}" URLInfoAbout "${URL}"
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" NoModify 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" NoRepair 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" EstimatedSize $R0

  ; menu Démarrer : toujours ; bureau : à la première installation, ou s'il existe encore lors d'une mise à jour
  !insertmacro SHORTCUT "${STARTMENU_DIR}"
  ${If} $Updated != 1
  ${OrIf} ${FileExists} "${DESKTOP_DIR}\${NAME}.lnk"
    !insertmacro SHORTCUT "${DESKTOP_DIR}"
  ${EndIf}

  ; installeurs téléchargés par la v2 (celui en cours, s'il en vient, reste : il est verrouillé)
  RMDir /r "${V2_UPDATER_DIR}"
SectionEnd

; lance RL-UI après une installation normale, ou silencieuse avec --force-run (la v2 et la v3 qui se mettent à jour
; depuis l'application) ; pas après une installation silencieuse simple (mise à jour à la fermeture de la v2)
Function .onInstSuccess
  ${If} ${Silent}
  ${AndIf} $ForceRun != 1
    Return
  ${EndIf}
  SetOutPath "$INSTDIR"
  Exec '"$INSTDIR\${APP_EXE}"'
FunctionEnd

; ---------------------------------------------------------------------------------------------------------------
; Désinstallation : l'exe, les raccourcis, les clés de l'installeur, le démarrage avec Windows et le protocole rlui://
; s'ils lancent cet exe, et les caches. Les données (%APPDATA%\RL-UI : réglages, historique, thèmes) restent.

Section "Uninstall"
  SetShellVarContext current
  SetAutoClose true
  Call un.CloseApp

  ReadRegStr $R0 HKCU "${PROTOCOL_KEY}\shell\open\command" ""
  Call un.PointsHere
  ${If} $R0 == 1
    DeleteRegKey HKCU "${PROTOCOL_KEY}"
  ${EndIf}
  ReadRegStr $R0 HKCU "${RUN_KEY}" "${RUN_NAME}"
  Call un.PointsHere
  ${If} $R0 == 1
    DeleteRegValue HKCU "${RUN_KEY}" "${RUN_NAME}"
  ${EndIf}

  Delete "${DESKTOP_DIR}\${NAME}.lnk"
  Delete "${STARTMENU_DIR}\${NAME}.lnk"
  Delete "$INSTDIR\${APP_EXE}"
  Delete "$INSTDIR\${UNINSTALLER}"
  RMDir "$INSTDIR"
  RMDir /r "${CACHE_DIR}"
  RMDir /r "${V2_UPDATER_DIR}"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
  DeleteRegKey HKCU "${APP_KEY}"
SectionEnd
