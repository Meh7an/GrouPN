# M0.1 helper for the "Windows 11" VM, run as SYSTEM through prlctl exec (except start-probe,
# which runs as the signed-in user). Every line it prints starts with a UTC stamp.
#   m01.ps1 firewall-add | firewall-remove   inbound allow for the probe (TCP/UDP 7070) and ping
#   m01.ps1 start-probe | stop-probe         the echo server the observer watches over the overlay
#   m01.ps1 msi <path> <log>                 install or upgrade, timed, then wait for Connected
#   m01.ps1 uninstall <path> <log>           remove (no purge: agent.json stays)
#   m01.ps1 state                            product, service, adapters, connection
#   m01.ps1 events <since-utc>               service and installer events after a time
#   m01.ps1 restart | stop-start <seconds>   the service restarted, or stopped for a while
param(
    [Parameter(Position = 0)][string]$Action,
    [Parameter(Position = 1)][string]$Arg1,
    [Parameter(Position = 2)][string]$Arg2
)
$ErrorActionPreference = 'Stop'
$Root = 'C:\Users\mehran\groupn-m0.1'
$Probe = "$Root\upgrade-probe.exe"
$Rule = 'GrouPN M0.1 probe'
$Cli = 'C:\Program Files\GrouPN\groupn.exe'

function Stamp([string]$Text) {
    "{0} {1}" -f [DateTime]::UtcNow.ToString('yyyy-MM-ddTHH:mm:ss.fffZ'), $Text
}

function Connection {
    if (-not (Test-Path $Cli)) { return 'no-cli' }
    $line = & $Cli status 2>&1 | Select-String '^connection' | Select-Object -First 1
    if ($line) { ($line.ToString() -split '\s+', 2)[1] } else { 'no-answer' }
}

function Wait-Connected([int]$Seconds) {
    $deadline = [DateTime]::UtcNow.AddSeconds($Seconds)
    while ([DateTime]::UtcNow -lt $deadline) {
        $state = Connection
        if ($state -like 'connected*') { Stamp "connected ($state)"; return }
        # Each poll is a new CLI process and pipe caller; faster polling crowds the agent's log.
        Start-Sleep -Seconds 1
    }
    Stamp "not connected after ${Seconds}s: $(Connection)"
}

function Wait-Service([string]$Wanted, [int]$Seconds) {
    $deadline = [DateTime]::UtcNow.AddSeconds($Seconds)
    while ([DateTime]::UtcNow -lt $deadline) {
        $service = Get-Service GrouPNAgent -ErrorAction SilentlyContinue
        if ($service -and $service.Status -eq $Wanted) { Stamp "service $Wanted"; return }
        Start-Sleep -Milliseconds 50
    }
    Stamp "service not $Wanted after ${Seconds}s"
}

function Run-Msi([string[]]$Arguments) {
    Stamp "msiexec $($Arguments -join ' ')"
    $process = Start-Process msiexec.exe -ArgumentList $Arguments -Wait -PassThru
    Stamp "msiexec exit $($process.ExitCode)"
}

