; Loaded before the standard installer pages. Keep the bundled install and
; uninstall logic, changing the page text and shortcut default.
!define MUI_WELCOMEPAGE_TEXT "This installs CAD Lifeboat for your Windows account.$\r$\n$\r$\nYour designs stay on your own disk. Nothing exports until you start it.$\r$\n$\r$\nClick Next to continue."
!define MUI_FINISHPAGE_SHOWREADME_NOTCHECKED

; Use the directory edit control to identify the active page. The bundled
; installer owns the page callbacks, so leave those callbacks intact.
!define MUI_CUSTOMFUNCTION_GUIINIT LifeboatInstallerInit
Function LifeboatInstallerInit
  nsDialogs::CreateTimer LifeboatDirectoryCaption 100
FunctionEnd

Function LifeboatDirectoryCaption
  Push $0
  Push $1
  FindWindow $0 "#32770" "" $HWNDPARENT
  GetDlgItem $1 $0 1019
  ${If} $1 != 0
    GetDlgItem $1 $HWNDPARENT 1
    SendMessage $1 ${WM_SETTEXT} 0 "STR:$(^InstallBtn)"
  ${EndIf}
  Pop $1
  Pop $0
FunctionEnd
