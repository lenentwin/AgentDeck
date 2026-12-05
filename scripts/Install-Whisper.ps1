[CmdletBinding()]
param([string] $AgentDeckHome = $env:AGENTDECK_HOME)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
if (-not [Runtime.InteropServices.RuntimeInformation]::IsOSPlatform([Runtime.InteropServices.OSPlatform]::Windows) -or
    [Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne [Runtime.InteropServices.Architecture]::X64) {
    throw 'This script installs the Windows x64 Whisper build. See the README on other systems.'
}
if (-not $AgentDeckHome) {
    $AgentDeckHome = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'AgentDeck/data'
}

$voice = Join-Path $AgentDeckHome 'voice'
$download = Join-Path $voice 'downloads'
New-Item -ItemType Directory -Force -Path $download | Out-Null

function Get-VerifiedFile([string] $Url, [string] $Destination, [string] $Sha256) {
    if ((Test-Path -LiteralPath $Destination) -and (Get-FileHash -LiteralPath $Destination -Algorithm SHA256).Hash -eq $Sha256) {
        return
    }
    if (Test-Path -LiteralPath $Destination) { throw "A file with a different checksum already exists at $Destination" }
    $temporary = "$Destination.$([Guid]::NewGuid().ToString('N')).download"
    try {
        Invoke-WebRequest -UseBasicParsing -Uri $Url -OutFile $temporary -TimeoutSec 300
        if ((Get-FileHash -LiteralPath $temporary -Algorithm SHA256).Hash -ne $Sha256) {
            throw "SHA-256 mismatch for $Url"
        }
        Move-Item -LiteralPath $temporary -Destination $Destination
    } finally {
        if (Test-Path -LiteralPath $temporary) { Remove-Item -LiteralPath $temporary }
    }
}

$archive = Join-Path $download 'whisper-bin-x64-1.8.4.zip'
$model = Join-Path $voice 'ggml-base.bin'
$binaryUrl = 'https://github.com/ggml-org/whisper.cpp/releases/download/v1.8.4/whisper-bin-x64.zip'
$modelUrl = 'https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.bin'
Get-VerifiedFile $binaryUrl $archive '74f973345cb52ef5ba3ec9e7e7af8e48cc8c71722d1528603b80588a11f82e3e'
Get-VerifiedFile $modelUrl $model '60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe'

$executable = Join-Path $voice 'Release/whisper-cli.exe'
if (-not (Test-Path -LiteralPath $executable)) {
    $release = Join-Path $voice 'Release'
    if (Test-Path -LiteralPath $release) { throw "An incomplete Whisper installation exists at $release" }
    $extracted = Join-Path $download ([Guid]::NewGuid().ToString('N'))
    Expand-Archive -LiteralPath $archive -DestinationPath $extracted
    Move-Item -LiteralPath (Join-Path $extracted 'Release') -Destination $release
}
Write-Output "Whisper is installed at $executable"
Write-Output 'Restart AgentDeck and press F7 to dictate.'
