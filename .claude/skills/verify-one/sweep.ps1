#!/usr/bin/env pwsh
#requires -Version 7
<#
Runs the journeys of `features/` on one build and keeps the evidence, so that two builds can be compared.

  sweep.ps1 -Exe one.exe -Out DIR            every journey, then the pictures of every window (two minutes)
  sweep.ps1 -Compare DIR_A -With DIR_B       what differs between the evidence of two builds

The runs share one work folder, target/verify/run, as its path is on the screen and in the project file. Only the
evidence in -Out stays.
#>
param([string]$Exe, [string]$Out, [string]$Compare, [string]$With)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.Encoding]::UTF8
$repo = (Resolve-Path (Join-Path $PSScriptRoot '../../..')).Path
$ffmpeg = Join-Path $repo 'ffmpeg/cli/ffmpeg.exe'
$verify = Join-Path $repo 'target/verify'

if ($Compare) {
    $a, $b = $Compare, $With | ForEach-Object { (Resolve-Path $_).Path }
    $names = Get-ChildItem $a, $b -File | Where-Object Extension -In '.png', '.ppm', '.json', '.md5', '.txt' |
        ForEach-Object Name | Sort-Object -Unique
    $different = 0
    foreach ($name in $names) {
        $pair = @($a, $b | ForEach-Object { Join-Path $_ $name })
        if (-not (Test-Path $pair[0]) -or -not (Test-Path $pair[1])) { "only one has  $name"; $different++; continue }
        if ((Get-FileHash $pair[0]).Hash -eq (Get-FileHash $pair[1]).Hash) { "same          $name"; continue }
        $different++
        if ($name -match '\.(png|ppm)$') {
            $said = & $ffmpeg -hide_banner -i $pair[0] -i $pair[1] -lavfi psnr -f null - 2>&1 | Select-String 'average:\S+'
            "DIFFERENT     $name psnr $($said.Matches.Value)"
        } else { "DIFFERENT     $name" }
    }
    "$($names.Count) compared, $different different"
    exit ($different -gt 0 ? 1 : 0)
}

$Exe = (Resolve-Path $Exe).Path
[void](New-Item -ItemType Directory -Force $Out)
$Out = (Resolve-Path $Out).Path
$run = Join-Path $verify 'run'
$transcript = Join-Path $Out 'transcript.log'
$problems = 0
"$Exe $((Get-FileHash $Exe).Hash)" | Set-Content $transcript

function Say($good, $what) {
    "$($good ? 'ok    ' : 'FAILED') $what" | Tee-Object -Append $transcript
    if (-not $good) { $script:problems++ }
}
function Drive($command, $with = @{}) {
    $said = & (Join-Path $PSScriptRoot 'drive.ps1') $command -Run $run @with
    Say ($LASTEXITCODE -eq 0) "$command $($with.Values -join ' ') => $($said -join "`n       ")"
}
function Shot($name) { Drive shot @{ Out = "$Out\$name.png" } }
# The project as saved: the app writes it a second after the last change. `$clips` is where each clip of the first
# picture track has to start and how long it has to be, in seconds.
function Saved($name, $clips, $cues = 0) {
    Start-Sleep -Milliseconds 300
    Drive wait @{ Name = '*저장됨' }
    Copy-Item "$run/data/project.one.json" "$Out\$name.json"
    $project = (Get-Content "$Out\$name.json" -Raw | ConvertFrom-Json).project
    $has = @($project.tracks | Where-Object kind -EQ 'Video')[0].clips |
        ForEach-Object { '{0:0.0}+{1:0.0}' -f ($_.start / 705600000), ($_.duration / 705600000) }
    $said = "$has, $($project.subtitles.Count) subtitles"
    Say ($said -eq "$clips, $cues subtitles") "$name holds $said"
}
function Fresh {
    if (Test-Path $run) { Remove-Item -Recurse -Force $run }
    [void](New-Item -ItemType Directory $run)
}

$footage = Join-Path $verify 'footage'
if (-not (Test-Path "$footage/one.mp4")) {
    [void](New-Item -ItemType Directory -Force $footage)
    & $ffmpeg -v error -y -f lavfi -i 'testsrc2=s=1280x720:r=30:d=6' -f lavfi -i "aevalsrc='0.4*sin(2*PI*440*t)*lt(mod(t,2),1.2)':s=48000:d=6" `
        -c:v libx264 -pix_fmt yuv420p -g 30 -c:a aac -shortest "$footage/one.mp4"
}

