param(
    [switch]$ListDevices,
    [string]$Work = '',
    [ValidateSet('','microphone','system','both')][string]$Mode = '',
    [int]$Owner = 0,
    [double]$Duration = 0,
    [string]$MicDevice = '',
    [string]$SystemDevice = ''
)
$ErrorActionPreference = 'Stop'
try {
    $csPath = Join-Path $PSScriptRoot 'wasapi_capture.cs'
    $cacheDir = Join-Path $env:LOCALAPPDATA 'Shutterpane\cache'
    $hash = (Get-FileHash -LiteralPath $csPath -Algorithm SHA256).Hash.Substring(0, 16).ToLowerInvariant()
    $dllPath = Join-Path $cacheDir "wasapi_capture-$hash.dll"
    if (-not (Test-Path -LiteralPath $dllPath -PathType Leaf)) {
        New-Item -ItemType Directory -Path $cacheDir -Force | Out-Null
        $tmpDll = Join-Path $cacheDir "wasapi_capture-$hash-$PID.dll"
        Add-Type -Path $csPath -OutputAssembly $tmpDll
        Move-Item -LiteralPath $tmpDll -Destination $dllPath -Force
    }
    [void][Reflection.Assembly]::LoadFile($dllPath)
    if ($ListDevices) {
        [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
        [Console]::Out.WriteLine([ScreenAudio.Capture]::ListDevicesJson())
        exit 0
    }
    if (-not $Work -or -not $Mode -or $Owner -le 0) {
        throw 'Provide -Work, -Mode (microphone|system|both), and -Owner when capturing audio.'
    }
    [ScreenAudio.Capture]::Run($Work, $Mode, $Owner, $Duration, $MicDevice, $SystemDevice)
    exit 0
} catch {
    if ($Work) {
        $_ | Out-String | Set-Content -LiteralPath (Join-Path $Work 'error.txt') -Encoding utf8
    } else {
        Write-Error ($_ | Out-String)
    }
    exit 1
}
