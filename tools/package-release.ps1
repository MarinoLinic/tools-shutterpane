param(
    [string]$Version = "",
    [switch]$SkipBuild,
    [switch]$SkipSmokeTest
)

$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') { throw 'Release packaging runs on Windows.' }

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
if (-not $Version) {
    $cargoToml = Get-Content -LiteralPath (Join-Path $repoRoot 'Cargo.toml') -Raw
    if ($cargoToml -match '(?m)^version\s*=\s*"([^"]+)"') {
        $Version = $Matches[1]
    } else {
        throw 'Could not read package version from Cargo.toml.'
    }
}

$pythonVersion = '3.12.10'
$pythonUrl = "https://www.python.org/ftp/python/$pythonVersion/python-$pythonVersion-embed-amd64.zip"
$ffmpegBuildName = 'ffmpeg-n8.1-latest-win64-gpl-shared-8.1'
$ffmpegUrl = "https://github.com/BtbN/FFmpeg-Builds/releases/download/latest/$ffmpegBuildName.zip"

$cacheDir = Join-Path $env:TEMP 'shutterpane-release-cache'
$distDir = Join-Path $repoRoot 'dist'
$stageName = "Shutterpane-$Version-windows-x64"
$stageDir = Join-Path $distDir $stageName
$zipPath = Join-Path $distDir "$stageName.zip"
New-Item -ItemType Directory -Path $cacheDir -Force | Out-Null
New-Item -ItemType Directory -Path $distDir -Force | Out-Null

# 1. Build release Shutterpane.exe
$targetDir = if ($env:CARGO_TARGET_DIR) {
    [IO.Path]::GetFullPath($env:CARGO_TARGET_DIR)
} else {
    Join-Path $env:LOCALAPPDATA 'Shutterpane\cargo-target'
}
if (-not $SkipBuild) {
    $previousTarget = $env:CARGO_TARGET_DIR
    $previousPath = $env:PATH
    Push-Location -LiteralPath $repoRoot
    try {
        $cargo = Get-Command cargo.exe -ErrorAction SilentlyContinue
        $cargoExe = if ($cargo) { $cargo.Source } else {
            Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'
        }
        if (-not (Test-Path -LiteralPath $cargoExe -PathType Leaf)) {
            throw 'Install Rust with rustup before packaging.'
        }
        $env:CARGO_TARGET_DIR = $targetDir
        $mingw = Join-Path $env:SystemDrive 'msys64\mingw64\bin'
        if (-not (Get-Command gcc.exe -ErrorAction SilentlyContinue) -and
            (Test-Path -LiteralPath (Join-Path $mingw 'gcc.exe') -PathType Leaf)) {
            $env:PATH = "$mingw;$env:PATH"
        }
        & $cargoExe build --locked --release
        if ($LASTEXITCODE -ne 0) { throw 'Shutterpane release build failed.' }
    } finally {
        Pop-Location
        $env:PATH = $previousPath
        $env:CARGO_TARGET_DIR = $previousTarget
    }
}

$exeSource = Join-Path $targetDir 'release\shutterpane.exe'
if (-not (Test-Path -LiteralPath $exeSource -PathType Leaf)) {
    throw "Missing release executable at $exeSource"
}

# 2. Download and cache official runtimes
$pyZip = Join-Path $cacheDir "python-$pythonVersion-embed-amd64.zip"
if (-not (Test-Path -LiteralPath $pyZip -PathType Leaf)) {
    Write-Output "Downloading Python $pythonVersion embeddable..."
    Invoke-WebRequest -Uri $pythonUrl -OutFile $pyZip -UseBasicParsing
}
$ffZip = Join-Path $cacheDir "$ffmpegBuildName.zip"
if (-not (Test-Path -LiteralPath $ffZip -PathType Leaf)) {
    Write-Output "Downloading FFmpeg 8.1 GPL shared build..."
    Invoke-WebRequest -Uri $ffmpegUrl -OutFile $ffZip -UseBasicParsing
}

# 3. Clean staging folder
if (Test-Path -LiteralPath $stageDir) {
    Remove-Item -LiteralPath $stageDir -Recurse -Force
}
if (Test-Path -LiteralPath $zipPath) {
    Remove-Item -LiteralPath $zipPath -Force
}
New-Item -ItemType Directory -Path $stageDir -Force | Out-Null

