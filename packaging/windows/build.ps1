<#
.SYNOPSIS
Builds the GrouPN MSI for one architecture.

.DESCRIPTION
Builds groupn-agent.exe and groupn.exe (static CRT), publishes the self-contained app, checks
the WireGuardNT and wintun DLLs against their pinned SHA-256s, and builds the MSI with WiX.
It downloads nothing but the NuGet packages dotnet restores.

.PARAMETER Arch
x64 or arm64. The DLLs install drivers, so the MSI must match the machine's architecture.

.PARAMETER DllFolder
A folder holding wireguard-nt-1.1.zip and wintun-0.14.1.zip unpacked as they come, so that
wireguard-nt\bin\<arch>\wireguard.dll and wintun\bin\<arch>\wintun.dll are inside it.

.PARAMETER OutDir
Where the stage folder and the MSI go. Defaults to packaging\windows\out.
#>
param(
    [Parameter(Mandatory = $true)]
    [ValidateSet('x64', 'arm64')]
    [string] $Arch,

    [Parameter(Mandatory = $true)]
    [string] $DllFolder,

    [string] $OutDir = (Join-Path $PSScriptRoot 'out')
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$Root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path

# From the official zips: wireguard-nt-1.1.zip (SHA-256 dceb30a9...9038dace) and
# wintun-0.14.1.zip (SHA-256 07c25618...2f24ef51, as published on wintun.net).
$Targets = @{
    x64   = @{
        Triple    = 'x86_64-pc-windows-msvc'
        Platform  = 'x64'
        ZipArch   = 'amd64'
        WireGuard = 'b1b85e072c45d81358be29d94c599dc76652f912be8c0f0a41e2d5d89a6461d3'
        Wintun    = 'e5da8447dc2c320edc0fc52fa01885c103de8c118481f683643cacc3220dafce'
    }
    arm64 = @{
        Triple    = 'aarch64-pc-windows-msvc'
        Platform  = 'ARM64'
        ZipArch   = 'arm64'
        WireGuard = '75bcdc025d6c00e8315af5d62b869d760ca6a253fc82d70f146e789f059a3e0c'
        Wintun    = 'f7ba89005544be9d85231a9e0d5f23b2d15b3311667e2dad0debd344918a3f80'
    }
}

function Invoke-Native {
    param([string] $Program, [string[]] $Arguments)
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) {
        throw "$Program failed with exit code $LASTEXITCODE"
    }
}

function Get-AgentVersion {
    $section = ''
    foreach ($line in Get-Content (Join-Path $Root 'agent\Cargo.toml')) {
        if ($line -match '^\s*\[(.+)\]\s*$') {
            $section = $Matches[1]
        } elseif ($section -eq 'package' -and $line -match '^\s*version\s*=\s*"([^"]+)"') {
            return $Matches[1]
        }
    }
    throw 'agent\Cargo.toml has no [package] version'
}

function Find-Dotnet {
    $onPath = Get-Command dotnet -ErrorAction SilentlyContinue
    if ($onPath) {
        return $onPath.Source
    }
    $perUser = Join-Path $env:LOCALAPPDATA 'Microsoft\dotnet\dotnet.exe'
    if (Test-Path $perUser) {
        return $perUser
    }
    throw 'no dotnet: install the .NET SDK that apps\windows\global.json names'
}

# aws-lc-sys needs clang-cl for ARM64; Visual Studio ships it without putting it on PATH.
function Add-ClangToPath {
    if (Get-Command clang-cl -ErrorAction SilentlyContinue) {
        return
    }
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    if (-not (Test-Path $vswhere)) {
        throw 'no clang-cl on PATH and no Visual Studio installer to find one'
    }
    $vs = & $vswhere -latest -products * -property installationPath
    $hostArch = if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') { 'ARM64' } else { 'x64' }
    $llvm = Join-Path $vs "VC\Tools\Llvm\$hostArch\bin"
    if (-not (Test-Path (Join-Path $llvm 'clang-cl.exe'))) {
        throw "no clang-cl in ${llvm}: add the C++ Clang tools to Visual Studio"
    }
    $env:PATH = "$llvm;$env:PATH"
}

function Copy-PinnedDll {
    param([string] $Source, [string] $Expected, [string] $Stage)
    if (-not (Test-Path $Source)) {
        throw "missing $Source"
    }
    $actual = (Get-FileHash -Algorithm SHA256 $Source).Hash.ToLowerInvariant()
    if ($actual -ne $Expected) {
        throw "$Source has SHA-256 $actual, expected $Expected"
    }
    Copy-Item $Source $Stage
}

$target = $Targets[$Arch]
$version = Get-AgentVersion
$dotnet = Find-Dotnet
$stage = Join-Path $OutDir "stage-$Arch"
$name = "GrouPN-$version-$Arch"

if (Test-Path $stage) {
    Remove-Item -Recurse -Force $stage
}
New-Item -ItemType Directory -Force $stage | Out-Null

Copy-PinnedDll (Join-Path $DllFolder "wireguard-nt\bin\$($target.ZipArch)\wireguard.dll") `
    $target.WireGuard $stage
Copy-PinnedDll (Join-Path $DllFolder "wintun\bin\$($target.ZipArch)\wintun.dll") `
    $target.Wintun $stage

# rustup takes the toolchain from rust-toolchain.toml in the current folder.
Push-Location $Root
try {
    $installed = & rustup target list --installed
    if ($installed -notcontains $target.Triple) {
        throw "the Rust target $($target.Triple) is missing: rustup target add $($target.Triple)"
    }
    Add-ClangToPath
    Invoke-Native cargo @(
        'build', '--release', '--locked', '--target', $target.Triple, '-p', 'agent', '-p', 'groupn'
    )
} finally {
    Pop-Location
}
$cargoOut = Join-Path $Root "target\$($target.Triple)\release"
Copy-Item (Join-Path $cargoOut 'groupn-agent.exe'), (Join-Path $cargoOut 'groupn.exe') $stage

Invoke-Native $dotnet @(
    'publish', (Join-Path $Root 'apps\windows\App\GrouPN.csproj'),
    '-c', 'Release', '-r', "win-$Arch", "-p:Platform=$($target.Platform)",
    '-o', (Join-Path $stage 'app')
)
Copy-Item (Join-Path $Root 'apps\windows\App\Assets\AppIcon.ico') $stage

Invoke-Native $dotnet @(
    'build', (Join-Path $PSScriptRoot 'GrouPN.wixproj'),
    '-c', 'Release', "-p:Platform=$($target.Platform)",
    "-p:ProductVersion=$version", "-p:StageDir=$stage", "-p:OutputName=$name",
    '-o', $OutDir
)

$msi = Join-Path $OutDir "$name.msi"
$hash = (Get-FileHash -Algorithm SHA256 $msi).Hash.ToLowerInvariant()
Write-Output "$msi"
Write-Output "SHA-256 $hash"
