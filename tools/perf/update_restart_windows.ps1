# Times 重启以更新 on Windows, from the click to the new version's first frame, in phases, and checks
# the chain update → installer over it → uninstall. The Windows side of tools/perf/update_restart.py.
#
#   update_restart_windows.ps1 -Old <setup.exe> -New <quiet-md-9.9.9-windows-x64-setup.exe> -Out <dir>
#       [-Runs 4] [-Swap 1|0] [-Library <template>] [-Chain] [-Python <python.exe>]
#
# Both installers come from a devtools build made with a throwaway update key (docs/UPDATES.md,
# Testing), the new one compiled with /DAppVersion=9.9.9 and signed with that key: <New>.minisig beside
# it. Each run installs <Old> silently into a folder of its own under <Out> (the PATH left alone), serves
# <New> on 127.0.0.1, starts the installed copy with its own library and plays the devtools step
# `update`: 检查更新, wait for the package (and, with this change, its files unpacked), then the 重启
# button's path. `-Swap 0` sets QUIET_MD_UPDATE_SWAP=0: the installer runs as before the change.
# Needs the signed-in desktop: run it from an Interactive scheduled task, not over ssh.
#
# Phases (ms): quit = click → old process gone; swap = → new process started (the
# helper's wait, the move or the installer); start = → its first frame; list = → the library listed (0 when before).
# -Chain: after one update (Swap as given), runs <New> over it silently, then the uninstaller, checking
# files and the uninstaller's entry at each step; then (-Swap 1) a staged file held open makes the
# move fail, which must put the old files back and end in the installer's update.
param([Parameter(Mandatory)] [string]$Old, [Parameter(Mandatory)] [string]$New, [Parameter(Mandatory)] [string]$Out,
      [int]$Runs = 4, [int]$Swap = 1, [string]$Library, [switch]$Chain)
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force $Out | Out-Null
$version = '9.9.9'
$name = "quiet-md-$version-windows-x64-setup.exe"
$srv = Join-Path $Out 'srv'
Remove-Item -Recurse -Force $srv -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force "$srv\latest", "$srv\v$version" | Out-Null
Copy-Item $New "$srv\v$version\$name"
$port = Get-Random -Minimum 20000 -Maximum 40000
# A file server on 127.0.0.1 (a TCP listener needs no URL reservation, unlike HttpListener).
$server = Start-Job -ArgumentList $srv, $port -ScriptBlock {
    param($root, $port)
    $l = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, $port); $l.Start()
    while ($true) {
        $c = $l.AcceptTcpClient(); $s = $c.GetStream(); $r = [IO.StreamReader]::new($s)
        $line = $r.ReadLine(); while ($r.ReadLine()) {}
        $path = Join-Path $root ([Uri]::UnescapeDataString(($line -split ' ')[1].Split('?')[0]).TrimStart('/'))
        if (Test-Path -LiteralPath $path -PathType Leaf) { $body = [IO.File]::ReadAllBytes($path); $head = "HTTP/1.1 200 OK`r`nContent-Length: $($body.Length)`r`nConnection: close`r`n`r`n" }
        else { $body = [byte[]]@(); $head = "HTTP/1.1 404 Not Found`r`nContent-Length: 0`r`nConnection: close`r`n`r`n" }
        $h = [Text.Encoding]::ASCII.GetBytes($head); $s.Write($h, 0, $h.Length); $s.Write($body, 0, $body.Length); $s.Flush(); $c.Close()
    }
}
$manifest = @{ version = $version; url = "http://127.0.0.1:$port/v$version/$name"; size = (Get-Item $New).Length; signature = [IO.File]::ReadAllText("$New.minisig") }
[IO.File]::WriteAllText("$srv\latest\update-windows-x64.json", ($manifest | ConvertTo-Json))
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{59DC98EE-A136-40C9-A7BD-EB0CC50E37C2}_is1'
$cache = Join-Path $env:LOCALAPPDATA 'quiet.md\updates'
$results = [Collections.ArrayList]::new()
function Check($what, $ok, $detail = '') { [void]$results.Add([pscustomobject]@{ check = $what; ok = [bool]$ok; detail = "$detail" }); "{0} {1} {2}" -f ($(if ($ok) { 'PASS' } else { 'FAIL' })), $what, $detail }
function Now { [DateTimeOffset]::Now.ToUnixTimeMilliseconds() }
function Install($exe, $dir, $log) { (Start-Process -FilePath $exe -Wait -PassThru -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/NOICONS', '/MERGETASKS="!addtopath"', "/DIR=`"$dir`"", "/LOG=`"$log`"").ExitCode }

# One update of the copy installed in $dir; the phases, and the run's folder.
function Update($n, $dir, $swap, [switch]$LockStaged) {
    $d = Join-Path $Out "run-$n"
    Remove-Item -Recurse -Force $d -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Force "$d\cloud" | Out-Null
    if ($Library) { Copy-Item -Recurse $Library "$d\lib" } else { New-Item -ItemType Directory -Force "$d\lib" | Out-Null }
    New-Item -ItemType Directory -Force "$d\lib\.quiet" | Out-Null
    [IO.File]::WriteAllText("$d\lib\.quiet\preferences.json", '{"language":"en","english":true}')
    Remove-Item -Recurse -Force (Join-Path $cache $version) -ErrorAction SilentlyContinue
    $script = "$d\script.txt"; $marks = "$d\marks.txt"
    # Once the old copy has listed the library and written its parse cache, as a copy in use has.
    [IO.File]::WriteAllText($script, "listed`nwait 3000`nupdate`n")
    $env:QUIET_MD_HOME = "$d\lib"; $env:QUIET_CLOUD_HOME = "$d\cloud"; $env:QUIET_MD_UPDATE_URL = "http://127.0.0.1:$port/latest"
    $env:QUIET_NO_TELEMETRY = '1'; $env:FDL_SCRIPT = $script; $env:FDL_FRAMES = '1'; $env:FDL_MARKS = $marks; $env:QUIET_MD_UPDATE_SWAP = "$swap"
    $exe = Join-Path $dir 'quiet_md.exe'
    $p = Start-Process -FilePath $exe -PassThru -RedirectStandardError "$d\log-old.txt" -RedirectStandardOutput "$d\out-old.txt"
    $null = $p.Handle   # kept, or the wait below cannot see its exit
    # The first open of a big library reads every note (minutes on Windows); the restart gets its own 90 s.
    $t = @{}; $end = (Get-Date).AddSeconds(600)
    while ((Get-Date) -lt $end -and !$p.HasExited) {
        if ((Test-Path $marks) -and ((Get-Content $marks -Raw) -match 'update-restart epoch-ms ([\d.]+)')) { $t.click = [double]$Matches[1]; [IO.File]::WriteAllText($script, "wait 800`nquit`n")
            # A staged file the move cannot take (open without delete sharing), until the run ends.
            if ($LockStaged) { $script:lock = [IO.File]::Open((Join-Path $cache "$version\files\LICENSE"), 'Open', 'Read', 'ReadWrite') }
            break }
        Start-Sleep -Milliseconds 5
    }
    if (!$t.click) { Stop-Process $p -Force -ErrorAction SilentlyContinue; throw "run ${n}: no restart (see $d)" }
    $end = (Get-Date).AddSeconds(90)
    [void]$p.WaitForExit(90000)
    $t.exit = Now
    # The helper is this same program (--update-swap), started at the click: the new version is the
    # copy at that path without it on its command line.
    $newp = $null
    while ((Get-Date) -lt $end -and !$newp) {
        $newp = Get-CimInstance Win32_Process -Filter "Name='quiet_md.exe'" | Where-Object { $_.ExecutablePath -ieq $exe -and $_.ProcessId -ne $p.Id -and $_.CommandLine -notlike '*--update-swap*' } |
            ForEach-Object { Get-Process -Id $_.ProcessId -ErrorAction SilentlyContinue } | Select-Object -First 1
        if (!$newp) { Start-Sleep -Milliseconds 5 }
    }
    if (!$newp) { throw "run ${n}: the new version never started (see $d)" }
    $t.exec = ([DateTimeOffset]$newp.StartTime).ToUnixTimeMilliseconds()
    while ((Get-Date) -lt $end) {
        $m = if (Test-Path $marks) { Get-Content $marks -Raw } else { '' }
        # The old copy's lines are there too: the first after the click.
        $after = { param($what) [regex]::Matches($m, "$what epoch-ms ([\d.]+)") | ForEach-Object { [double]$_.Groups[1].Value } | Where-Object { $_ -gt $t.click } | Select-Object -First 1 }
        $t.frame = & $after 'first-frame'
        $l = & $after 'listed'
        if ($t.frame -and $l) { $t.listed = [Math]::Max($l, $t.frame); break }
        Start-Sleep -Milliseconds 5
    }
    # The new copy plays the rewritten script: it waits and quits.
    if (!$newp.WaitForExit(30000)) { Stop-Process $newp -Force; "run ${n}: the new copy had to be stopped" }
    if ($script:lock) { $script:lock.Close(); $script:lock = $null }
    foreach ($k in 'QUIET_MD_HOME', 'QUIET_CLOUD_HOME', 'QUIET_MD_UPDATE_URL', 'FDL_SCRIPT', 'FDL_FRAMES', 'FDL_MARKS', 'QUIET_MD_UPDATE_SWAP') { Remove-Item "env:$k" -ErrorAction SilentlyContinue }
    if (!$t.frame -or !$t.listed) { throw "run ${n}: no first frame or listing from the new version (see $d)" }
    [pscustomobject]@{ quit = $t.exit - $t.click; swap = $t.exec - $t.exit; start = $t.frame - $t.exec; list = $t.listed - $t.frame; total = $t.frame - $t.click; content = $t.listed - $t.click }
}

try {
    if ($Chain) {
        $dir = Join-Path $Out 'app-chain'
        Check 'old installs' ((Install $Old $dir "$Out\chain-install-old.log") -eq 0)
        Check 'old: entry says 0.2.10' ((Get-ItemProperty $key).DisplayVersion -eq '0.2.10') (Get-ItemProperty $key).DisplayVersion
        # What the app does after the download: the new installer unpacks without registering anything.
        $snap = { $p = Get-ItemProperty $key; '{0}|{1}|{2}|{3}|{4}' -f $p.DisplayVersion, $p.InstallLocation, [Environment]::GetEnvironmentVariable('Path', 'User'), (Test-Path 'HKCU:\Software\Classes\quietmd'), (Test-Path "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Quiet.lnk") }
        $before = & $snap
        $stage = Join-Path $Out 'stage-probe'
        Remove-Item -Recurse -Force $stage -ErrorAction SilentlyContinue
        $c = (Start-Process -FilePath $New -Wait -PassThru -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/STAGE=1', "/DIR=`"$stage`"").ExitCode
        Check '/STAGE=1 unpacks (quiet_md.exe, registration)' (($c -eq 0) -and (Test-Path "$stage\quiet_md.exe") -and (Test-Path "$stage\registration")) "exit $c"
        Check '/STAGE=1: no uninstaller' (!(Get-ChildItem $stage -Filter 'unins*'))
        Check '/STAGE=1: entry, PATH, quietmd://, Start menu unchanged' ((& $snap) -eq $before) (& $snap)
        Remove-Item -Recurse -Force $stage -ErrorAction SilentlyContinue
        $r = Update 'chain' $dir $Swap
        "update: " + ($r | ConvertTo-Json -Compress)
        $log = Get-Content (Join-Path $env:LOCALAPPDATA 'quiet.md\logs\quiet-md.log') -Tail 30 | Out-String
        if ($Swap -eq 1) { Check 'update moved the files in' ($log -match "$version moved in and started") }
        Check 'update: entry says 9.9.9' ((Get-ItemProperty $key).DisplayVersion -eq $version) (Get-ItemProperty $key).DisplayVersion
        Check 'update: DisplayName follows' ((Get-ItemProperty $key).DisplayName -eq "Quiet $version") (Get-ItemProperty $key).DisplayName
        Check 'update: new THIRD_PARTY.md in place' ((Get-Content "$dir\THIRD_PARTY.md" -Raw) -match 'update test 9\.9\.9')
        Check 'update: nothing left aside' (!(Get-ChildItem $dir -Force -Filter '.update-old-*'))
        Check 'update: staged files gone' (!(Test-Path (Join-Path $cache "$version\files")))
        Check 'installer over it' ((Install $New $dir "$Out\chain-install-new.log") -eq 0)
        Check 'installer: entry says 9.9.9' ((Get-ItemProperty $key).DisplayVersion -eq $version)
        Check 'installer: app runs (--version)' ((& "$dir\quiet.exe" --version) -match 'quiet')
        $un = (Start-Process -FilePath "$dir\unins000.exe" -Wait -PassThru -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART').ExitCode
        Start-Sleep -Seconds 2
        Check 'uninstall exits 0' ($un -eq 0) $un
        Check 'uninstall: folder gone' (!(Test-Path $dir)) ((Get-ChildItem $dir -Force -Recurse -ErrorAction SilentlyContinue | ForEach-Object Name) -join ',')
        Check 'uninstall: entry gone' (!(Test-Path $key))
        if ($Swap -eq 1) {
            # A staged file the move cannot take: what moved goes back, and the installer updates instead.
            $dir = Join-Path $Out 'app-locked'
            Check 'locked: old installs' ((Install $Old $dir "$Out\locked-install-old.log") -eq 0)
            $r = Update 'locked' $dir 1 -LockStaged
            "locked update: " + ($r | ConvertTo-Json -Compress)
            $log = Get-Content (Join-Path $env:LOCALAPPDATA 'quiet.md\logs\quiet-md.log') -Tail 30 | Out-String
            Check 'locked: the move gave way to the installer' ($log -match 'moving the new files in failed')
            Start-Sleep -Seconds 3
            Check 'locked: entry says 9.9.9 (installer)' ((Get-ItemProperty $key).DisplayVersion -eq $version)
            Check 'locked: new THIRD_PARTY.md in place' ((Get-Content "$dir\THIRD_PARTY.md" -Raw) -match 'update test 9\.9\.9')
            Check 'locked: nothing left aside' (!(Get-ChildItem $dir -Force -Filter '.update-old-*'))
            $un = (Start-Process -FilePath "$dir\unins000.exe" -Wait -PassThru -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART').ExitCode
            Start-Sleep -Seconds 2
            Check 'locked: uninstall leaves nothing' (($un -eq 0) -and !(Test-Path $dir))
        }
        $results | ConvertTo-Json | Set-Content "$Out\chain.json"
    } else {
        $rows = @()
        for ($n = 0; $n -lt $Runs; $n++) {
            $dir = Join-Path $Out "app-$n"
            if ((Install $Old $dir "$Out\install-$n.log") -ne 0) { throw "run ${n}: the old version did not install" }
            $r = Update $n $dir $Swap
            "run ${n}: " + (($r.PSObject.Properties | ForEach-Object { '{0} {1:N0}' -f $_.Name, $_.Value }) -join '  ')
            $rows += $r
            Start-Process -FilePath "$dir\unins000.exe" -Wait -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART'
        }
        'median: ' + (($rows[0].PSObject.Properties.Name | ForEach-Object { $k = $_; '{0} {1:N0}' -f $k, (@($rows | ForEach-Object { $_.$k } | Sort-Object)[[int][Math]::Floor($rows.Count / 2)]) }) -join '  ')
    }
} catch {
    "$($_.Exception.Message) at $($_.InvocationInfo.PositionMessage)"; throw
} finally {
    Stop-Job $server -ErrorAction SilentlyContinue; Remove-Job $server -Force -ErrorAction SilentlyContinue
}
