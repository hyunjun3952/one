#!/usr/bin/env pwsh
#requires -Version 7
<#
Drives one.exe on Windows as a user does. It presses controls by their accessible name through UI Automation, and
posts keys and pointer moves to the app's own window, so the real mouse, keyboard and focus stay with whoever uses
the PC. The window sits past the right edge of the last screen.

  drive.ps1 launch  -Run DIR -Exe one.exe [-Media FILE]         start on the data folder of DIR, wait until usable
  drive.ps1 doctor  -Run DIR                                    is the instance of this run worth driving?
  drive.ps1 tree    -Run DIR                                    every control: type, state, name
  drive.ps1 click   -Run DIR -Name NAME [-Type T] [-Nth 0]      press the control of this name; "저장*" for a start
  drive.ps1 set     -Run DIR -Name NAME -Value 1.5 [-Nth 0]     give a slider or number field a value
  drive.ps1 wait    -Run DIR -Name PATTERN [-Seconds 20]        until a control's name matches (-like)
  drive.ps1 key     -Run DIR -Keys "End Left S"                 keys one after another, without Ctrl, Shift or Alt
  drive.ps1 pointer -Run DIR -Path "0.5,0.8 0.6,0.8"            press, move and release; parts of the window, 0 to 1
  drive.ps1 dialog  -Run DIR -File PATH                         answer the open or save dialog of Windows
  drive.ps1 shot    -Run DIR -Out FILE.png                      the window, also when another covers it
  drive.ps1 stop    -Run DIR                                    close this run's instance and no other
  drive.ps1 open    -Run DIR -Exe one.exe -Media FILE -Name select,small -Out FILE.ppm
                                                                one start of the app's own `--shot --open`

Every command ends with exit code 0, or prints why not and ends with 1.
#>
param(
    [Parameter(Mandatory, Position = 0)]
    [ValidateSet('launch', 'open', 'doctor', 'tree', 'click', 'set', 'wait', 'key', 'pointer', 'dialog', 'shot', 'stop')]
    [string]$Command,
    [Parameter(Mandatory)][string]$Run,
    [string]$Exe, [string]$Media, [string]$Name, [string]$Type, [int]$Nth = 0, [int]$Seconds = 20,
    [string]$Keys, [string]$Path, [string]$File, [string]$Out, [double]$Value
)
$ErrorActionPreference = 'Stop'
# The names are Korean, and a pipe would get them in the code page of Windows.
[Console]::OutputEncoding = [Text.Encoding]::UTF8
trap { "$Command failed: $_"; exit 1 }

Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Drawing.Common
Add-Type -Namespace Verify -Name Win -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr w, IntPtr dc, uint flags);
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr w, out Rect r);
[DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr w, out Rect r);
[DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr w, ref Point p);
[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr w, uint m, IntPtr a, IntPtr b);
[DllImport("user32.dll")] public static extern bool GetCursorPos(out Point p);
[DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr w, IntPtr after, int x, int y, int cx, int cy, uint flags);
[DllImport("user32.dll")] public static extern int GetSystemMetrics(int i);
[DllImport("user32.dll")] public static extern uint MapVirtualKey(uint code, uint kind);
[DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr c);
public struct Rect { public int L, T, R, B; }
public struct Point { public int X, Y; }
'@
# Pixels, not the scaled units an unaware program gets.
[void][Verify.Win]::SetProcessDpiAwarenessContext([IntPtr]-4)
$uia = [System.Windows.Automation.AutomationElement]
$all = [System.Windows.Automation.Condition]::TrueCondition
$Run = [IO.Path]::GetFullPath($Run)
$state = Join-Path $Run 'instance.json'

# The process this run started. The start time too: Windows gives the number of an ended process to another.
function Get-Instance {
    if (-not (Test-Path $state)) { throw "nothing was launched in $Run" }
    $s = Get-Content $state -Raw | ConvertFrom-Json
    $p = Get-Process -Id $s.id -ErrorAction SilentlyContinue
    if (-not $p -or $p.StartTime.Ticks -ne $s.started) { throw "the instance of this run is gone (pid $($s.id))" }
    $p
}

