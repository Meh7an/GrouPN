# M0.1 adapter lifetime checks in the "Windows 11" VM, run as SYSTEM. Test adapters only
# ("M01 Keep ..."), never GrouPN's own; every case removes what it made.
#   adapters.ps1 <wintun|wireguard>
param([Parameter(Position = 0)][string]$Kind)
$ErrorActionPreference = 'Stop'
$Root = 'C:\Users\mehran\groupn-m0.1'
$Tool = "$Root\adapter-keep.exe"
$Dll = if ($Kind -eq 'wintun') { 'C:\Program Files\GrouPN\wintun.dll' } else { 'C:\Program Files\GrouPN\wireguard.dll' }
$Name = "M01 Keep $Kind"

function Stamp([string]$Text) {
    "{0} {1}" -f [DateTime]::UtcNow.ToString('yyyy-MM-ddTHH:mm:ss.fffZ'), $Text
}

function Present {
    $adapter = Get-NetAdapter -Name $Name -IncludeHidden -ErrorAction SilentlyContinue
    if ($adapter) { "present ($($adapter.Status))" } else { 'absent' }
}

function Tool([string[]]$Arguments) {
    & $Tool $Kind $Dll @Arguments 2>&1 | ForEach-Object { Stamp "  tool: $_" }
}

function Clean {
    if ((Present) -ne 'absent') { Tool @('open', $Name, '--close') | Out-Null }
    if ((Present) -ne 'absent') {
        # An opened handle does not remove the adapter; reaching here means it outlived its maker.
        Stamp "  still present after an open+close: $(Present)"
    }
}

Stamp "case 1: create, close, exit"
Tool @('create', $Name, '--close')
Stamp "  after: $(Present)"
Clean

Stamp "case 2: create, exit without closing"
Tool @('create', $Name)
Start-Sleep -Milliseconds 500
Stamp "  after: $(Present)"
Clean

Stamp "case 3: create (held 6 s), an open from a second process (held 12 s), the creator exits"
$creator = Start-Process $Tool -ArgumentList @($Kind, "`"$Dll`"", 'create', "`"$Name`"", '--hold-secs', '6') -PassThru -NoNewWindow
Start-Sleep -Seconds 2
$opener = Start-Process $Tool -ArgumentList @($Kind, "`"$Dll`"", 'open', "`"$Name`"", '--hold-secs', '12', '--close') -PassThru -NoNewWindow
$creator.WaitForExit()
Start-Sleep -Milliseconds 500
Stamp "  creator exited: $(Present)"
$opener.WaitForExit()
Start-Sleep -Milliseconds 500
Stamp "  opener closed and exited: $(Present)"
Clean

Stamp "case 4: create with an address, then the creator exits: does the address go?"
$creator = Start-Process $Tool -ArgumentList @($Kind, "`"$Dll`"", 'create', "`"$Name`"", '--hold-secs', '8') -PassThru -NoNewWindow
Start-Sleep -Seconds 3
New-NetIPAddress -InterfaceAlias $Name -IPAddress 198.18.77.1 -PrefixLength 24 -ErrorAction SilentlyContinue | Out-Null
Stamp "  address set: $((Get-NetIPAddress -InterfaceAlias $Name -AddressFamily IPv4 -ErrorAction SilentlyContinue).IPAddress)"
$creator.WaitForExit()
Start-Sleep -Milliseconds 500
Stamp "  creator exited: $(Present)"
Clean