# features/edit-timeline.md
Fresh
Drive launch @{ Exe = $Exe; Media = "$footage/one.mp4" }
Drive doctor
Shot 'edit-1-imported'
Drive click @{ Name = '타임라인에 추가' }
Drive key @{ Keys = 'Home' }
Drive click @{ Name = '재생' }
Drive click @{ Name = '1초 앞으로*' }
Drive key @{ Keys = 'S' }
Drive click @{ Name = '재생' }
Drive click @{ Name = '1초 앞으로*' }
Drive click @{ Name = '자르기' }
Shot 'edit-2-split'
Saved 'edit-2-split' '0.0+1.0 1.0+1.0 2.0+4.0'
Drive pointer @{ Path = '0.19,0.78' }
Drive click @{ Name = '삭제하고 당기기' }
Shot 'edit-3-deleted'
Saved 'edit-3-deleted' '0.0+1.0 1.0+4.0'
Drive click @{ Name = '실행 취소' }
Saved 'edit-4-undone' '0.0+1.0 1.0+1.0 2.0+4.0'
Drive pointer @{ Path = '0.30,0.78 0.35,0.78 0.45,0.78 0.50,0.78' }
Shot 'edit-5-dragged'
Saved 'edit-5-dragged' '0.0+1.0 1.0+1.0 8.4+4.0'

# features/subtitles.md
Drive key @{ Keys = 'Escape Home' }
Drive click @{ Name = '재생 위치에 자막 넣기' }
Drive wait @{ Name = '자막 삭제' }
Drive click @{ Name = '보기' }
Drive click @{ Name = '전체화면*' }
Shot 'subtitle-1-full-screen'
Drive key @{ Keys = 'Escape' }
Saved 'subtitle-1' '0.0+1.0 1.0+1.0 8.4+4.0' 1

# features/export.md
Drive click @{ Name = '내보내기' }
Shot 'export-1-window'
Drive click @{ Name = '저장 위치 선택' }
Drive dialog @{ File = "$run/out.mp4" }
Drive wait @{ Name = '내보내기 완료*'; Seconds = 90 }
Shot 'export-2-done'
Drive click @{ Name = '내보내기' }
Drive click @{ Type = 'ComboBox'; Nth = 2 }
Drive click @{ Name = 'ProRes*' }
Drive key @{ Keys = 'Escape' }
Drive click @{ Name = '저장 위치 선택' }
Drive dialog @{ File = "$run/out.mov" }
Drive wait @{ Name = '내보내기 완료*out.mov*'; Seconds = 90 }
foreach ($file in 'out.mp4', 'out.mov') {
    # What every decoded picture and all the sound are, whatever the container says of the time it was made.
    if (Test-Path "$run/$file") { & $ffmpeg -v error -i "$run/$file" -f framemd5 - | Set-Content "$Out\export-$file.md5" }
    else { Say $false "no $file" }
}

# features/project.md
Drive tree
Drive stop
Drive launch @{ Exe = $Exe }
Shot 'project-1-reopened'
Saved 'project-1-reopened' '0.0+1.0 1.0+1.0 8.4+4.0' 1
Drive doctor
Drive stop

# features/windows.md: the app's own pictures of itself, one start each.
foreach ($open in 'select', 'export', 'export-prores', 'mixer', 'silence', 'versions', 'keys', 'thumbnail', 'scopes',
    'subtitles', 'many', 'menu-file', 'menu-edit', 'menu-clip', 'menu-play', 'menu-subtitle', 'menu-view', 'clipmenu',
    'source', 'small', 'select,small', 'many,mixer,scopes') {
    Fresh
    Drive open @{ Exe = $Exe; Media = "$footage/one.mp4"; Name = $open; Out = "$Out\window-$($open.Replace(',', '+')).ppm" }
}
"$problems steps failed" | Tee-Object -Append $transcript
exit ($problems ? 1 : 0)