# Core executable, icon, and user docs
Copy-Item -LiteralPath $exeSource -Destination (Join-Path $stageDir 'Shutterpane.exe')
Copy-Item -LiteralPath (Join-Path $repoRoot 'screen-tools.ico') -Destination (Join-Path $stageDir 'Shutterpane.ico')
Copy-Item -LiteralPath (Join-Path $repoRoot 'LICENSE') -Destination (Join-Path $stageDir 'LICENSE')
foreach ($docPair in @(
    @{ Src = 'PRIVACY.md'; Dst = 'PRIVACY.md' },
    @{ Src = 'docs\GUIDE.md'; Dst = 'GUIDE.md' }
)) {
    $srcPath = Join-Path $repoRoot $docPair.Src
    if (Test-Path -LiteralPath $srcPath -PathType Leaf) {
        Copy-Item -LiteralPath $srcPath -Destination (Join-Path $stageDir $docPair.Dst)
    }
}

# CLI shim
$binDir = Join-Path $stageDir 'bin'
New-Item -ItemType Directory -Path $binDir -Force | Out-Null
Copy-Item -LiteralPath (Join-Path $repoRoot 'bin\screen.cmd') -Destination (Join-Path $binDir 'screen.cmd')

# Python recording, recovery, annotation, and review engine
$engineDir = Join-Path $stageDir 'engine'
New-Item -ItemType Directory -Path $engineDir -Force | Out-Null
$engineFiles = @(
    'screen_tools.py',
    'recording_audio.py',
    'recording_recovery.py',
    'capture_audio.ps1',
    'wasapi_capture.cs',
    'media_annotations.py',
    'render_annotations.ps1',
    'review_bundle.py',
    'ordered_review.py',
    'chat_preview.py'
)
foreach ($name in $engineFiles) {
    Copy-Item -LiteralPath (Join-Path $repoRoot $name) -Destination (Join-Path $engineDir $name)
}

# Extract Python embeddable runtime and wire engine/ into python312._pth
$pyDir = Join-Path $stageDir 'runtime\python'
New-Item -ItemType Directory -Path $pyDir -Force | Out-Null
Expand-Archive -LiteralPath $pyZip -DestinationPath $pyDir -Force
$pthPath = Join-Path $pyDir 'python312._pth'
$pthLines = Get-Content -LiteralPath $pthPath
if ($pthLines -notcontains '..\..\engine') {
    $pthLines += '..\..\engine'
    [IO.File]::WriteAllLines($pthPath, $pthLines, [Text.UTF8Encoding]::new($false))
}

# Extract only runtime FFmpeg binaries (ffmpeg.exe, ffprobe.exe, DLLs) and license
$ffDir = Join-Path $stageDir 'runtime\ffmpeg'
New-Item -ItemType Directory -Path $ffDir -Force | Out-Null
Add-Type -AssemblyName System.IO.Compression.FileSystem
$ffArchive = [IO.Compression.ZipFile]::OpenRead($ffZip)
try {
    foreach ($entry in $ffArchive.Entries) {
        if (-not $entry.Name) { continue }
        $norm = $entry.FullName -replace '\\', '/'
        $keepBin = $norm -match '/bin/(ffmpeg\.exe|ffprobe\.exe|[^/]+\.dll)$'
        $keepLic = $norm -match '^[^/]+/LICENSE\.txt$'
        if ($keepBin) {
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, (Join-Path $ffDir $entry.Name), $true)
        } elseif ($keepLic) {
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, (Join-Path $ffDir 'LICENSE.txt'), $true)
        }
    }
} finally {
    $ffArchive.Dispose()
}

# Third-party notices
$notices = @"
Shutterpane $Version - Third-Party Notices
=========================================

Shutterpane
  License: MIT + NO CLAUDE License (MITNC-1.0)
  Repository: https://github.com/MarinoLinic/tools-shutterpane
  See LICENSE in this package for full terms.

Python $pythonVersion (Windows embeddable package)
  License: Python Software Foundation License Version 2 (PSF-2.0)
  Source & download: $pythonUrl
  Website: https://www.python.org/

