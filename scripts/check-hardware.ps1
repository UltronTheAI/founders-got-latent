$ErrorActionPreference = 'Continue'
Write-Host 'FGL hardware diagnostics (best effort)'
Get-CimInstance Win32_Processor | Select-Object Name,NumberOfCores,NumberOfLogicalProcessors
Get-CimInstance Win32_ComputerSystem | Select-Object TotalPhysicalMemory
Get-CimInstance Win32_VideoController | Select-Object Name,AdapterRAM,DriverVersion
Get-PSDrive -PSProvider FileSystem | Select-Object Name,Free,Used
nvidia-smi
ffmpeg -version
ffprobe -version
