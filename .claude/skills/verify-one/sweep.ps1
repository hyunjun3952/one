#!/usr/bin/env pwsh
#requires -Version 7
<#
Runs the journeys of `features/` on one build and keeps the evidence, so that two builds can be compared.

  sweep.ps1 -Exe one.exe -Out DIR            every journey, then the pictures of every window (three minutes)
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
    $names = Get-ChildItem $a, $b -File | Where-Object Extension -In '.png', '.ppm', '.json', '.md5', '.otio', '.txt' |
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
# The project as saved: the app writes it a second after the last change. `$read` says what of it has to be `$expected`.
function Kept($name, $expected, [scriptblock]$read) {
    Start-Sleep -Milliseconds 300
    Drive wait @{ Name = '*저장됨' }
    Copy-Item "$run/data/project.one.json" "$Out\$name.json"
    $project = (Get-Content "$Out\$name.json" -Raw | ConvertFrom-Json).project
    $said = & $read $project
    Say ($said -eq $expected) "$name holds $said"
}
function Seconds($time) { '{0:0.0}' -f ($time / 705600000) }
# Where each clip of the first picture track starts and how long it is, in seconds.
function Clips($project) {
    "$(@($project.tracks | Where-Object kind -EQ 'Video')[0].clips |
        ForEach-Object { "$(Seconds $_.start)+$(Seconds $_.duration)" })"
}
function Saved($name, $clips, $cues = 0) {
    Kept $name "$clips, $cues subtitles" { param($p) "$(Clips $p), $($p.subtitles.Count) subtitles" }
}
function Menu($menu, $entry) {
    Drive click @{ Name = $menu }
    Drive click @{ Name = $entry }
}
# The loudest sample between two times of a file, in dB.
function Loudest($file, $from, $to) {
    $said = & $ffmpeg -hide_banner -ss $from -to $to -i $file -af volumedetect -vn -f null - 2>&1 |
        Select-String 'max_volume: (\S+)'
    [double]::Parse($said.Matches.Groups[1].Value, [cultureinfo]::InvariantCulture)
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
# Two cameras at one moment: other pictures, the same sound, and the second started a second later.
foreach ($camera in @{ n = 1; picture = 'testsrc2'; late = 0 }, @{ n = 2; picture = 'smptebars'; late = 1 }) {
    if (Test-Path "$footage/camera-$($camera.n).mp4") { continue }
    $t = "(t+$($camera.late))"
    & $ffmpeg -v error -y -f lavfi -i "$($camera.picture)=s=1280x720:r=30:d=6" `
        -f lavfi -i "aevalsrc='0.4*sin(2*PI*440*t)*lt(mod($t*$t*0.7,1.9),0.9)':s=48000:d=6" `
        -c:v libx264 -pix_fmt yuv420p -g 30 -c:a aac "$footage/camera-$($camera.n).mp4"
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

# features/multicam.md
Fresh
Drive launch @{ Exe = $Exe; Media = "$footage/camera-1.mp4" }
Drive click @{ Name = '타임라인에 추가' }
Drive click @{ Name = '가져오기' }
Drive dialog @{ File = "$footage/camera-2.mp4" }
Drive wait @{ Name = 'camera-2.mp4' }
Drive click @{ Name = '더블클릭*'; Nth = 1 }
Drive click @{ Name = '타임라인에 추가' }
Saved 'multicam-1-two-films' '0.0+6.0 6.0+6.0'
Menu '편집' '모두 선택*'
Drive click @{ Name = '클립' }
Drive click @{ Name = '멀티캠' }
Drive click @{ Name = '멀티캠 만들기*' }
Drive wait @{ Name = '멀티캠 생성: 각도 2개' }
Menu '보기' '멀티캠 각도'
Drive key @{ Keys = 'Home' }
Menu '재생' '1초 앞으로*'
Menu '재생' '1초 앞으로*'
Drive key @{ Keys = '2' }
Shot 'multicam-2-switched'
# The second camera at 2 s of the timeline is 1 s into its file. The sound stays that of the first.
Kept 'multicam-2-switched' 'camera-1.mp4@0.0 camera-2.mp4@1.0 / camera-1.mp4@0.0 camera-1.mp4@2.0' {
    param($p)
    $rows = foreach ($track in $p.tracks | Where-Object { $_.clips }) {
        "$($track.clips | ForEach-Object {
            $clip = $_
            "$(Split-Path -Leaf ($p.media | Where-Object id -EQ $clip.media).path)@$(Seconds $clip.source_in)"
        })"
    }
    $rows -join ' / '
}
Drive doctor
Drive stop

