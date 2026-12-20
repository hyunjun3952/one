# The installer as a user meets it, silently: install, start, install again over it (an upgrade keeps the same
# id), start again, uninstall. The user's data folder and a project saved elsewhere must come through all of
# it untouched, and nothing of the program may be left behind.
#   powershell -File scripts/smoke-setup.ps1 -Setup dist/one-x.y.z-setup.exe [-Older dist/one-w.v.u-setup.exe]
# With -Older, that version is installed first and -Setup is the upgrade.
param([Parameter(Mandatory)][string]$Setup, [string]$Older)
$ErrorActionPreference = 'Stop'
$root = Join-Path ([IO.Path]::GetTempPath()) "one-setup-smoke-$([guid]::NewGuid())"
$app = Join-Path $root 'app'
$data = Join-Path $root 'data'
$oldData = $env:ONE_DATA_DIR
$oldPath = $env:PATH
$oldFfmpeg = $env:FFMPEG_DIR
$registration = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{4E7F5139-3B51-42F7-9DBA-3099EB562CF7}_is1'
if (Test-Path -LiteralPath $registration) { throw 'Use a clean account to avoid replacing an existing one installation' }

function Install-One([string]$installer) {
    $p = Start-Process -FilePath (Resolve-Path $installer) -PassThru -Wait -ArgumentList `
        '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/CURRENTUSER', '/NOICONS', "/DIR=`"$app`"", "/LOG=`"$root\setup.log`""
    if ($p.ExitCode -ne 0) { throw "$installer exited with $($p.ExitCode). See $root\setup.log" }
    if (!(Test-Path (Join-Path $app 'one.exe'))) { throw "$installer left no one.exe" }
}

function Start-One {
    # Only what a clean Windows has on its PATH: the program must find its FFmpeg beside itself.
    $env:PATH = "$env:SystemRoot\System32;$env:SystemRoot"
    $env:ONE_DATA_DIR = $data
    Remove-Item Env:FFMPEG_DIR -ErrorAction SilentlyContinue
    $p = Start-Process -FilePath (Join-Path $app 'one.exe') -ArgumentList '--smoke-test' -WorkingDirectory $root `
        -WindowStyle Hidden -PassThru
    if (!$p.WaitForExit(30000)) { $p.Kill(); $p.WaitForExit(); throw 'The installed program did not exit in 30 seconds' }
    if ($p.ExitCode -ne 0) { throw "The installed program exited with $($p.ExitCode)" }
    $env:PATH = $oldPath
}

try {
    New-Item -ItemType Directory -Force $root, $data | Out-Null
    # What the user has: settings in the data folder, and a project and its recording elsewhere.
    Set-Content (Join-Path $data 'prefs.txt') 'zoom=150'
    $project = Join-Path $root 'projects\영상.one.json'
    New-Item -ItemType Directory -Force (Split-Path $project) | Out-Null
    Set-Content $project '{"kept": true}'
    $kept = @{}
    foreach ($f in @((Join-Path $data 'prefs.txt'), $project)) { $kept[$f] = (Get-FileHash $f).Hash }

    Install-One $(if ($Older) { $Older } else { $Setup })
    Start-One
    Install-One $Setup
    Start-One
    Write-Host "Installed, upgraded and started from $app"

    $uninstaller = Get-ChildItem $app -Filter 'unins*.exe' | Select-Object -First 1
    if (!$uninstaller) { throw 'No uninstaller' }
    $p = Start-Process -FilePath $uninstaller.FullName -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART' `
        -PassThru -Wait
    if ($p.ExitCode -ne 0) { throw "The uninstaller exited with $($p.ExitCode)" }
    # The uninstaller finishes from a copy of itself in the temporary folder: give it a moment to remove the folder.
    for ($i = 0; $i -lt 50 -and (Test-Path (Join-Path $app 'one.exe')); $i++) { Start-Sleep -Milliseconds 200 }
    $left = @(Get-ChildItem $app -Recurse -File -ErrorAction SilentlyContinue)
    if ($left.Count) { throw "Uninstall left $($left.FullName -join ', ')" }
    foreach ($f in $kept.Keys) {
        if (!(Test-Path $f) -or (Get-FileHash $f).Hash -ne $kept[$f]) { throw "$f did not come through as it was" }
    }
    Write-Host 'Uninstalled; the data folder and the project are as they were'
} finally {
    $env:FFMPEG_DIR = $oldFfmpeg
    $env:ONE_DATA_DIR = $oldData
    $env:PATH = $oldPath
    if (Test-Path $root) { Remove-Item $root -Recurse -Force -ErrorAction SilentlyContinue }
}
