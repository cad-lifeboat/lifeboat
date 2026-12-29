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
