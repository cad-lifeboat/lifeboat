$ErrorActionPreference = 'Stop'
$installers = @(Get-ChildItem out -Filter *.exe)
if ($installers.Count -ne 1) { throw 'Expected exactly one NSIS installer' }
$base = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { $env:TEMP }
$installDir = Join-Path $base 'lifeboat-smoke'
if (Test-Path $installDir) { throw 'Smoke install directory must not already exist' }
$app = $null
$old = $null
$setup = $null
$version = (Get-Content app/tauri.conf.json -Raw | ConvertFrom-Json).version
$uninstallKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\CAD Lifeboat'
# What a person has saved in the app. An upgrade and an uninstall both leave it alone.
$settings = Join-Path $env:APPDATA 'io.github.cad-lifeboat.lifeboat'
$setting = Join-Path $settings 'smoke-setting.txt'

# The setup's window, from outside: its texts, its buttons, and a message box in front of it.
Add-Type @"
using System; using System.Text; using System.Runtime.InteropServices;
public class SetupWindow {
  delegate bool Each(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(Each each, IntPtr l);
  [DllImport("user32.dll")] static extern IntPtr GetWindow(IntPtr h, uint which);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr SendMessage(IntPtr h, uint m, IntPtr w, StringBuilder l);
  [DllImport("user32.dll")] public static extern bool IsWindowEnabled(IntPtr h);
  [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr h, int id);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  public static string Text(IntPtr h) {
    var s = new StringBuilder(500);
    if (h != IntPtr.Zero) SendMessage(h, 0x000D, (IntPtr)500, s); // WM_GETTEXT
    return s.ToString();
  }
  // The visible window that belongs to this one (GW_OWNER), or zero.
  public static IntPtr Box(IntPtr owner) {
    IntPtr found = IntPtr.Zero;
    EnumWindows((h, l) => {
      if (GetWindow(h, 4) != owner || !IsWindowVisible(h)) return true;
      found = h;
      return false;
    }, IntPtr.Zero);
    return found;
  }
  public static void Press(IntPtr h, int id) { PostMessage(h, 0x0111, (IntPtr)id, GetDlgItem(h, id)); } // WM_COMMAND
}
"@

# Goes through the setup's pages with Next, as a person does, and answers OK to its question. Returns
# the titles and questions it saw. Never presses a button on the page "Already Installed": there it
# ends the setup.
function Use-Wizard($Path) {
    $script:setup = Start-Process -FilePath $Path -PassThru
    $end = [DateTime]::UtcNow.AddSeconds(60)
    do { Start-Sleep -Milliseconds 300; $setup.Refresh() } until ($setup.HasExited -or $setup.MainWindowHandle -ne 0 -or [DateTime]::UtcNow -gt $end)
    if ($setup.HasExited -or $setup.MainWindowHandle -eq 0) { throw 'The setup showed no window' }
    $window = $setup.MainWindowHandle
    $seen = @()
    $end = [DateTime]::UtcNow.AddSeconds(120)
    while ([DateTime]::UtcNow -lt $end) {
        Start-Sleep -Milliseconds 1200
        if ($setup.HasExited) { throw "The setup closed before its last page, after: $($seen -join ' | ')" }
        # The first window can be the one that says that the setup is loading.
        $setup.Refresh()
        if ($setup.MainWindowHandle -ne 0) { $window = $setup.MainWindowHandle }
        $box = [SetupWindow]::Box($window)
        if ($box -ne [IntPtr]::Zero) {
            $seen += [SetupWindow]::Text([SetupWindow]::GetDlgItem($box, 65535))
            [SetupWindow]::Press($box, 1)
            continue
        }
        $title = [SetupWindow]::Text([SetupWindow]::GetDlgItem($window, 1037))
        if ($title -and $seen -notcontains $title) { $seen += $title }
        if ($title -eq 'Already Installed') {
            Stop-Process -Id $setup.Id -Force
            $setup.WaitForExit(5000) | Out-Null
            return $seen
        }
        # Off while the files are copied.
        $next = [SetupWindow]::GetDlgItem($window, 1)
        if (-not [SetupWindow]::IsWindowEnabled($next)) { continue }
        $label = [SetupWindow]::Text($next) -replace '&', ''
        [SetupWindow]::Press($window, 1)
        if ($label -eq 'Finish') {
            Wait-Success $setup 30 'The setup'
            return $seen
        }
    }
    throw "The setup never came to its last page, after: $($seen -join ' | ')"
}

# The newest release before this version. A version that has notes but no release is passed over.
function Get-ReleaseBefore($Path) {
    $older = Get-ChildItem docs/release-notes/v*.md | ForEach-Object { [version]$_.BaseName.Substring(1) } |
        Where-Object { $_ -lt [version]$version } | Sort-Object -Descending | Select-Object -First 3
    foreach ($candidate in $older) {
        $url = "https://github.com/cad-lifeboat/lifeboat/releases/download/v$candidate/CAD.Lifeboat_${candidate}_x64-setup.exe"
        try {
            Invoke-WebRequest $url -OutFile $Path -MaximumRetryCount 3 -RetryIntervalSec 5
            return "$candidate"
        } catch { Write-Host "No setup for ${candidate}: $($_.Exception.Message)" }
    }
    throw 'No earlier release could be downloaded'
}

# Its entries under Installed apps, for this person and for all.
function Get-InstalledApps {
    @('HKCU:\Software', 'HKLM:\SOFTWARE', 'HKLM:\SOFTWARE\WOW6432Node' | ForEach-Object {
        Get-ItemProperty "$_\Microsoft\Windows\CurrentVersion\Uninstall\*" -ErrorAction SilentlyContinue
    } | Where-Object { $_.DisplayName -ceq 'CAD Lifeboat' })
}

function Wait-Success($Process, $Seconds, $Label) {
    if (-not $Process.WaitForExit($Seconds * 1000)) {
        Stop-Process -Id $Process.Id -Force -ErrorAction SilentlyContinue
        throw "$Label timed out after $Seconds seconds"
    }
    if ($Process.ExitCode -ne 0) { throw "$Label exited with code $($Process.ExitCode)" }
}

try {
    # The release before this one goes first, and is still open when the new one comes.
    $before = Join-Path $base 'before-setup.exe'
    $release = 'https://github.com/cad-lifeboat/lifeboat/releases/download/v0.2.0/CAD.Lifeboat_0.2.0_x64-setup.exe'
    Invoke-WebRequest $release -OutFile $before -MaximumRetryCount 3 -RetryIntervalSec 5
    $first = Start-Process -FilePath $before -ArgumentList "/S /D=$installDir" -PassThru
    Wait-Success $first 45 'Silent install of the release before'
    New-Item -ItemType Directory -Force $settings | Out-Null
    Set-Content $setting 'kept'
    $old = Start-Process -FilePath (Join-Path $installDir 'lifeboat.exe') -PassThru
    Start-Sleep -Seconds 5

    # NSIS requires /D last. Its value is unquoted even when it contains spaces.
    $installer = Start-Process -FilePath $installers[0].FullName -ArgumentList "/S /D=$installDir" -PassThru
    Wait-Success $installer 45 'Silent install'
    $binary = Join-Path $installDir 'lifeboat.exe'
    if (-not (Test-Path $binary)) { throw 'Installer did not install lifeboat.exe' }
    if (-not $old.WaitForExit(5000)) { throw 'The upgrade left the old app running' }
    $entry = Get-ItemProperty $uninstallKey
    if ($entry.DisplayVersion -cne $version) { throw "Installed apps shows version $($entry.DisplayVersion), not $version" }
    foreach ($name in 'DisplayName', 'DisplayIcon', 'Publisher', 'EstimatedSize') {
        if (-not $entry.$name) { throw "Installed apps has no $name" }
    }
    if ((Get-Content $setting) -cne 'kept') { throw 'The upgrade changed the settings' }
    Write-Host "Upgraded a running 0.2.0 to $version, with its settings"

    # The last release again, open, and then the new setup page by page.
    $last = Join-Path $base 'last-setup.exe'
    $lastVersion = Get-ReleaseBefore $last
    $back = Start-Process -FilePath $last -ArgumentList "/S /D=$installDir" -PassThru
    Wait-Success $back 45 "Silent install of $lastVersion"
    if ((Get-ItemProperty $uninstallKey).DisplayVersion -cne $lastVersion) { throw "$lastVersion was not installed" }
    # The uninstaller removes these, and the setup makes the one on the desktop only when asked to.
    $shortcuts = 'Desktop', 'Programs' | ForEach-Object { Join-Path ([Environment]::GetFolderPath($_)) 'CAD Lifeboat.lnk' }
    foreach ($shortcut in $shortcuts) { if (-not (Test-Path $shortcut)) { throw "No shortcut $shortcut before the upgrade" } }
    $old = Start-Process -FilePath $binary -PassThru
    Start-Sleep -Seconds 5

    $seen = @(Use-Wizard $installers[0].FullName)
    Write-Host "Setup over ${lastVersion}: $($seen -join ' | ')"
    if ($seen -contains 'Already Installed') { throw 'The upgrade stopped at the page "Already Installed"' }
    if ($seen -cnotcontains 'CAD Lifeboat is open. Click OK to close it and go on.') { throw 'The setup did not ask to close the open app' }
    if (-not $old.WaitForExit(5000)) { throw 'The upgrade left the old app running' }
    $entries = @(Get-InstalledApps)
    if ($entries.Count -ne 1) { throw "Installed apps lists CAD Lifeboat $($entries.Count) times" }
    if ($entries[0].DisplayVersion -cne $version) { throw "Installed apps shows version $($entries[0].DisplayVersion), not $version" }
    foreach ($shortcut in $shortcuts) { if (-not (Test-Path $shortcut)) { throw "The upgrade removed $shortcut" } }
    if ((Get-Content $setting) -cne 'kept') { throw 'The upgrade changed the settings' }
    $made = (Get-Item $binary).VersionInfo.ProductVersion
    if ($made -notlike "$version*") { throw "The installed program is version $made, not $version" }
    # "Open CAD Lifeboat now" is checked on the last page.
    $deadline = [DateTime]::UtcNow.AddSeconds(40)
    do {
        Start-Sleep -Milliseconds 500
        $app = Get-Process lifeboat -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $binary -and $_.MainWindowTitle -ceq 'CAD Lifeboat' } | Select-Object -First 1
    } until ($app -or [DateTime]::UtcNow -gt $deadline)
    if (-not $app) { throw 'CAD Lifeboat did not open after the last page' }
    Stop-Process -Id $app.Id -Force
    $app.WaitForExit(5000) | Out-Null
    Write-Host "Upgraded an open $lastVersion to $version in the wizard, with its settings and shortcuts"

