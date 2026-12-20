param(
    [string]$OutputDirectory = 'target/one-benchmarks',
    [switch]$LongSessionOnly
)
$ErrorActionPreference = 'Stop'
$sha = git rev-parse HEAD
if ($LASTEXITCODE) { throw 'Cannot resolve benchmark commit' }
$dirty = [bool](git status --porcelain)
$mode = if ($LongSessionOnly) { 'long-session' } else { 'full' }
$machine = [ordered]@{
    host = $env:COMPUTERNAME
    cpu = @(Get-CimInstance Win32_Processor | ForEach-Object Name)
    gpu = @(Get-CimInstance Win32_VideoController | Sort-Object Name | Select-Object Name, DriverVersion)
    os = (Get-CimInstance Win32_OperatingSystem).Version
    rust = (rustc -V)
    ffmpeg = [IO.File]::ReadAllText("$PWD/ffmpeg-win/VERSION").Trim()
}
$OutputDirectory = (New-Item -ItemType Directory -Path $OutputDirectory -Force).FullName
$baseline = Get-ChildItem -LiteralPath $OutputDirectory -Filter "$mode-*.json" -File |
    Sort-Object Name -Descending | ForEach-Object { Get-Content -LiteralPath $_.FullName -Raw | ConvertFrom-Json } |
    Where-Object { $_.schema -eq 1 -and !$_.dirty -and
        (ConvertTo-Json $_.machine -Compress -Depth 5) -eq (ConvertTo-Json $machine -Compress -Depth 5) } |
    Select-Object -First 1
$start = [DateTime]::UtcNow
$base = Join-Path $OutputDirectory "$mode-$($start.ToString('yyyyMMdd-HHmmss-fff'))-$($sha.Substring(0,12))"
$metrics = [ordered]@{}
$samples = @()
$command = if ($LongSessionOnly) { 'long-session' } else { 'bench-run' }
& bash scripts/dev.sh $command | Tee-Object -FilePath "$base.log" | ForEach-Object {
    Write-Host $_
    if ($_ -match '\bONE_METRIC\|([^|]+)\|([0-9.eE+-]+)$') {
        $metrics[$Matches[1]] = [double]::Parse($Matches[2], [Globalization.CultureInfo]::InvariantCulture)
    }
    if ($_ -match '\bONE_SAMPLE\|([^|]+)\|(\d+)\|(\d+)\|(\d+)$') {
        $samples += [ordered]@{ round = $Matches[1]; ram_mb = [int]$Matches[2];
            handles = [int]$Matches[3]; vram_mb = [int]$Matches[4] }
    }
}
if ($LASTEXITCODE) { throw "Benchmark failed. See $base.log" }
if (!$samples.Count -or (!$LongSessionOnly -and !$metrics.Count)) { throw "Benchmark metrics missing. See $base.log" }
$json = [ordered]@{
    schema = 1; commit = $sha; dirty = $dirty; utc = $start.ToString('o'); machine = $machine
    metrics = $metrics; session = $samples
} | ConvertTo-Json -Depth 6
[IO.File]::WriteAllText("$base.json.tmp", $json)
Move-Item -LiteralPath "$base.json.tmp" -Destination "$base.json"
$rows = @('# 성능 측정', '', "커밋 $sha (작업 트리 변경 $dirty)", '')
if ($baseline) { $rows += "이전 커밋 $($baseline.commit)" }
else { $rows += '같은 장비와 도구 버전의 이전 결과가 없습니다.' }
$rows += '', '| 지표 | 현재 | 이전 | 변화 | 경고 |', '| --- | ---: | ---: | ---: | --- |'
function Compare-Value($name, $value, $previous) {
    if ($null -eq $previous) { return "| $name | $value | | | |" }
    $delta = [math]::Round($value - $previous, 2)
    $warning = if (($name -like '* fps' -and $delta -lt 0) -or
        ($name -notlike '* fps' -and $delta -gt 0)) { '이전 측정보다 저하' }
    return "| $name | $value | $previous | $delta | $warning |"
}
foreach ($name in $metrics.Keys) {
    $value = [math]::Round($metrics[$name], 2)
    $previous = if ($baseline) { $baseline.metrics.PSObject.Properties[$name].Value }
    $rows += Compare-Value $name $value $previous
}
foreach ($sample in $samples) {
    $old = $baseline.session | Where-Object round -eq $sample.round | Select-Object -First 1
    foreach ($key in @('ram_mb', 'handles', 'vram_mb')) {
        $previous = if ($old) { $old.$key }
        $rows += Compare-Value "세션 $($sample.round) $key" $sample[$key] $previous
    }
}
$rows += '', '변동 폭을 파악하는 동안 차이는 참고용으로 표시합니다.'
[IO.File]::WriteAllLines("$base.md", [string[]]$rows)
Write-Host "$base.json"
Write-Host "$base.md"
