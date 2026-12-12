param(
    [string]$WhisperUrl = '',
    [string]$WhisperSha256 = '',
    [string]$WhisperOutput = 'models/ggml-large-v3-turbo.bin',
    [string]$AudioUrl = '',
    [string]$AudioSha256 = '',
    [string]$AudioOutput = 'models/audio-model.bin',
    [switch]$Resume
)
$ErrorActionPreference = 'Stop'

New-Item -ItemType Directory -Force -Path models | Out-Null

function Install-VerifiedArtifact([string]$Url, [string]$Sha256, [string]$Output) {
    if ([string]::IsNullOrWhiteSpace($Url) -or [string]::IsNullOrWhiteSpace($Sha256)) {
        Write-Host "Skipping $Output: provide both URL and SHA-256 explicitly."
        return
    }
    $parent = Split-Path -Parent $Output
    if ($parent) { New-Item -ItemType Directory -Force -Path $parent | Out-Null }
    if (-not (Test-Path -LiteralPath $Output)) {
        $invoke = @{ Uri = $Url; OutFile = $Output; UseBasicParsing = $true }
        if ($Resume) { $invoke.Resume = $true }
        Invoke-WebRequest @invoke
    }
    $actual = (Get-FileHash -LiteralPath $Output -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($actual -ne $Sha256.ToLowerInvariant()) {
        throw "SHA-256 mismatch for $Output. Expected $Sha256, got $actual."
    }
    Write-Host "Verified $Output ($actual)"
}

Write-Host 'Model installation is opt-in. Supply pinned upstream URLs and published SHA-256 checksums; no artifact is downloaded by default.'
Write-Host 'Whisper.cpp model license: verify the upstream model card/license before production use.'
Write-Host 'DeepFilterNet/RNNoise and Silero VAD licenses: verify upstream license terms before redistribution.'
Install-VerifiedArtifact $WhisperUrl $WhisperSha256 $WhisperOutput
Install-VerifiedArtifact $AudioUrl $AudioSha256 $AudioOutput
