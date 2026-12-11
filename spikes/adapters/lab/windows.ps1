# M0.4 helper for the "Windows 11" VM, run through prlctl exec from royalmac's share
# (\\Mac\Home\Projects\GrouPN\spikes\adapters\lab\windows.ps1). Every line starts with a UTC stamp.
#   windows.ps1 copy                 the repo from the share into C:\m04\src (no target, no .git)
#   windows.ps1 build                the spike and the probe, into C:\m04\bin with the DLLs and
#                                    the lab bundle (signed-in user)
#   windows.ps1 firewall-add|firewall-remove   inbound TCP/UDP 7070 for the probe (SYSTEM)
#   windows.ps1 start-probe          the probe's echo server on 0.0.0.0:7070
#   windows.ps1 start <name> <routes> <nudge> <probe-secs> <seconds>   `adapter-spike run` (SYSTEM)
#   windows.ps1 control <text>       the control file; `\n` separates lines
#   windows.ps1 stop                 asks the spike to stop
#   windows.ps1 look <label>         the route to 10.66.0.1 and whether TCP 7070 and 22 answer
#   windows.ps1 watch <name> <secs>  the probe's watch of 10.66.0.1:7070, in the background
param(
    [Parameter(Position = 0)][string]$Action,
    [Parameter(Position = 1)][string]$Arg1,
    [Parameter(Position = 2)][string]$Arg2,
    [Parameter(Position = 3)][string]$Arg3,
    [Parameter(Position = 4)][string]$Arg4,
    [Parameter(Position = 5)][string]$Arg5
)
$ErrorActionPreference = 'Stop'
$Share = '\\Mac\Home'
$Root = 'C:\m04'
$Bin = "$Root\bin"
$Rule = 'GrouPN M0.4 probe'
$Service = '10.66.0.1'

function Stamp([string]$Text) {
    "{0} {1}" -f [DateTime]::UtcNow.ToString('yyyy-MM-ddTHH:mm:ss.fffZ'), $Text
}

function Detach([string]$CommandLine) {
    $result = Invoke-CimMethod Win32_Process -MethodName Create `
        -Arguments @{ CommandLine = $CommandLine; CurrentDirectory = $Bin }
    $result.ProcessId
}

function Answers([int]$Port) {
    $client = New-Object System.Net.Sockets.TcpClient
    try {
        $connect = $client.ConnectAsync($Service, $Port)
        if ($connect.Wait(3000) -and $client.Connected) { 'open' } else { 'closed' }
    } catch { 'closed' } finally { $client.Dispose() }
}

switch ($Action) {
    'copy' {
        robocopy "$Share\Projects\GrouPN" "$Root\src" /MIR /XD target .git .claude node_modules `
            /NFL /NDL /NJH /NJS /NP | Out-Null
        if ($LASTEXITCODE -ge 8) { throw "robocopy failed: $LASTEXITCODE" }
        Stamp "copied, robocopy $LASTEXITCODE"
    }
    'build' {
        Set-Location "$Root\src"
        # Through cmd, so cargo's progress on stderr is not a PowerShell error.
        cmd /c 'cargo build -p adapter-spike -p upgrade-probe -p adapter-keep 2>&1' |
            Select-String -Pattern '^(error|warning)|Finished' | ForEach-Object { $_.Line }
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed: $LASTEXITCODE" }
        New-Item -ItemType Directory -Force $Bin | Out-Null
        # Forced: the bundle comes from the share read-only. A running probe keeps its binary.
        Copy-Item -Force "$Root\src\target\debug\adapter-spike.exe", `
            "$Root\src\target\debug\adapter-keep.exe" $Bin
        if (-not (Get-Process upgrade-probe -ErrorAction SilentlyContinue)) {
            Copy-Item -Force "$Root\src\target\debug\upgrade-probe.exe" $Bin
        }
        Copy-Item -Force 'C:\Program Files\GrouPN\wireguard.dll', `
            'C:\Program Files\GrouPN\wintun.dll' $Bin
        Copy-Item -Force "$Share\Files\groupn-m0.1\run\lab-win.groupn" $Bin
        Stamp 'built into C:\m04\bin'
    }
    'firewall-add' {
        foreach ($protocol in 'TCP', 'UDP') {
            New-NetFirewallRule -DisplayName $Rule -Direction Inbound -Action Allow `
                -Protocol $protocol -LocalPort 7070 | Out-Null
        }
        Stamp 'firewall rules added'
    }
    'firewall-remove' {
        Remove-NetFirewallRule -DisplayName $Rule -ErrorAction SilentlyContinue
        Stamp 'firewall rules removed'
    }
    'tailscale-on' {
        # A Wintun adapter named as Tailscale's, held by adapter-keep (M0.1), with a shared-space
        # address and a default route at metric 0, as an exit node has (SYSTEM).
        $id = Detach ("`"$Bin\adapter-keep.exe`" wintun `"$Bin\wintun.dll`" create Tailscale " +
            "--hold-secs $Arg1")
        Start-Sleep -Seconds 3
        New-NetIPAddress -InterfaceAlias Tailscale -IPAddress 100.100.1.1 -PrefixLength 32 `
            -PolicyStore ActiveStore | Out-Null
        New-NetRoute -DestinationPrefix 0.0.0.0/0 -InterfaceAlias Tailscale -RouteMetric 0 `
            -PolicyStore ActiveStore | Out-Null
        $adapter = Get-NetAdapter Tailscale
        Stamp "Tailscale stand-in, pid $id, $($adapter.Status), $($adapter.InterfaceDescription)"
    }
    'start-probe' {
        $id = Detach "`"$Bin\upgrade-probe.exe`" serve 0.0.0.0:7070"
        Stamp "probe started, pid $id"
    }
    'start' {
        Remove-Item "$Bin\stop" -ErrorAction SilentlyContinue
        $run = "`"$Bin\adapter-spike.exe`" run --bundle lab-win.groupn --control control " +
            "--routes $Arg2 --nudge $Arg3 --probe-secs $Arg4 --seconds $Arg5 --stop-file stop"
        $id = Detach "cmd /c $run > $Arg1.log 2>&1"
        Stamp "spike started, pid $id"
    }
    'control' {
        [IO.File]::WriteAllText("$Bin\control", ($Arg1 -replace '\\n', "`n"))
        Stamp "control: $Arg1"
    }
    'stop' {
        New-Item -ItemType File -Force "$Bin\stop" | Out-Null
        Stamp 'stop asked'
    }
    'look' {
        $route = Find-NetRoute -RemoteIPAddress $Service -ErrorAction SilentlyContinue |
            Where-Object { $_.DestinationPrefix } | Select-Object -First 1
        Stamp "-- $Arg1"
        Stamp ("route {0} via ifIndex {1} ({2})" -f $route.DestinationPrefix, $route.ifIndex,
            (Get-NetAdapter -InterfaceIndex $route.ifIndex -ErrorAction SilentlyContinue).Name)
        Stamp "tcp 7070: $(Answers 7070)"
        Stamp "tcp 22: $(Answers 22)"
    }
    'watch' {
        $id = Detach ("cmd /c `"$Bin\upgrade-probe.exe`" watch ${Service}:7070 --interval-ms 50 " +
            "--secs $Arg2 > $Arg1.probe 2>&1")
        Stamp "watch started, pid $id"
    }
    default { throw "unknown action $Action" }
}