function Get-Controls($process) {
    if ($process.MainWindowHandle -eq 0) { return }
    $uia::FromHandle($process.MainWindowHandle).FindAll('Descendants', $all)
}

function Find-Control($process, [scriptblock]$wanted, $seconds) {
    $until = (Get-Date).AddSeconds($seconds)
    do {
        $process.Refresh()
        if ($process.HasExited) { throw 'the app ended' }
        # A control, or the list itself, may go while it is read: read it again.
        $found = @(try { Get-Controls $process | Where-Object { try { & $wanted $_.Current } catch { $false } } }
            catch [System.Windows.Automation.ElementNotAvailableException] { })
        if ($found.Count -gt $Nth) { return $found[$Nth] }
        Start-Sleep -Milliseconds 100
    } while ((Get-Date) -lt $until)
}

function Send-Message($process, [uint32]$message, [long]$a, [long]$b) {
    if (-not [Verify.Win]::PostMessage($process.MainWindowHandle, $message, [IntPtr]$a, [IntPtr]$b)) { throw 'the window took no message' }
}

# A second start in the same folder finds the project the first one left.
function Start-App($arguments) {
    if ((Test-Path $state) -and $(try { Get-Instance } catch { $null })) { throw "the instance of $Run still runs" }
    $exe = (Resolve-Path $Exe).Path
    $data = Join-Path $Run 'data'
    [void](New-Item -ItemType Directory -Force $data)
    $repo = (Resolve-Path (Join-Path $PSScriptRoot '../../..')).Path
    $env:PATH = "$repo\ffmpeg\bin;$env:PATH"
    $env:ONE_DATA_DIR = $data
    $start = @{ FilePath = $exe; PassThru = $true; WorkingDirectory = (Get-Location).Path
        RedirectStandardOutput = Join-Path $Run 'stdout.txt'; RedirectStandardError = Join-Path $Run 'stderr.txt' }
    $arguments = @($arguments | Where-Object { $_ } | ForEach-Object { "`"$_`"" })
    if ($arguments) { $start.ArgumentList = $arguments }
    $p = Start-Process @start
    @{ id = $p.Id; started = $p.StartTime.Ticks; exe = $exe; sha256 = (Get-FileHash $exe).Hash; data = $data } |
        ConvertTo-Json | Set-Content $state
    $p
}

# Puts the window past the right edge of the last screen. It draws there as anywhere, does not cover what the user
# works on, and the real mouse cannot rest on it and light a button up in a picture.
function Move-Aside($process) {
    $right = [Verify.Win]::GetSystemMetrics(76) + [Verify.Win]::GetSystemMetrics(78)
    # -2 is below the windows that stay on top. 0x11: keep the size, do not make it the active window.
    [void][Verify.Win]::SetWindowPos($process.MainWindowHandle, -2, $right + 100, 0, 0, 0, 0x11)
    # WM_MOUSELEAVE, which Windows itself sends only when the real mouse moves next.
    Send-Message $process 0x2A3 0 0
}

# Moves over points of the window's inside, given in pixels, with the main button down.
#
# The app only believes in a pointer while the real mouse is over its window: Windows says "the mouse left" after every
# posted move otherwise. So the window goes under the real mouse, on an empty part of the menu bar, for this moment.
function Send-Drag($process, $points) {
    $w = $process.MainWindowHandle
    $mouse = New-Object Verify.Win+Point
    [void][Verify.Win]::GetCursorPos([ref]$mouse)
    [void][Verify.Win]::SetWindowPos($w, -1, $mouse.X - 600, $mouse.Y - 50, 0, 0, 0x11)
    Start-Sleep -Milliseconds 150
    $at = { param($p) ($p[1] -shl 16) -bor $p[0] }
    try {
        Send-Message $process 0x200 0 (& $at $points[0])
        Start-Sleep -Milliseconds 60
        Send-Message $process 0x201 1 (& $at $points[0])
        foreach ($p in $points) { Send-Message $process 0x200 1 (& $at $p); Start-Sleep -Milliseconds 60 }
        Send-Message $process 0x202 0 (& $at $points[-1])
        Start-Sleep -Milliseconds 100
    } finally { Move-Aside $process }
}

# The inside of the window as the screen would show it with nothing in front.
function Get-Picture($process) {
    $w = $process.MainWindowHandle
    $r = New-Object Verify.Win+Rect
    $c = New-Object Verify.Win+Rect
    $o = New-Object Verify.Win+Point
    [void][Verify.Win]::GetWindowRect($w, [ref]$r)
    [void][Verify.Win]::GetClientRect($w, [ref]$c)
    [void][Verify.Win]::ClientToScreen($w, [ref]$o)
    $whole = [System.Drawing.Bitmap]::new($r.R - $r.L, $r.B - $r.T)
    $g = [System.Drawing.Graphics]::FromImage($whole)
    $dc = $g.GetHdc()
    # 2 is PW_RENDERFULLCONTENT: what the GPU drew as well.
    $drawn = [Verify.Win]::PrintWindow($w, $dc, 2)
    $g.ReleaseHdc($dc)
    if (-not $drawn) { throw 'Windows gave no picture of the window' }
    $whole.Clone([System.Drawing.Rectangle]::new($o.X - $r.L, $o.Y - $r.T, $c.R, $c.B), $whole.PixelFormat)
}

switch ($Command) {
    'launch' {
        $p = Start-App @($Media)
        # The menu bar in the tree says that the first frame is drawn and the app answers.
        if (-not (Find-Control $p { $args[0].Name -eq '파일' } 60)) { throw 'no menu bar after 60 s' }
        Move-Aside $p
        "ready: pid $($p.Id), data $Run\data"
    }
    'open' {
        if (-not $Out) { throw 'give -Out FILE.ppm' }
        $Out = [IO.Path]::GetFullPath($Out)
        $p = Start-App @($Media, '--shot', $Out, '--open', $Name)
        $until = (Get-Date).AddSeconds(60)
        while (-not $p.WaitForExit(300)) {
            # Again and again: the window comes up under the real mouse, and `small` gives it a new size.
            $p.Refresh()
            if ($p.MainWindowHandle -ne 0) { try { Move-Aside $p } catch { } }
            if ((Get-Date) -gt $until) { Stop-Process -Id $p.Id -Force; throw "pid $($p.Id) took no picture in 60 s and was stopped" }
        }
        if (-not (Test-Path $Out)) { throw "no picture: $(Get-Content (Join-Path $Run 'stderr.txt') -Raw)" }
        $Out
    }
    'doctor' {
        $p = Get-Instance
        $s = Get-Content $state -Raw | ConvertFrom-Json
        if ($p.Path -ne $s.exe) { throw "pid $($p.Id) runs $($p.Path)" }
        if ((Get-FileHash $s.exe).Hash -ne $s.sha256) { throw "$($s.exe) was rebuilt after the launch" }
        if (-not (Test-Path (Join-Path $s.data 'lock'))) { throw "the app does not hold $($s.data)" }
        if (-not $p.Responding) { throw 'the window does not answer' }
        if (-not (Find-Control $p { $args[0].Name -eq '파일' } 5)) { throw 'no menu bar' }
        if (Test-Path (Join-Path $s.data 'panic.log')) { throw 'the app wrote panic.log' }
        "healthy: pid $($p.Id), $($p.MainWindowTitle), $($s.exe), data $($s.data)"
    }
    'tree' {
        foreach ($e in Get-Controls (Get-Instance)) {
            $c = $e.Current
            $on = ''
            $toggle = $null
            if ($e.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref]$toggle)) { $on = $toggle.Current.ToggleState }
            $range = $null
            if ($e.TryGetCurrentPattern([System.Windows.Automation.RangeValuePattern]::Pattern, [ref]$range)) { $on = $range.Current.Value }
            '{0,-12} {1,-8} {2,-4} {3}' -f $c.ControlType.ProgrammaticName.Split('.')[1], ($c.IsEnabled ? 'enabled' : 'disabled'), $on, $c.Name
        }
    }
    'click' {
        $p = Get-Instance
        # A menu entry's name ends with its shortcut: "저장*". Without a star the whole name has to be the same.
        # The boxes with a list have no name of their own: `-Type ComboBox -Nth 0`.
        $e = Find-Control $p {
            ($Type ? $args[0].ControlType.ProgrammaticName -eq "ControlType.$Type" : $true) -and
            ($Name.Contains('*') ? $args[0].Name -like $Name : $args[0].Name -eq $Name) -and $args[0].IsEnabled
        } $Seconds
        if (-not $e) { throw "no enabled control '$Name$Type'" }
        $pattern = $null
        foreach ($kind in 'Invoke', 'Toggle', 'SelectionItem') {
            if (-not $e.TryGetCurrentPattern(("System.Windows.Automation.${kind}Pattern" -as [type])::Pattern, [ref]$pattern)) { continue }
            switch ($kind) { 'Invoke' { $pattern.Invoke() } 'Toggle' { $pattern.Toggle() } 'SelectionItem' { $pattern.Select() } }
            # The app acts on it in its next frame. A key that came in the same frame would act before it.
            Start-Sleep -Milliseconds 200
            "pressed '$Name' ($kind)"
            exit 0
        }
        # A box with a list has no such action: press the middle of it.
        $r = $e.Current.BoundingRectangle
        $o = New-Object Verify.Win+Point
        [void][Verify.Win]::ClientToScreen($p.MainWindowHandle, [ref]$o)
        Send-Drag $p @(, @([int]($r.X + $r.Width / 2 - $o.X), [int]($r.Y + $r.Height / 2 - $o.Y)))
        "pressed '$Name$Type' (pointer)"
    }
    'set' {
        $p = Get-Instance
        $range = $null
        $e = Find-Control $p {
            ($Type ? $args[0].ControlType.ProgrammaticName -eq "ControlType.$Type" : $true) -and
            ($Name ? $args[0].Name -like $Name : $true) -and $args[0].IsEnabled -and
            $args[0].ControlType.ProgrammaticName -in 'ControlType.Slider', 'ControlType.Spinner'
        } $Seconds
        if (-not $e) { throw "no slider or number field '$Name$Type'" }
        if (-not $e.TryGetCurrentPattern([System.Windows.Automation.RangeValuePattern]::Pattern, [ref]$range)) { throw "'$Name$Type' takes no value" }
        $range.SetValue($Value)
        Start-Sleep -Milliseconds 200
        "set '$Name$Type' $Nth to $Value"
    }
    'wait' {
        # The name as it was found: the control may be gone by now.
        $e = Find-Control (Get-Instance) { if ($args[0].Name -like $Name) { $script:seen = $args[0].Name; $true } } $Seconds
        if (-not $e) { throw "nothing like '$Name' in $Seconds s" }
        $seen
    }
    'key' {
        $p = Get-Instance
        foreach ($k in $Keys.Split(' ')) {
            $code = switch ($k) {
                'Space' { 0x20 } 'Enter' { 0x0D } 'Escape' { 0x1B } 'Home' { 0x24 } 'End' { 0x23 }
                'Left' { 0x25 } 'Right' { 0x27 } 'Up' { 0x26 } 'Down' { 0x28 } 'Delete' { 0x2E }
                # The app asks Windows whether Ctrl and Shift are down, and a posted key does not press them.
                default { if ($k -cnotmatch '^[A-Z0-9]$') { throw "no key '$k': press the menu entry instead" } [int][char]$k }
            }
            $scan = [long][Verify.Win]::MapVirtualKey($code, 0) -shl 16
            Send-Message $p 0x100 $code (1 -bor $scan)
            Send-Message $p 0x101 $code (0xC0000001L -bor $scan)
            Start-Sleep -Milliseconds 60
        }
        "sent $Keys"
    }
    'pointer' {
        $p = Get-Instance
        $r = New-Object Verify.Win+Rect
        [void][Verify.Win]::GetClientRect($p.MainWindowHandle, [ref]$r)
        $points = @(foreach ($at in $Path.Split(' ')) {
                $x, $y = $at.Split(',') | ForEach-Object { [double]::Parse($_, [cultureinfo]::InvariantCulture) }
                , @([int]($x * $r.R), [int]($y * $r.B))
            })
        Send-Drag $p $points
        "went over $($points.Count) points"
    }
    'dialog' {
        $p = Get-Instance
        $File = [IO.Path]::GetFullPath($File)
        $until = (Get-Date).AddSeconds($Seconds)
        do {
            Start-Sleep -Milliseconds 200
            # A window of its own under the app's. Windows' dialog, or one that a file manager puts in its place.
            $parts = @($uia::FromHandle($p.MainWindowHandle).FindAll('Children', $all) |
                    Where-Object { $_.Current.NativeWindowHandle -ne 0 } | ForEach-Object { $_.FindAll('Descendants', $all) })
            $field = $parts | Where-Object { $_.Current.ControlType.ProgrammaticName -eq 'ControlType.Edit' -and
                $_.Current.Name -match '^(File name|파일 이름)' } | Select-Object -First 1
            $go = $parts | Where-Object { $_.Current.ControlType.ProgrammaticName -eq 'ControlType.Button' -and
                $_.Current.Name -match '^(Save|Open|Select|저장|열기)' } | Select-Object -First 1
        } while (-not ($field -and $go) -and (Get-Date) -lt $until)
        if (-not ($field -and $go)) { throw 'no file dialog' }
        $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($File)
        $go.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
        "answered with $File"
    }
    'shot' {
        $p = Get-Instance
        if (-not $Out) { throw 'give -Out FILE.png' }
        $Out = [IO.Path]::GetFullPath($Out)
        [void](New-Item -ItemType Directory -Force (Split-Path $Out))
        # Pictures and waveforms come a moment later: the window has settled when two pictures of it are the same.
        $until = (Get-Date).AddSeconds($Seconds)
        $last = ''
        do {
            $picture = Get-Picture $p
            $picture.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png)
            $before, $last = $last, (Get-FileHash $Out).Hash
            Start-Sleep -Milliseconds 400
        } while ($last -ne $before -and (Get-Date) -lt $until)
        "$Out ($($picture.Width)x$($picture.Height)$($last -ne $before ? ', still changing' : ''))"
    }
    'stop' {
        $p = Get-Instance
        # A file manager that takes over the file window stays on as a child and holds stderr.txt open.
        $all = Get-CimInstance Win32_Process
        $left = @($p.Id)
        for ($i = 0; $i -lt $left.Count; $i++) {
            $left += @($all | Where-Object { $_.ParentProcessId -eq $left[$i] -and $_.CreationDate -ge $p.StartTime } |
                ForEach-Object ProcessId)
        }
        [void]$p.CloseMainWindow()
        if (-not $p.WaitForExit(15000)) {
            Stop-Process -Id $p.Id -Force
            throw "pid $($p.Id) did not close in 15 s and was stopped"
        }
        $left | Select-Object -Skip 1 |
            ForEach-Object { Stop-Process -Id $_ -Force -ErrorAction SilentlyContinue }
        "closed pid $($p.Id)"
    }
}
exit 0
