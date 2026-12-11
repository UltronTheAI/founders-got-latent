$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force -Path models | Out-Null
Write-Host 'Download licensed whisper.cpp, DeepFilterNet/RNNoise, and ONNX artifacts from upstream release pages, verify checksums, then set FGL_*_MODEL variables.'