# features/nesting.md
Fresh
Drive launch @{ Exe = $Exe; Media = "$footage/one.mp4" }
Drive click @{ Name = '타임라인에 추가' }
Drive key @{ Keys = 'Home' }
Menu '재생' '1초 앞으로*'
Drive key @{ Keys = 'S M D' }
Menu '클립' '선택한 클립을 하나로 중첩*'
Shot 'nesting-1-nested'
Saved 'nesting-1-nested' '0.0+1.0 1.0+5.0'
Menu '클립' '중첩 열기*'
Drive key @{ Keys = 'Home' }
Menu '재생' '1초 앞으로*'
Menu '재생' '1초 앞으로*'
Drive key @{ Keys = 'S Home D' }
Drive click @{ Name = '삭제하고 당기기' }
Shot 'nesting-2-inside'
# The clip outside is as long as what is left inside.
Saved 'nesting-2-inside' '0.0+1.0 1.0+3.0'

# features/otio.md: the whole timeline, also with the sequence open.
Menu '파일' '타임라인 내보내기*'
Drive dialog @{ File = "$run/out.otio" }
Drive wait @{ Name = '저장:*out.otio' }
if (Test-Path "$run/out.otio") {
    Copy-Item "$run/out.otio" "$Out/otio.otio"
    $timeline = Get-Content "$run/out.otio" -Raw | ConvertFrom-Json -Depth 100
    $said = "$($timeline.OTIO_SCHEMA), $($timeline.tracks.markers.Count) markers"
    foreach ($track in $timeline.tracks.children) {
        $said += ", $($track.kind)"
        foreach ($item in $track.children) {
            $said += " $($item.OTIO_SCHEMA)@$($item.source_range.start_time.value)+$($item.source_range.duration.value)"
        }
    }
    $expected = 'Clip.2@0+30 Stack.1@0+90'
    Say ($said -eq "Timeline.1, 1 markers, Video $expected, Audio $expected") "otio holds $said"
} else { Say $false 'no out.otio' }

Menu '클립' '중첩에서 나가기*'
Drive key @{ Keys = 'End Left D' }
Menu '클립' '중첩 풀기*'
Shot 'nesting-3-unnested'
Kept 'nesting-3-unnested' '0.0+1.0 1.0+3.0, 0 sequences' {
    param($p) "$(Clips $p), $(@($p.media | Where-Object generated).Count) sequences"
}
Drive doctor
Drive stop

# features/colour.md
Fresh
Drive launch @{ Exe = $Exe; Media = "$footage/one.mp4" }
Drive click @{ Name = '타임라인에 추가' }
Drive key @{ Keys = 'Home D' }
Drive click @{ Name = '화면 · V1' }
Drive click @{ Name = '소리 · A1' }
Drive click @{ Name = '화질·색' }
Drive set @{ Name = '채도'; Value = -100 }
Drive set @{ Name = '노출*'; Value = 50 }
Menu '보기' '스코프'
Shot 'colour-1-grey'
$look = { param($p) $look = $p.tracks[0].clips[0].look; "saturation $([double]$look.saturation), exposure $([double]$look.exposure)" }
Kept 'colour-1-grey' 'saturation -1, exposure 0.5' $look
Drive click @{ Name = '실행 취소' }
Drive click @{ Name = '실행 취소' }
Shot 'colour-2-undone'
Kept 'colour-2-undone' 'saturation 0, exposure 0' $look
Drive doctor
Drive stop

# features/sound.md
Fresh
Drive launch @{ Exe = $Exe; Media = "$footage/one.mp4" }
Drive click @{ Name = '타임라인에 추가' }
Menu '보기' '믹서'
# With nothing selected the numbers of the mixer are the only ones: volume, left and right, three bands, ...
Drive set @{ Type = 'Spinner'; Nth = 0; Value = 50 }
Drive set @{ Type = 'Spinner'; Nth = 1; Value = -1 }
Drive set @{ Type = 'Spinner'; Nth = 2; Value = 6 }
Shot 'sound-1-mixer'
Menu '보기' '믹서'
Drive key @{ Keys = 'Home D' }
Drive set @{ Name = '클립 볼륨'; Value = -6 }
Drive set @{ Name = '페이드 인'; Value = 1 }
Shot 'sound-2-clip'
Kept 'sound-2-clip' 'track 0.5 -1 6, clip 0.50, fade 1.0' {
    param($p)
    $track = @($p.tracks | Where-Object kind -EQ 'Audio')[0]
    $clip = $track.clips[0]
    "track $($track.mix.volume) $($track.mix.pan) $($track.mix.low), clip $('{0:0.00}' -f $clip.volume), fade $(Seconds $clip.fade_in)"
}
Drive click @{ Name = '내보내기' }
Drive click @{ Name = '저장 위치 선택' }
Drive dialog @{ File = "$run/sound.mp4" }
Drive wait @{ Name = '내보내기 완료*sound.mp4'; Seconds = 90 }
if (Test-Path "$run/sound.mp4") {
    $start, $later = (Loudest "$run/sound.mp4" 0 0.1), (Loudest "$run/sound.mp4" 1 1.15)
    Say ($later - $start -gt 10) "sound.mp4 fades in: $start dB, then $later dB"
} else { Say $false 'no sound.mp4' }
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
