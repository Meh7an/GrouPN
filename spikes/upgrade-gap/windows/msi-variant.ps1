# M0.1: a never-published copy of a GrouPN MSI with a new product code and version, and
# optionally the old product removed after the new one is installed, or a deferred action that
# fails after the service starts (to watch the rollback). Edits the copy's tables through
# Windows Installer's own COM API; the input MSI is untouched.
#   msi-variant.ps1 <in.msi> <out.msi> <version> [late-removal] [fail]
param(
    [Parameter(Position = 0, Mandatory)][string]$In,
    [Parameter(Position = 1, Mandatory)][string]$Out,
    [Parameter(Position = 2, Mandatory)][string]$Version,
    [Parameter(Position = 3, ValueFromRemainingArguments)][string[]]$Options
)
$ErrorActionPreference = 'Stop'
$ModeTransact = 1
$SummaryRevision = 9

Copy-Item $In $Out -Force
Set-ItemProperty $Out -Name IsReadOnly -Value $false
$installer = New-Object -ComObject WindowsInstaller.Installer

function Invoke-Sql($Database, [string]$Query) {
    $view = $Database.OpenView($Query)
    [void]$view.Execute()
    [void]$view.Close()
}

function Get-Sequence($Database, [string]$Action) {
    $view = $Database.OpenView("SELECT ``Sequence`` FROM ``InstallExecuteSequence`` WHERE ``Action`` = '$Action'")
    [void]$view.Execute()
    $record = $view.Fetch()
    [void]$view.Close()
    if ($null -ne $record) { [int]$record.IntegerData(1) } else { $null }
}

$database = $installer.OpenDatabase($Out, $ModeTransact)
$product = '{' + [Guid]::NewGuid().ToString().ToUpper() + '}'
Invoke-Sql $database "UPDATE ``Property`` SET ``Value`` = '$product' WHERE ``Property`` = 'ProductCode'"
Invoke-Sql $database "UPDATE ``Property`` SET ``Value`` = '$Version' WHERE ``Property`` = 'ProductVersion'"

$start = Get-Sequence $database 'StartServices'
$finalize = Get-Sequence $database 'InstallFinalize'
"sequence: InstallValidate $(Get-Sequence $database 'InstallValidate'), StartServices $start, InstallFinalize $finalize, RemoveExistingProducts $(Get-Sequence $database 'RemoveExistingProducts')"

if ($Options -contains 'late-removal') {
    # What WiX's Schedule="afterInstallExecute" emits: run the script so far, then remove.
    if ($null -eq (Get-Sequence $database 'InstallExecute')) {
        Invoke-Sql $database "INSERT INTO ``InstallExecuteSequence`` (``Action``, ``Sequence``) VALUES ('InstallExecute', $($finalize - 2))"
    }
    $execute = Get-Sequence $database 'InstallExecute'
    Invoke-Sql $database "UPDATE ``InstallExecuteSequence`` SET ``Sequence`` = $($execute + 1) WHERE ``Action`` = 'RemoveExistingProducts'"
    "InstallExecute at $execute, RemoveExistingProducts moved to $($execute + 1)"
}
if ($Options -contains 'fail') {
    # Type 3122 = 50 (an exe named by a property) + 1024 (deferred) + 2048 (no impersonation).
    Invoke-Sql $database "INSERT INTO ``Property`` (``Property``, ``Value``) VALUES ('M01Cmd', 'C:\Windows\System32\cmd.exe')"
    Invoke-Sql $database "INSERT INTO ``CustomAction`` (``Action``, ``Type``, ``Source``, ``Target``) VALUES ('M01Fail', 3122, 'M01Cmd', '/c exit 1')"
    Invoke-Sql $database "INSERT INTO ``InstallExecuteSequence`` (``Action``, ``Condition``, ``Sequence``) VALUES ('M01Fail', 'NOT REMOVE', $($start + 1))"
    "M01Fail (cmd /c exit 1, deferred) at $($start + 1), right after StartServices"
}
$summary = $database.SummaryInformation(1)
$summary.Property($SummaryRevision) = '{' + [Guid]::NewGuid().ToString().ToUpper() + '}'
$summary.Persist()
$database.Commit()
[System.Runtime.InteropServices.Marshal]::ReleaseComObject($database) | Out-Null
"made ${Out}: version $Version, product $product"
