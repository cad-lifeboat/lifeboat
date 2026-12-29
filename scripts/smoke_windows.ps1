$ErrorActionPreference = 'Stop'
$installers = @(Get-ChildItem out -Filter *.exe)
if ($installers.Count -ne 1) { throw 'Expected exactly one NSIS installer' }
$base = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { $env:TEMP }
$installDir = Join-Path $base 'lifeboat-smoke'
if (Test-Path $installDir) { throw 'Smoke install directory must not already exist' }
$app = $null
$old = $null
$version = (Get-Content app/tauri.conf.json -Raw | ConvertFrom-Json).version
$uninstallKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\CAD Lifeboat'
# What a person has saved in the app. An upgrade and an uninstall both leave it alone.
$settings = Join-Path $env:APPDATA 'io.github.cad-lifeboat.lifeboat'
$setting = Join-Path $settings 'smoke-setting.txt'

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