switch ($Action) {
    'firewall-add' {
        New-NetFirewallRule -DisplayName $Rule -Direction Inbound -Action Allow -Protocol TCP `
            -LocalPort 7070 | Out-Null
        New-NetFirewallRule -DisplayName $Rule -Direction Inbound -Action Allow -Protocol UDP `
            -LocalPort 7070 | Out-Null
        New-NetFirewallRule -DisplayName $Rule -Direction Inbound -Action Allow `
            -Protocol ICMPv4 -IcmpType 8 | Out-Null
        Stamp 'firewall rules added'
    }
    'firewall-remove' {
        Remove-NetFirewallRule -DisplayName $Rule -ErrorAction SilentlyContinue
        Stamp 'firewall rules removed'
    }
    'start-probe' {
        $command = "`"$Probe`" serve 0.0.0.0:7070"
        $result = Invoke-CimMethod Win32_Process -MethodName Create `
            -Arguments @{ CommandLine = $command; CurrentDirectory = $Root }
        Set-Content "$Root\probe.pid" $result.ProcessId
        Stamp "probe started, pid $($result.ProcessId)"
    }
    'stop-probe' {
        $id = Get-Content "$Root\probe.pid" -ErrorAction SilentlyContinue
        $process = if ($id) { Get-Process -Id $id -ErrorAction SilentlyContinue }
        if ($process -and $process.Path -eq $Probe) { Stop-Process -Id $id; Stamp "probe $id stopped" }
        else { Stamp 'no probe of ours running' }
        Remove-Item "$Root\probe.pid" -ErrorAction SilentlyContinue
    }
    'msi' {
        Stamp "before: $(Connection)"
        Run-Msi @('/i', "`"$Arg1`"", '/qn', '/norestart', '/l*v', "`"$Arg2`"")
        Wait-Service 'Running' 30
        Wait-Connected 60
    }
    'uninstall' {
        Run-Msi @('/x', "`"$Arg1`"", '/qn', '/norestart', '/l*v', "`"$Arg2`"")
    }
    'restart' {
        Stamp 'restart'
        Restart-Service GrouPNAgent
        Wait-Service 'Running' 30
        Wait-Connected 60
    }
    'stop-start' {
        Stamp 'stop'
        Stop-Service GrouPNAgent
        Wait-Service 'Stopped' 60
        Start-Sleep -Seconds ([int]$Arg1)
        Stamp 'start'
        Start-Service GrouPNAgent
        Wait-Service 'Running' 30
        Wait-Connected 60
    }
    'state' {
        Get-CimInstance Win32_Product -Filter "Name = 'GrouPN'" |
            ForEach-Object { Stamp "product $($_.Version) $($_.IdentifyingNumber)" }
        Get-Service GrouPNAgent -ErrorAction SilentlyContinue |
            ForEach-Object { Stamp "service $($_.Status) $($_.StartType)" }
        Get-NetAdapter -IncludeHidden -ErrorAction SilentlyContinue |
            Where-Object { $_.Name -like 'GrouPN*' } |
            ForEach-Object { Stamp "adapter '$($_.Name)' $($_.Status) ifIndex=$($_.ifIndex)" }
        Stamp "connection: $(Connection)"
    }
    'events' {
        $since = [DateTime]::Parse($Arg1).ToUniversalTime().ToLocalTime()
        Get-WinEvent -FilterHashtable @{ LogName = 'System'; StartTime = $since; Id = 7036, 7040, 7045 } `
            -ErrorAction SilentlyContinue |
            Where-Object { $_.Message -like '*GrouPN*' } |
            ForEach-Object { "{0} system {1}: {2}" -f $_.TimeCreated.ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ss.fffZ'), $_.Id, $_.Message }
        Get-WinEvent -FilterHashtable @{ LogName = 'Application'; StartTime = $since; ProviderName = 'MsiInstaller' } `
            -ErrorAction SilentlyContinue |
            ForEach-Object { "{0} msi {1}: {2}" -f $_.TimeCreated.ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ss.fffZ'), $_.Id, ($_.Message -split "`n")[0] }
    }
    'rdp-open-blank' {
        # Mehran's yes (2026-12-09): RDP for the VM's password-less account, from the lab hub
        # only, until the cleanup revert. rdp-close puts the defaults back.
        Set-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\Lsa' -Name LimitBlankPasswordUse -Value 0
        Set-ItemProperty 'HKLM:\System\CurrentControlSet\Control\Terminal Server\WinStations\RDP-Tcp' -Name UserAuthentication -Value 0
        Set-ItemProperty 'HKLM:\System\CurrentControlSet\Control\Terminal Server' -Name fDenyTSConnections -Value 0
        Get-NetFirewallRule -DisplayGroup 'Remote Desktop' | Set-NetFirewallRule -RemoteAddress 10.66.0.1 -Enabled True
        Stamp 'rdp open: blank password allowed, NLA off, firewall from 10.66.0.1 only'
    }
    'rdp-close' {
        Set-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\Lsa' -Name LimitBlankPasswordUse -Value 1
        Set-ItemProperty 'HKLM:\System\CurrentControlSet\Control\Terminal Server\WinStations\RDP-Tcp' -Name UserAuthentication -Value 1
        Set-ItemProperty 'HKLM:\System\CurrentControlSet\Control\Terminal Server' -Name fDenyTSConnections -Value 1
        Get-NetFirewallRule -DisplayGroup 'Remote Desktop' | Set-NetFirewallRule -RemoteAddress Any -Enabled False
        Stamp 'rdp closed: defaults back'
    }
    'rdp-events' {
        $since = [DateTime]::Parse($Arg1).ToUniversalTime().ToLocalTime()
        Get-WinEvent -FilterHashtable @{
            LogName = 'Microsoft-Windows-TerminalServices-LocalSessionManager/Operational'
            StartTime = $since; Id = 21, 23, 24, 25, 39, 40
        } -ErrorAction SilentlyContinue |
            Sort-Object TimeCreated |
            ForEach-Object { "{0} rdp {1}: {2}" -f $_.TimeCreated.ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ss.fffZ'), $_.Id, (($_.Message -split "`n")[0]).Trim() }
    }
    default { Get-Content $PSCommandPath -TotalCount 9 | Select-Object -Skip 1 }
}
