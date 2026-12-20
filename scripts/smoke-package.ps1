param([Parameter(Mandatory)][string]$Zip)
$ErrorActionPreference = 'Stop'
$dir = Join-Path ([IO.Path]::GetTempPath()) "one-smoke-$([guid]::NewGuid())"
$oldPath = $env:PATH
$oldData = $env:ONE_DATA_DIR
$oldFfmpeg = $env:FFMPEG_DIR
try {
    Expand-Archive -LiteralPath $Zip -DestinationPath $dir
    $exe = @(Get-ChildItem -LiteralPath $dir -Recurse -Filter one.exe -File)
    if ($exe.Count -ne 1) { throw 'Expected one packaged one.exe' }
    $env:PATH = "$env:SystemRoot\System32;$env:SystemRoot"
    $env:ONE_DATA_DIR = Join-Path $dir 'data'
    Remove-Item Env:FFMPEG_DIR -ErrorAction SilentlyContinue
    $process = Start-Process -FilePath $exe[0].FullName -ArgumentList '--smoke-test' `
        -WorkingDirectory $dir -WindowStyle Hidden -PassThru
    if (!$process.WaitForExit(30000)) {
        $process.Kill()
        $process.WaitForExit()
        throw 'Packaged executable did not exit in 30 seconds'
    }
    if ($process.ExitCode -ne 0) { throw "Packaged executable exited with $($process.ExitCode)" }
    Write-Host 'Packaged executable loaded FFmpeg and exited successfully'
} finally {
    $env:PATH = $oldPath
    $env:ONE_DATA_DIR = $oldData
    $env:FFMPEG_DIR = $oldFfmpeg
    if (Test-Path -LiteralPath $dir) { Remove-Item -LiteralPath $dir -Recurse -Force }
}
