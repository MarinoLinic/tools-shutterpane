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
    Add-Type -Path (Join-Path $PSScriptRoot 'wasapi_capture.cs')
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
