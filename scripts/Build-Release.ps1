[CmdletBinding()]
param(
    [string] $Cargo = 'cargo',
    [switch] $Offline
)

$ErrorActionPreference = 'Stop'
$repository = Split-Path -Parent $PSScriptRoot
$profileDirectory = [Environment]::GetFolderPath('UserProfile')
$cargoDirectory = $env:CARGO_HOME
if (-not $cargoDirectory -and $profileDirectory) {
    $cargoDirectory = Join-Path $profileDirectory '.cargo'
}

$previousFlags = $env:CARGO_ENCODED_RUSTFLAGS
if (-not $previousFlags -and $env:RUSTFLAGS) {
    throw 'Set custom release compiler flags in CARGO_ENCODED_RUSTFLAGS when using path remapping.'
}
$separator = [char]31
$releaseFlags = [Collections.Generic.List[string]]::new()
if ($previousFlags) { $releaseFlags.AddRange([string[]]($previousFlags -split $separator)) }

# The compiler applies the last matching prefix, so put the more specific paths last.
foreach ($directory in @(
    @{ Path = $profileDirectory; Alias = '/build/profile' }
    @{ Path = $repository; Alias = '/build/agentdeck' }
    @{ Path = $cargoDirectory; Alias = '/build/cargo' }
)) {
    if (-not $directory.Path) { continue }
    $absolute = [IO.Path]::GetFullPath($directory.Path).TrimEnd('\', '/')
    if (-not $absolute) { continue }
    foreach ($spelling in @($absolute, $absolute.Replace('\', '/')) | Select-Object -Unique) {
        $releaseFlags.Add("--remap-path-prefix=$spelling=$($directory.Alias)")
    }
}

$cargoArguments = @('+stable', 'build', '--release', '--locked')
if ($Offline) { $cargoArguments += '--offline' }
Push-Location -LiteralPath $repository
try {
    $env:CARGO_ENCODED_RUSTFLAGS = $releaseFlags -join $separator
    & $Cargo @cargoArguments
    if ($LASTEXITCODE -ne 0) { throw "Cargo exited with code $LASTEXITCODE." }
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $previousFlags
    Pop-Location
}
