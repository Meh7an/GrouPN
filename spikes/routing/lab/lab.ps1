# M0.7 loopback lab on Windows, the twin of lab.sh: the router's VPN leg is shoes (SOCKS5 on
# 127.0.0.1:1080, Chrome 158 hello) speaking REALITY + Vision to a local sing-box 1.14.4 server
# whose direct outbound is bound to the physical interface, so it never loops into the spike's
# TUN. Its own throwaway keys, never printed. Runs as the user; nothing here needs elevation.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File lab.ps1 <command> [-Secs N]
param(
    [Parameter(Mandatory)]
    [ValidateSet('keys', 'render', 'up', 'down', 'server-down', 'server-up', 'frame')]
    [string]$Command,
    [int]$Secs = 20
)
$ErrorActionPreference = 'Stop'

function Get-Setting([string]$Name, [string]$Default) {
    $value = [Environment]::GetEnvironmentVariable($Name)
    if ($value) { $value } else { $Default }
}

$Work = Get-Setting 'GROUPN_LAB_DIR' (Join-Path $env:USERPROFILE 'groupn-m0.7')
$Run = Join-Path $Work 'run'
$Keys = Join-Path $Work 'keys\lab.json'
$SingBox = Get-Setting 'SING_BOX' (Join-Path $Work 'sing-box-1.14.4-windows-arm64\sing-box.exe')
$Shoes = Get-Setting 'SHOES' (Join-Path $Work 'shoes-target\release\shoes.exe')
$Blast = Get-Setting 'BLAST' (Join-Path $Work 'target\release\tun-windows.exe')
# lab.sh's 7000 and 7001 are wgframe's ports on a node, so this lab keeps off them.
$ForwardPort = 7100
$FramePort = 7101

function Get-PhysicalInterface {
    $best = Get-NetRoute -AddressFamily IPv4 -DestinationPrefix '0.0.0.0/0' |
        Sort-Object {
            $interface = Get-NetIPInterface -InterfaceIndex $_.ifIndex -AddressFamily IPv4
            $_.RouteMetric + $interface.InterfaceMetric
        } |
        Select-Object -First 1
    $best.InterfaceAlias
}

function Invoke-Checked([string]$Exe, [string[]]$Arguments) {
    & $Exe @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Exe $($Arguments -join ' ') exited with $LASTEXITCODE" }
}

function New-Keys {
    if (Test-Path $Keys) { "keys exist: $Keys"; return }
    New-Item -ItemType Directory -Force (Split-Path $Keys) | Out-Null
    $pair = & $SingBox generate reality-keypair
    $field = {
        param($Label)
        ($pair | Select-String "^${Label}:\s*(\S+)").Matches[0].Groups[1].Value
    }
    $values = @{
        reality_private_key = & $field 'PrivateKey'
        reality_public_key  = & $field 'PublicKey'
        vless_uuid          = (& $SingBox generate uuid).Trim()
        short_id            = (& $SingBox generate rand 8 --hex).Trim()
    }
    $values | ConvertTo-Json | Set-Content -Encoding ascii $Keys
    "keys written to $Keys (not printed)"
}

function Render {
    $values = Get-Content $Keys -Raw | ConvertFrom-Json
    $interface = Get-PhysicalInterface
    New-Item -ItemType Directory -Force $Run | Out-Null
    foreach ($name in 'server', 'shoes') {
        $text = (Get-Content (Join-Path $PSScriptRoot "$name.json") -Raw).
            Replace('@REALITY_PRIVATE_KEY@', $values.reality_private_key).
            Replace('@REALITY_PUBLIC_KEY@', $values.reality_public_key).
            Replace('@VLESS_UUID@', $values.vless_uuid).
            Replace('@SHORT_ID@', $values.short_id).
            Replace('@IFACE@', $interface).
            Replace('127.0.0.1:7000', "127.0.0.1:$ForwardPort").
            Replace('127.0.0.1:7001', "127.0.0.1:$FramePort")
        [IO.File]::WriteAllText((Join-Path $Run "$name.json"), $text)
    }
    Invoke-Checked $SingBox @('check', '-c', (Join-Path $Run 'server.json'))
    Invoke-Checked $Shoes @('check', (Join-Path $Run 'shoes.json')) | Out-Null
    "rendered and checked for ${interface}: $Run"
}

# Started through WMI, so the process lives outside the caller's process tree: prlctl exec
# waits for every process it started, Start-Process children included.
function Start-Detached([string]$Name, [string]$Exe, [string[]]$Arguments) {
    $log = Join-Path $Run "$Name.log"
    $line = "cmd.exe /c `"`"$Exe`" $($Arguments -join ' ') >> `"$log`" 2>&1`""
    $result = Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{
        CommandLine      = $line
        CurrentDirectory = $Run
    }
    if ($result.ReturnValue -ne 0) { throw "starting $Name failed with $($result.ReturnValue)" }
    Set-Content (Join-Path $Run "$Name.pid") $result.ProcessId
}

function Stop-Detached([string]$Name) {
    $pidFile = Join-Path $Run "$Name.pid"
    if (Test-Path $pidFile) {
        & taskkill.exe /PID (Get-Content $pidFile) /T /F 2>&1 | Out-Null
        Remove-Item $pidFile
    }
}

function Wait-Port([int]$Port) {
    for ($tries = 0; $tries -lt 100; $tries++) {
        $listening = Get-NetTCPConnection -State Listen -LocalPort $Port -ErrorAction Ignore
        if ($listening) { return }
        Start-Sleep -Milliseconds 100
    }
    throw "port $Port did not open"
}

function Start-Server {
    Start-Detached 'server' $SingBox @('run', '-c', (Join-Path $Run 'server.json'))
    Wait-Port 8443
}

function Get-UnixTime { [DateTimeOffset]::UtcNow.ToUnixTimeSeconds() }

switch ($Command) {
    'keys' { New-Keys }
    'render' { Render }
    'up' {
        Start-Server
        Start-Detached 'shoes' $Shoes @((Join-Path $Run 'shoes.json'))
        Wait-Port 1080
        "lab up: server 127.0.0.1:8443, SOCKS5 127.0.0.1:1080, forward 127.0.0.1:$ForwardPort"
    }
    'down' {
        Stop-Detached 'shoes'
        Stop-Detached 'server'
        Stop-Detached 'blast'
        'lab down'
    }
    'server-down' {
        Stop-Detached 'server'
        "server down at $(Get-UnixTime)"
    }
    'server-up' {
        Start-Server
        "server up at $(Get-UnixTime)"
    }
    'frame' {
        Start-Detached 'blast' $Blast @('blast-server', '--listen', "127.0.0.1:$FramePort")
        Wait-Port $FramePort
        Invoke-Checked $Blast @('blast', '--connect', "127.0.0.1:$ForwardPort", '--secs', "$Secs")
        Stop-Detached 'blast'
    }
}
