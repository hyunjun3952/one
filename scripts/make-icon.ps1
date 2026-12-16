# Draws assets/icon/*.svg at each size with Edge, and packs them into assets/icon/one.ico and one-256.png.
# Needs Edge and the ffmpeg command. The results are in git, so a build needs neither.
$ErrorActionPreference = "Stop"; $PSNativeCommandUseErrorActionPreference = $false
$root = Split-Path $PSScriptRoot
$dir = Join-Path $root "assets/icon"
$tmp = Join-Path $env:TEMP "one-icon"
New-Item -ItemType Directory -Force $tmp | Out-Null
$edge = "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe"
$sizes = @{ 16 = "one-small.svg"; 24 = "one-small.svg"; 32 = "one.svg"; 48 = "one.svg"; 64 = "one.svg"; 256 = "one.svg" }
$entries = @()
foreach ($s in ($sizes.Keys | Sort-Object)) {
    $svg = (Join-Path $dir $sizes[$s]) -replace '\\', '/'
    $page = Join-Path $tmp "p$s.html"
    Set-Content $page "<body style='margin:0;background:transparent'><img src='file:///$svg' width=$s height=$s style='display:block'>" -Encoding utf8
    $big = Join-Path $tmp "big$s.png"
    & $edge --headless --disable-gpu --hide-scrollbars "--user-data-dir=$tmp\profile" --default-background-color=00000000 --window-size=600,600 "--screenshot=$big" "file:///$($page -replace '\\','/')" 2>$null | Out-Null
    $png = Join-Path $tmp "i$s.png"
    ffmpeg -v error -y -i $big -vf "crop=${s}:${s}:0:0,format=rgba" $png
    if ($LASTEXITCODE) { throw "ffmpeg failed" }
    $entries += [pscustomobject]@{ Size = $s; Data = [IO.File]::ReadAllBytes($png) }
}
Copy-Item (Join-Path $tmp "i256.png") (Join-Path $dir "one-256.png") -Force
# ICO: a header, one entry for each picture, then the PNG files.
$out = New-Object IO.MemoryStream
$w = New-Object IO.BinaryWriter $out
$w.Write([uint16]0); $w.Write([uint16]1); $w.Write([uint16]$entries.Count)
$offset = 6 + 16 * $entries.Count
foreach ($e in $entries) {
    $dim = if ($e.Size -ge 256) { 0 } else { $e.Size }
    $w.Write([byte]$dim); $w.Write([byte]$dim); $w.Write([byte]0); $w.Write([byte]0)
    $w.Write([uint16]1); $w.Write([uint16]32)
    $w.Write([uint32]$e.Data.Length); $w.Write([uint32]$offset)
    $offset += $e.Data.Length
}
foreach ($e in $entries) { $w.Write($e.Data) }
[IO.File]::WriteAllBytes((Join-Path $dir "one.ico"), $out.ToArray())
"wrote $dir\one.ico ($($entries.Count) sizes)"
