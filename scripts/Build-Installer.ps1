[CmdletBinding()]
param(
    [string] $MakeNsis = 'makensis',
    [Parameter(Mandatory)] [string] $WhisperDir,
    [string] $RedistDir = $env:VCToolsRedistDir
)

$ErrorActionPreference = 'Stop'
$repository = Split-Path -Parent $PSScriptRoot
$WhisperDir = (Resolve-Path -LiteralPath $WhisperDir).Path
if (-not $RedistDir) {
    $vswhere = Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Microsoft Visual Studio/Installer/vswhere.exe'
    $visualStudio = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if (-not $visualStudio) { throw 'Visual Studio C++ Build Tools were not found.' }
    $redistRoot = Join-Path $visualStudio 'VC/Redist/MSVC'
    $runtime = Get-ChildItem -LiteralPath $redistRoot -Directory |
        Where-Object { $_.Name -match '^\d+\.\d+\.\d+(\.\d+)?$' -and (Test-Path -LiteralPath (Join-Path $_.FullName 'x64')) } |
        Sort-Object { [version]$_.Name } -Descending | Select-Object -First 1
    if ($runtime) { $RedistDir = $runtime.FullName }
}
if (-not $RedistDir) { throw 'The Visual C++ redistributable directory was not found.' }

$x64 = Join-Path $RedistDir 'x64'
$crt = Get-ChildItem -LiteralPath $x64 -Directory -Filter 'Microsoft.VC*.CRT' | Select-Object -First 1
$openMp = Get-ChildItem -LiteralPath $x64 -Directory -Filter 'Microsoft.VC*.OpenMP' | Select-Object -First 1
if (-not $crt -or -not $openMp) { throw 'The x64 Visual C++ or OpenMP redistributable files were not found.' }

$installer = Join-Path $repository 'installer/agentdeck.nsi'
$binary = Join-Path $repository 'target/release/agentdeck.exe'
if (-not (Test-Path -LiteralPath $binary)) { throw 'Build the Windows release with cargo build --release --locked first.' }
New-Item -ItemType Directory -Force -Path (Join-Path $repository 'dist') | Out-Null
& $MakeNsis '/V2' "/DWHISPER_DIR=$WhisperDir" "/DCRT_DIR=$($crt.FullName)" "/DOPENMP_DIR=$($openMp.FullName)" $installer
if ($LASTEXITCODE -ne 0) { throw "NSIS exited with code $LASTEXITCODE." }
