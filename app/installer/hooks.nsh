; Loaded before the standard installer pages. Keep the bundled install and
; uninstall logic, changing the page text and shortcut default.
!define MUI_WELCOMEPAGE_TEXT "This installs CAD Lifeboat for your Windows account.$\r$\n$\r$\nYour designs stay on your own disk. Nothing exports until you start it.$\r$\n$\r$\nClick Next to continue."
!define MUI_FINISHPAGE_SHOWREADME_NOTCHECKED
!define MUI_FINISHPAGE_RUN_TEXT "Open CAD Lifeboat now"

; The location page is the last one before the install starts (the Start menu page after
; it is always skipped), so it says Install, not Next.
!define MUI_DIRECTORYPAGE_TEXT_TOP "CAD Lifeboat will be installed in the following folder. To use a different folder, click Browse and select it. Click Install to start the installation."

; The installer runs this whenever the location page shows or its folder changes, and only there,
; so it can name the page's button. (The bundled installer defines no page callback of its
; own for this, and owns the others.)
Function .onVerifyInstDir
  Push $0
  GetDlgItem $0 $HWNDPARENT 1
  SendMessage $0 ${WM_SETTEXT} 0 "STR:$(^InstallBtn)"
  Pop $0
FunctionEnd

; An older version is installed over: no page "Already Installed", and no uninstaller. The bundled
; installer (tauri-cli 2.12.5, installer.nsi, PageReinstall) sets that page's title after it has
; compared the versions and before it shows anything, and Abort at that point skips the page. $R0 is
; 1 for an older version, $WixMode is 1 for an installation by the .msi (which has to be removed
; first), and $R4 is "older" unless the installed version is unknown. The same or a newer version
; keeps the page. Passive mode never shows it, and goes on as before.
; The two lines that set the title are those of NSIS (Contrib/Modern UI 2/Pages.nsh, zlib license).
!macroundef MUI_HEADER_TEXT
!macro MUI_HEADER_TEXT TEXT SUBTEXT
  !verbose push
  !verbose ${MUI_VERBOSE}
  !if "${TEXT}" == "$(alreadyInstalled)"
    ${If} $R0 = 1
    ${AndIf} $R4 == "$(older)"
    ${AndIf} $WixMode <> 1
    ${AndIf} $PassiveMode <> 1
      Abort
    ${EndIf}
  !endif
  SendMessage $mui.Header.Text ${WM_SETTEXT} 0 "STR:${TEXT}"
  SendMessage $mui.Header.SubText ${WM_SETTEXT} 0 "STR:${SUBTEXT}"
  !verbose pop
!macroend
