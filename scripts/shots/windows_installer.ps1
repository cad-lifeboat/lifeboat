# Goes through the real installer like a person would, once in light and once in dark mode, and
# photographs every page. The last page's "Open CAD Lifeboat now" is left checked, and the app has
# to open.
#   windows_installer.ps1 -Setup <setup.exe> -Out <folder>
param([Parameter(Mandatory)][string]$Setup, [Parameter(Mandatory)][string]$Out)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System; using System.Text; using System.Runtime.InteropServices;
public class Wizard {
  public struct RECT { public int Left, Top, Right, Bottom; }
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsWindowEnabled(IntPtr h);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string t);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr h, int id);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr h, int a, out RECT r, int size);
  public static string Text(IntPtr h) { var s = new StringBuilder(300); GetWindowText(h, s, 300); return s.ToString(); }
}
"@
[Wizard]::SetProcessDPIAware() | Out-Null
New-Item -ItemType Directory -Force $Out | Out-Null
$Out = (Resolve-Path $Out).Path
$theme = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize'
if (-not (Test-Path $theme)) { New-Item -Force $theme | Out-Null }

function Save-Window($h, $path) {
  [Wizard]::SetForegroundWindow($h) | Out-Null
  Start-Sleep -Milliseconds 500
  $r = New-Object Wizard+RECT
  if ([Wizard]::DwmGetWindowAttribute($h, 9, [ref]$r, 16) -ne 0) { [Wizard]::GetWindowRect($h, [ref]$r) | Out-Null }
  $bmp = New-Object System.Drawing.Bitmap ($r.Right - $r.Left), ($r.Bottom - $r.Top)
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($r.Left, $r.Top, 0, 0, $bmp.Size)
  $bmp.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
  $g.Dispose(); $bmp.Dispose()
}

foreach ($mode in 'light', 'dark') {
  $light = [int]($mode -eq 'light')
  Set-ItemProperty $theme AppsUseLightTheme $light -Type DWord
  Set-ItemProperty $theme SystemUsesLightTheme $light -Type DWord
  $p = Start-Process $Setup -PassThru
  $end = (Get-Date).AddSeconds(60)
  do { Start-Sleep -Milliseconds 300; $p.Refresh() } until ($p.MainWindowHandle -ne 0 -or $p.HasExited -or (Get-Date) -gt $end)
  if ($p.HasExited -or $p.MainWindowHandle -eq 0) { throw "The installer showed no window ($mode)" }
  $h = $p.MainWindowHandle
  $finished = $false
  foreach ($n in 1..9) {
    Start-Sleep -Milliseconds 1200
    # The page that copies the files has its button off until it is done.
    $end = (Get-Date).AddSeconds(120)
    while (-not [Wizard]::IsWindowEnabled([Wizard]::GetDlgItem($h, 1)) -and (Get-Date) -lt $end) { Start-Sleep -Milliseconds 300 }
    $button = [Wizard]::GetDlgItem($h, 1)
    $label = [Wizard]::Text($button) -replace '&', ''
    Save-Window $h (Join-Path $Out "installer-$mode-$n.png")
    "$mode page $n, button: $label"
    [Wizard]::PostMessage($h, 0x0111, [IntPtr]1, $button) | Out-Null
    if ($label -eq 'Finish') { $finished = $true; break }
  }
  if (-not $finished) { throw "The installer never came to its last page ($mode)" }
  if (-not $p.WaitForExit(30000)) { throw "The installer stayed open ($mode)" }
  # The app shows its window once the page in it has loaded. Its hidden helper windows don't count.
  $since = Get-Date
  $end = $since.AddSeconds(40)
  do {
    Start-Sleep -Milliseconds 200
    $app = Get-Process lifeboat -ErrorAction SilentlyContinue
    $window = [Wizard]::FindWindow([NullString]::Value, 'CAD Lifeboat')
  } until (($app -and $window -ne 0 -and [Wizard]::IsWindowVisible($window)) -or (Get-Date) -gt $end)
  if (-not $app -or $window -eq 0 -or -not [Wizard]::IsWindowVisible($window)) { throw "CAD Lifeboat did not open after the last page ($mode)" }
  "${mode}: the window was there after $([int]((Get-Date) - $since).TotalSeconds) seconds"
  foreach ($seconds in 1, 3, 12) {
    Start-Sleep -Seconds $seconds
    Save-Window $window (Join-Path $Out "installer-$mode-app-$seconds.png")
  }
  "${mode}: CAD Lifeboat opened by itself"
  $app | Stop-Process -Force
  Start-Sleep -Seconds 1
}
