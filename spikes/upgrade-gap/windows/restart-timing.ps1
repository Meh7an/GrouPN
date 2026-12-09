# M0.1: restart the GrouPN service <count> times and read, from the agent's own log, how long
# each start took to reach "connecting again" and then the hub. Run as SYSTEM.
#   restart-timing.ps1 <count>
param([Parameter(Position = 0)][int]$Count = 6)
$ErrorActionPreference = 'Stop'
$Log = 'C:\ProgramData\GrouPN\logs\agent.log'

function Time-Of([string]$Line) {
    [DateTime]::Parse(($Line -split '\s+')[0]).ToUniversalTime()
}

for ($run = 1; $run -le $Count; $run++) {
    $mark = (Get-Content $Log).Count
    Restart-Service GrouPNAgent
    Start-Sleep -Seconds 15
    $lines = Get-Content $Log | Select-Object -Skip $mark
    $listening = $lines | Where-Object { $_ -match 'listening on' } | Select-Object -First 1
    $resume = $lines | Where-Object { $_ -match 'connecting again' } | Select-Object -First 1
    $upstream = $lines | Where-Object { $_ -match 'wgframe::client: connected' } | Select-Object -First 1
    if ($listening -and $resume -and $upstream) {
        $toResume = ((Time-Of $resume) - (Time-Of $listening)).TotalMilliseconds
        $toHub = ((Time-Of $upstream) - (Time-Of $resume)).TotalMilliseconds
        "run {0}: listening to resume {1:N0} ms, resume to hub {2:N0} ms" -f $run, $toResume, $toHub
    } else {
        "run ${run}: incomplete log"
    }
}
