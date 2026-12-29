# Presses Save in the browser's own "Save password?" prompt, like a person, and photographs it first.
#   press_save.ps1 -Browser chrome|msedge -Out <folder> -Done <file to write afterwards>
param([Parameter(Mandatory)][string]$Browser, [Parameter(Mandatory)][string]$Out, [Parameter(Mandatory)][string]$Done)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Drawing, System.Windows.Forms
New-Item -ItemType Directory -Force $Out | Out-Null
$Out = (Resolve-Path $Out).Path
function Save-Screen($name) {
  $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
  $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
  [System.Drawing.Graphics]::FromImage($bmp).CopyFromScreen(0, 0, 0, 0, $bmp.Size)
  $bmp.Save((Join-Path $Out $name), [System.Drawing.Imaging.ImageFormat]::Png)
}
$A = [System.Windows.Automation.AutomationElement]
$isButton = New-Object System.Windows.Automation.PropertyCondition $A::ControlTypeProperty, ([System.Windows.Automation.ControlType]::Button)
$end = (Get-Date).AddSeconds(150); $names = @()
while ((Get-Date) -lt $end) {
  $ids = @(Get-Process $Browser -ErrorAction SilentlyContinue | ForEach-Object Id)
  foreach ($w in $A::RootElement.FindAll('Children', [System.Windows.Automation.Condition]::TrueCondition)) {
    if ($ids -notcontains $w.Current.ProcessId) { continue }
    $buttons = @($w.FindAll('Descendants', $isButton))
    $names = $buttons | ForEach-Object { $_.Current.Name }
    $save = $buttons | Where-Object { $_.Current.Name -in 'Save', 'Got it' } | Select-Object -First 1
    if ($save) {
      Save-Screen "save-prompt-$Browser.png"
      "Pressing: $($save.Current.Name)"
      $save.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
      Start-Sleep 2
      Save-Screen "save-prompt-$Browser-after.png"
      Set-Content $Done 'pressed'
      exit 0
    }
  }
  Start-Sleep -Milliseconds 700
}
Save-Screen "save-prompt-$Browser-missing.png"
throw "No Save button seen. Buttons: $($names -join ', ')"
