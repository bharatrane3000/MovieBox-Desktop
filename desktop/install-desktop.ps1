param(
    [switch]$Launch
)

$ErrorActionPreference = "Stop"

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$RepoRoot = Split-Path -Parent $ScriptDir
$PublishDir = Join-Path $ScriptDir "publish"
$BackendExe = Join-Path $RepoRoot "target\release\moviebox-desktop-server.exe"
$InstallDir = Join-Path $env:LOCALAPPDATA "Programs\MovieBox"

if (-not (Test-Path (Join-Path $PublishDir "MovieBox.exe"))) {
    throw "Published MovieBox.exe not found at $PublishDir"
}
if (-not (Test-Path $BackendExe)) {
    throw "Compiled moviebox-desktop-server.exe not found at $BackendExe"
}

Get-Process -Name "MovieBox", "moviebox-desktop-server" -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 400

if (Test-Path $InstallDir) {
    Remove-Item -Path $InstallDir -Recurse -Force -ErrorAction SilentlyContinue
}
New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null

Copy-Item -Path (Join-Path $PublishDir "*") -Destination $InstallDir -Recurse -Force
Copy-Item -Path $BackendExe -Destination (Join-Path $InstallDir "moviebox-desktop-server.exe") -Force

$TargetExe = Join-Path $InstallDir "MovieBox.exe"
$IconPath = Join-Path $InstallDir "assets\moviebox.ico"

# Write uninstall script
$UninstallScript = Join-Path $InstallDir "uninstall.ps1"
@"
`$ErrorActionPreference = 'SilentlyContinue'
Get-Process -Name 'MovieBox', 'moviebox-desktop-server' | Stop-Process -Force
Start-Sleep -Milliseconds 400
Remove-Item "`$env:USERPROFILE\Desktop\MovieBox.lnk" -Force
Remove-Item "`$env:USERPROFILE\Desktop\MultiCinema.lnk" -Force
Remove-Item "`$env:APPDATA\Microsoft\Windows\Start Menu\Programs\MovieBox.lnk" -Force
Remove-Item "`$env:APPDATA\Microsoft\Windows\Start Menu\Programs\MultiCinema.lnk" -Force
Remove-Item 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\MovieBox' -Recurse -Force
Remove-Item '$InstallDir' -Recurse -Force
"@ | Set-Content -Path $UninstallScript -Encoding ASCII

# Create Desktop and Start Menu shortcuts
$WshShell = New-Object -ComObject WScript.Shell
$DesktopDir = [Environment]::GetFolderPath("Desktop")
$StartMenuDir = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs"

Remove-Item (Join-Path ([Environment]::GetFolderPath("Desktop")) "MovieBox.lnk") -Force -ErrorAction SilentlyContinue
Remove-Item (Join-Path (Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs") "MovieBox.lnk") -Force -ErrorAction SilentlyContinue

foreach ($ShortcutPath in @(
    (Join-Path $DesktopDir "MultiCinema.lnk"),
    (Join-Path $StartMenuDir "MultiCinema.lnk")
)) {
    $Shortcut = $WshShell.CreateShortcut($ShortcutPath)
    $Shortcut.TargetPath = $TargetExe
    $Shortcut.WorkingDirectory = $InstallDir
    if (Test-Path $IconPath) {
        $Shortcut.IconLocation = "$IconPath,0"
    }
    $Shortcut.Description = "MultiCinema - Stream & Download Movies, Anime, Series & Live TV"
    $Shortcut.Save()
}

# Register in Windows Installed Apps (HKCU)
$RegPath = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\MovieBox"
New-Item -Path $RegPath -Force | Out-Null
Set-ItemProperty -Path $RegPath -Name "DisplayName" -Value "MultiCinema"
Set-ItemProperty -Path $RegPath -Name "DisplayVersion" -Value "0.1.35"
Set-ItemProperty -Path $RegPath -Name "Publisher" -Value "MultiCinema"
Set-ItemProperty -Path $RegPath -Name "InstallLocation" -Value $InstallDir
if (Test-Path $IconPath) {
    Set-ItemProperty -Path $RegPath -Name "DisplayIcon" -Value $IconPath
}
Set-ItemProperty -Path $RegPath -Name "NoModify" -Value 1 -Type DWord
Set-ItemProperty -Path $RegPath -Name "NoRepair" -Value 1 -Type DWord
Set-ItemProperty -Path $RegPath -Name "UninstallString" -Value "powershell.exe -NoProfile -ExecutionPolicy Bypass -File `"$UninstallScript`""

Write-Host "Installed MultiCinema Desktop to: $InstallDir"
Write-Host "Desktop shortcut: $(Join-Path $DesktopDir 'MultiCinema.lnk')"
Write-Host "Start Menu shortcut: $(Join-Path $StartMenuDir 'MultiCinema.lnk')"

if ($Launch) {
    Start-Process -FilePath $TargetExe -WorkingDirectory $InstallDir
}