FFmpeg 8.1 (BtbN Windows x64 GPL shared build)
  License: GNU General Public License v3.0 or later (GPL-3.0-or-later)
  Build archive: $ffmpegUrl
  FFmpeg source: https://ffmpeg.org/download.html
  Build scripts: https://github.com/BtbN/FFmpeg-Builds
  See runtime\ffmpeg\LICENSE.txt for the license shipped with this build.
  FFmpeg is invoked as a separate local command-line process (ffmpeg.exe / ffprobe.exe).

Major Rust Dependencies (see Cargo.lock for exact versions)
  - anyhow (MIT OR Apache-2.0)
  - arboard (MIT OR Apache-2.0)
  - chrono (MIT OR Apache-2.0)
  - eframe / egui (MIT OR Apache-2.0)
  - fontdb (MIT)
  - image (MIT OR Apache-2.0)
  - resvg / usvg / tiny-skia (MIT OR Apache-2.0 / BSD-3-Clause)
  - rfd (MIT)
  - serde / serde_json (MIT OR Apache-2.0)
  - skrifa (MIT OR Apache-2.0)
  - windows-sys (MIT OR Apache-2.0)
  - winresource (MIT)
"@
$noticesPath = Join-Path $stageDir 'THIRD_PARTY_NOTICES.txt'
[IO.File]::WriteAllText($noticesPath, $notices, [Text.UTF8Encoding]::new($false))
Copy-Item -LiteralPath $noticesPath -Destination (Join-Path $distDir 'THIRD_PARTY_NOTICES.txt') -Force

# 4. Self-contained smoke test with stripped PATH
if (-not $SkipSmokeTest) {
    Write-Output 'Running stripped-PATH smoke test...'
    $prevPath = $env:PATH
    try {
        $env:PATH = "$env:SystemRoot\System32;$env:SystemRoot;$env:SystemRoot\System32\WindowsPowerShell\v1.0"
        $doctorOut = & cmd.exe /c "`"$(Join-Path $stageDir 'bin\screen.cmd')`" doctor --print-json"
        if ($LASTEXITCODE -ne 0) {
            throw "Stripped-PATH doctor failed (exit $LASTEXITCODE): $doctorOut"
        }
        $parsed = $doctorOut | ConvertFrom-Json
        $res = $parsed.results[0]
        if ($res.status -ne 'ready') {
            throw "Doctor did not report ready: $doctorOut"
        }
        $expectedPrefix = (Resolve-Path $ffDir).Path
        if (-not $res.ffmpeg.StartsWith($expectedPrefix, [StringComparison]::OrdinalIgnoreCase)) {
            throw "Doctor resolved ffmpeg outside bundle: $($res.ffmpeg)"
        }
        if (-not $res.ffprobe.StartsWith($expectedPrefix, [StringComparison]::OrdinalIgnoreCase)) {
            throw "Doctor resolved ffprobe outside bundle: $($res.ffprobe)"
        }
        Write-Output "Smoke test passed: ffmpeg=$($res.ffmpeg)"
    } finally {
        $env:PATH = $prevPath
    }
}

# 5. Zip portable bundle and write checksums
Write-Output "Creating $zipPath..."
[IO.Compression.ZipFile]::CreateFromDirectory($stageDir, $zipPath, [IO.Compression.CompressionLevel]::Optimal, $true)

$checksumFiles = Get-ChildItem -LiteralPath $distDir -File | Where-Object {
    $_.Extension -in @('.zip', '.exe') -or $_.Name -eq 'THIRD_PARTY_NOTICES.txt'
} | Sort-Object Name
$checksumLines = foreach ($f in $checksumFiles) {
    $hash = (Get-FileHash -LiteralPath $f.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    "$hash  $($f.Name)"
}
[IO.File]::WriteAllLines((Join-Path $distDir 'SHA256SUMS.txt'), $checksumLines, [Text.UTF8Encoding]::new($false))

$zipSizeMb = [math]::Round((Get-Item -LiteralPath $zipPath).Length / 1MB, 2)
Write-Output "Packaged portable archive: $zipPath ($zipSizeMb MB)"