    # The same version again keeps the page. This also shows that the check above can see it.
    $seen = @(Use-Wizard $installers[0].FullName)
    if ($seen -notcontains 'Already Installed') { throw "No page `"Already Installed`" for the same version: $($seen -join ' | ')" }

    $app = Start-Process -FilePath $binary -PassThru
    $deadline = [DateTime]::UtcNow.AddSeconds(30)
    do {
        $app.Refresh()
        if ($app.HasExited) { throw 'App exited during startup' }
        if ($app.MainWindowHandle -ne 0 -and $app.MainWindowTitle -ceq 'CAD Lifeboat') { break }
        if ([DateTime]::UtcNow -ge $deadline) { throw 'No CAD Lifeboat window within 30 seconds' }
        Start-Sleep -Milliseconds 500
    } while ($true)
    $deadline = [DateTime]::UtcNow.AddSeconds(20)
    do {
        $app.Refresh()
        if ($app.HasExited -or $app.MainWindowHandle -eq 0 -or $app.MainWindowTitle -cne 'CAD Lifeboat') {
            throw 'App or its window disappeared during the 20-second check'
        }
        Start-Sleep -Milliseconds 500
    } while ([DateTime]::UtcNow -lt $deadline)
    Write-Host 'Installed app stayed running with a CAD Lifeboat window for 20 seconds'
} finally {
    if ($null -ne $setup -and -not $setup.HasExited) { Stop-Process -Id $setup.Id -Force }
    if ($null -ne $app -and -not $app.HasExited) {
        Stop-Process -Id $app.Id -Force
        $app.WaitForExit(5000) | Out-Null
    }
    $uninstaller = Join-Path $installDir 'uninstall.exe'
    if (Test-Path $uninstaller) {
        # NSIS may hand off to a temporary copy. Wait for removal as well as exit.
        $deadline = [DateTime]::UtcNow.AddSeconds(45)
        $process = Start-Process -FilePath $uninstaller -ArgumentList '/S' -PassThru
        Wait-Success $process 40 'Silent uninstall'
        while (Test-Path $installDir) {
            if ([DateTime]::UtcNow -ge $deadline) { throw 'Uninstall left the program directory behind' }
            Start-Sleep -Milliseconds 500
        }
        # The entry goes after the directory, so it gets the same time.
        while (Test-Path $uninstallKey) {
            if ([DateTime]::UtcNow -ge $deadline) { throw 'Uninstall left its entry in Installed apps' }
            Start-Sleep -Milliseconds 500
        }
        if (-not (Test-Path $setting)) { throw 'Uninstall removed the settings' }
        Remove-Item $setting
        Write-Host 'Silent uninstall removed the installed program directory'
    } elseif (Test-Path $installDir) {
        throw 'Installed directory exists without an uninstaller'
    }
}
