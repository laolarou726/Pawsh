<#
.SYNOPSIS
    Package a compiled Windows Pawsh binary into a portable ZIP archive and an Inno Setup EXE installer.
.EXAMPLE
    .\scripts\package-windows.ps1 -Target x86_64-pc-windows-msvc -Arch x86_64 -Version 0.1.0 -OutDir dist
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [ValidateSet('x86_64-pc-windows-msvc', 'aarch64-pc-windows-msvc')]
    [string]$Target,

    [Parameter(Mandatory = $true)]
    [ValidateSet('x86_64', 'arm64')]
    [string]$Arch,

    [Parameter(Mandatory = $true)]
    [string]$Version,

    [string]$OutDir = 'dist'
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$BinPath = Join-Path $RepoRoot "target\$Target\release\pawsh.exe"

if (-not (Test-Path -LiteralPath $BinPath -PathType Leaf)) {
    throw "Release binary not found at: $BinPath"
}

# Verify PE COFF Machine header matches target architecture
$Bytes = [System.IO.File]::ReadAllBytes($BinPath)
if ($Bytes.Length -lt 0x40 -or $Bytes[0] -ne 0x4D -or $Bytes[1] -ne 0x5A) {
    throw "Invalid PE executable (missing MZ header): $BinPath"
}
$PeOffset = [System.BitConverter]::ToInt32($Bytes, 0x3C)
if ($PeOffset + 6 -gt $Bytes.Length) {
    throw "Corrupt PE header offset in: $BinPath"
}
if ($Bytes[$PeOffset] -ne 0x50 -or $Bytes[$PeOffset + 1] -ne 0x45 -or $Bytes[$PeOffset + 2] -ne 0 -or $Bytes[$PeOffset + 3] -ne 0) {
    throw "Invalid PE signature in: $BinPath"
}
$Machine = [System.BitConverter]::ToUInt16($Bytes, $PeOffset + 4)
$ExpectedMachine = if ($Arch -eq 'arm64') { [uint16]0xAA64 } else { [uint16]0x8664 }
if ($Machine -ne $ExpectedMachine) {
    throw ("PE architecture mismatch for {0}: expected 0x{1:X4} ({2}), got 0x{3:X4}" -f $BinPath, $ExpectedMachine, $Arch, $Machine)
}
Write-Host ("Verified PE machine header: 0x{0:X4} ({1})" -f $Machine, $Arch)

# Verify PE32+ Optional Header magic and Windows GUI subsystem (no console window on launch)
if ($PeOffset + 94 -gt $Bytes.Length) {
    throw "Corrupt PE optional header in: $BinPath"
}
$OptMagic = [System.BitConverter]::ToUInt16($Bytes, $PeOffset + 24)
if ($OptMagic -ne [uint16]0x020B) {
    throw ("Unexpected PE optional header magic for {0}: expected 0x020B (PE32+), got 0x{1:X4}" -f $BinPath, $OptMagic)
}
$Subsystem = [System.BitConverter]::ToUInt16($Bytes, $PeOffset + 24 + 68)
if ($Subsystem -ne [uint16]2) {
    throw ("PE subsystem mismatch for {0}: expected 2 (IMAGE_SUBSYSTEM_WINDOWS_GUI), got {1}" -f $BinPath, $Subsystem)
}
Write-Host ("Verified PE subsystem: {0} (IMAGE_SUBSYSTEM_WINDOWS_GUI)" -f $Subsystem)

# Resolve absolute output directory
$ResolvedOutDir = if ([System.IO.Path]::IsPathRooted($OutDir)) {
    $OutDir
} else {
    Join-Path $RepoRoot $OutDir
}
New-Item -ItemType Directory -Path $ResolvedOutDir -Force | Out-Null

# 1. Create portable ZIP archive
$ZipName = "Pawsh-$Version-windows-$Arch.zip"
$ZipPath = Join-Path $ResolvedOutDir $ZipName
$StagingDir = Join-Path ([System.IO.Path]::GetTempPath()) ("pawsh-win-zip-" + [System.Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $StagingDir -Force | Out-Null

try {
    Copy-Item -LiteralPath $BinPath -Destination (Join-Path $StagingDir 'pawsh.exe') -Force
    Copy-Item -LiteralPath (Join-Path $RepoRoot 'LICENSE') -Destination (Join-Path $StagingDir 'LICENSE') -Force
    Copy-Item -LiteralPath (Join-Path $RepoRoot 'README.md') -Destination (Join-Path $StagingDir 'README.md') -Force
    Copy-Item -LiteralPath (Join-Path $RepoRoot 'README_CN.md') -Destination (Join-Path $StagingDir 'README_CN.md') -Force

    if (Test-Path -LiteralPath $ZipPath) {
        Remove-Item -LiteralPath $ZipPath -Force
    }
    Compress-Archive -Path (Join-Path $StagingDir '*') -DestinationPath $ZipPath -Force
    Write-Host "Created portable ZIP: $ZipPath"
} finally {
    if (Test-Path -LiteralPath $StagingDir) {
        Remove-Item -LiteralPath $StagingDir -Recurse -Force
    }
}

# 2. Derive 4-part numeric version (e.g. 0.1.0-beta.1 -> 0.1.0.0) for Inno Setup VersionInfoVersion
$CoreVersion = ($Version -split '[-+]')[0]
if ($CoreVersion -notmatch '^\d+\.\d+\.\d+$') {
    throw "Expected SemVer version string (X.Y.Z[-pre]), got: $Version"
}
$NumericVersion = "$CoreVersion.0"

# Locate ISCC.exe
$IsccCandidates = @()
$IsccCmd = Get-Command ISCC.exe -ErrorAction SilentlyContinue
if ($IsccCmd) {
    $IsccCandidates += $IsccCmd.Source
}
$IsccCandidates += @(
    'C:\Program Files (x86)\Inno Setup 6\ISCC.exe',
    'C:\Program Files\Inno Setup 6\ISCC.exe'
)
$IsccPath = $IsccCandidates | Where-Object { $_ -and (Test-Path -LiteralPath $_ -PathType Leaf) } | Select-Object -First 1
if (-not $IsccPath) {
    throw 'Inno Setup compiler (ISCC.exe) not found. Install Inno Setup 6 before running this script.'
}
Write-Host "Using Inno Setup compiler: $IsccPath"

$SetupBaseName = "Pawsh-$Version-windows-$Arch-setup"
$IssPath = Join-Path $RepoRoot 'packaging\windows\pawsh.iss'

& $IsccPath `
    "/DAppVersion=$Version" `
    "/DAppNumericVersion=$NumericVersion" `
    "/DAppArch=$Arch" `
    "/DBinaryPath=$BinPath" `
    "/DRepoRoot=$RepoRoot" `
    "/DOutputDir=$ResolvedOutDir" `
    "/DOutputBaseFilename=$SetupBaseName" `
    $IssPath

if ($LASTEXITCODE -ne 0) {
    throw "ISCC.exe failed with exit code $LASTEXITCODE"
}

$SetupPath = Join-Path $ResolvedOutDir "$SetupBaseName.exe"
if (-not (Test-Path -LiteralPath $SetupPath -PathType Leaf)) {
    throw "Expected setup installer was not produced: $SetupPath"
}
Write-Host "Created Windows installer: $SetupPath"
