$ErrorActionPreference = 'Stop'
if (Test-Path .env) { Get-Content .env | ForEach-Object { if ($_ -match '^([^#=]+)=(.*)$') { [Environment]::SetEnvironmentVariable($matches[1], $matches[2]) } } }
& .\target\release\fgl-server.exe
