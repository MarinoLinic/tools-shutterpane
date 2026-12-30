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
$ffmpegVersion = '8.1'
$ffmpegSourceUrl = "https://ffmpeg.org/releases/ffmpeg-$ffmpegVersion.tar.xz"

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

# 2. Download/cache embeddable Python and build/cache minimal FFmpeg
$pyZip = Join-Path $cacheDir "python-$pythonVersion-embed-amd64.zip"
if (-not (Test-Path -LiteralPath $pyZip -PathType Leaf)) {
    Write-Output "Downloading Python $pythonVersion embeddable..."
    Invoke-WebRequest -Uri $pythonUrl -OutFile $pyZip -UseBasicParsing
}
$ffZip = Join-Path $cacheDir "ffmpeg-$ffmpegVersion-minimal-win64-gpl-shared.zip"
& (Join-Path $PSScriptRoot 'build-minimal-ffmpeg.ps1') -OutZip $ffZip -FfmpegVersion $ffmpegVersion
if ($LASTEXITCODE -ne 0) {
    throw 'Minimal FFmpeg build failed.'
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

# Extract Python embeddable runtime, trim unused stdlib/DLLs, and wire engine/ into python312._pth
$pyDir = Join-Path $stageDir 'runtime\python'
New-Item -ItemType Directory -Path $pyDir -Force | Out-Null
Expand-Archive -LiteralPath $pyZip -DestinationPath $pyDir -Force

$dropPyFiles = @(
    'libcrypto-3.dll', 'libssl-3.dll', 'sqlite3.dll', 'unicodedata.pyd',
    'python.cat', 'pythonw.exe', 'pyexpat.pyd', '_ssl.pyd',
    '_lzma.pyd', '_elementtree.pyd', '_sqlite3.pyd', '_bz2.pyd', '_socket.pyd',
    '_asyncio.pyd', '_hashlib.pyd', '_overlapped.pyd', '_zoneinfo.pyd',
    '_msi.pyd', '_multiprocessing.pyd', '_queue.pyd', '_wmi.pyd',
    'select.pyd', 'winsound.pyd'
)
foreach ($name in $dropPyFiles) {
    $path = Join-Path $pyDir $name
    if (Test-Path -LiteralPath $path -PathType Leaf) {
        Remove-Item -LiteralPath $path -Force
    }
}

# Prune python312.zip deterministically to keep only stdlib modules needed by the engine
Add-Type -AssemblyName System.IO.Compression.FileSystem
$stdlibZipPath = Join-Path $pyDir 'python312.zip'
$stdlibTmpPath = Join-Path $pyDir 'python312.trimmed.zip'
$dropDirs = @(
    'asyncio/', 'concurrent/', 'curses/', 'dbm/', 'distutils/', 'email/',
    'ensurepip/', 'http/', 'idlelib/', 'lib2to3/', 'logging/', 'msilib/',
    'multiprocessing/', 'pydoc_data/', 'sqlite3/', 'tkinter/', 'tomllib/',
    'turtledemo/', 'unittest/', 'venv/', 'wsgiref/', 'xml/', 'xmlrpc/',
    'zipfile/', 'zoneinfo/'
)
$dropFiles = [System.Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
@(
    '_pydecimal.pyc', 'ast.pyc', 'bz2.pyc', 'configparser.pyc', 'csv.pyc',
    'difflib.pyc', 'doctest.pyc', 'ftplib.pyc', 'gzip.pyc',
    'imaplib.pyc', 'inspect.pyc', 'lzma.pyc', 'mailbox.pyc',
    'nntplib.pyc', 'pdb.pyc', 'pickle.pyc', 'pickletools.pyc', 'plistlib.pyc',
    'poplib.pyc', 'pydoc.pyc', 'smtplib.pyc', 'socket.pyc', 'socketserver.pyc',
    'ssl.pyc', 'tarfile.pyc', 'telnetlib.pyc', 'turtle.pyc', 'webbrowser.pyc'
) | ForEach-Object { [void]$dropFiles.Add($_) }
$keepEncodings = [System.Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
@(
    '__init__.pyc', 'aliases.pyc', 'ascii.pyc', 'charmap.pyc', 'cp1250.pyc',
    'cp1252.pyc', 'cp437.pyc', 'cp850.pyc', 'cp852.pyc', 'idna.pyc',
    'latin_1.pyc', 'mbcs.pyc', 'oem.pyc', 'punycode.pyc', 'raw_unicode_escape.pyc',
    'undefined.pyc', 'unicode_escape.pyc', 'utf_8.pyc', 'utf_8_sig.pyc',
    'utf_16.pyc', 'utf_16_be.pyc', 'utf_16_le.pyc', 'utf_32.pyc',
    'utf_32_be.pyc', 'utf_32_le.pyc'
) | ForEach-Object { [void]$keepEncodings.Add($_) }
$keepUrllib = [System.Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
@('__init__.pyc', 'parse.pyc') | ForEach-Object { [void]$keepUrllib.Add($_) }

$srcZip = [IO.Compression.ZipFile]::OpenRead($stdlibZipPath)
$dstStream = [IO.File]::Create($stdlibTmpPath)
$dstZip = [IO.Compression.ZipArchive]::new($dstStream, [IO.Compression.ZipArchiveMode]::Create, $false)
try {
    foreach ($entry in $srcZip.Entries) {
        $norm = $entry.FullName -replace '\\', '/'
        if (-not $entry.Name) { continue }
        $skip = $false
        foreach ($prefix in $dropDirs) {
            if ($norm.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) {
                $skip = $true
                break
            }
        }
        if ($skip) { continue }
        if ($dropFiles.Contains($norm)) { continue }
        if ($norm.StartsWith('encodings/', [StringComparison]::OrdinalIgnoreCase)) {
            if (-not $keepEncodings.Contains($entry.Name)) { continue }
        }
        if ($norm.StartsWith('urllib/', [StringComparison]::OrdinalIgnoreCase)) {
            if (-not $keepUrllib.Contains($entry.Name)) { continue }
        }
        $outEntry = $dstZip.CreateEntry($norm, [IO.Compression.CompressionLevel]::Optimal)
        $inStream = $entry.Open()
        $outStream = $outEntry.Open()
        try {
            $inStream.CopyTo($outStream)
        } finally {
            $outStream.Dispose()
            $inStream.Dispose()
        }
    }
} finally {
    $dstZip.Dispose()
    $dstStream.Dispose()
    $srcZip.Dispose()
}
Move-Item -LiteralPath $stdlibTmpPath -Destination $stdlibZipPath -Force

$pthPath = Join-Path $pyDir 'python312._pth'
$pthLines = Get-Content -LiteralPath $pthPath
if ($pthLines -notcontains '..\..\engine') {
    $pthLines += '..\..\engine'
    [IO.File]::WriteAllLines($pthPath, $pthLines, [Text.UTF8Encoding]::new($false))
}

# Extract only runtime FFmpeg binaries (ffmpeg.exe, ffprobe.exe, DLLs) and license
$ffDir = Join-Path $stageDir 'runtime\ffmpeg'
New-Item -ItemType Directory -Path $ffDir -Force | Out-Null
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

Python $pythonVersion (trimmed Windows embeddable package)
  License: Python Software Foundation License Version 2 (PSF-2.0)
  Source & download: $pythonUrl
  Website: https://www.python.org/

FFmpeg $ffmpegVersion (custom minimal Windows x64 GPL shared build)
  License: GNU General Public License v2.0 or later (GPL-2.0-or-later)
  FFmpeg source: $ffmpegSourceUrl
  Build script: tools/build-minimal-ffmpeg.ps1
  See runtime\ffmpeg\LICENSE.txt for the license shipped with this build.
  FFmpeg is invoked as a separate local command-line process (ffmpeg.exe / ffprobe.exe).

Bundled FFmpeg External Libraries
  - x264 (GPL-2.0-or-later): https://www.videolan.org/developers/x264.html
  - libwebp (BSD-3-Clause): https://chromium.googlesource.com/webm/libwebp/
  - zlib (zlib License): https://zlib.net/

Major Rust Dependencies (see Cargo.lock for exact versions)
  - anyhow (MIT OR Apache-2.0)
  - arboard (MIT OR Apache-2.0)
  - chrono (MIT OR Apache-2.0)
  - eframe / egui (MIT OR Apache-2.0)
  - image (MIT OR Apache-2.0)
  - rfd (MIT)
  - serde / serde_json (MIT OR Apache-2.0)
  - skrifa (MIT OR Apache-2.0)
  - tiny-skia (BSD-3-Clause)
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
    $smokeDir = Join-Path $env:TEMP ("shutterpane-smoke-" + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $smokeDir -Force | Out-Null
    try {
        $env:PATH = "$env:SystemRoot\System32;$env:SystemRoot;$env:SystemRoot\System32\WindowsPowerShell\v1.0"
        $screenCmd = Join-Path $stageDir 'bin\screen.cmd'
        $doctorOut = & cmd.exe /c "`"$screenCmd`" doctor --print-json"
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

        $null = & cmd.exe /c "`"$screenCmd`" windows --print-json"
        if ($LASTEXITCODE -ne 0) { throw "Stripped-PATH windows failed (exit $LASTEXITCODE)" }
        $null = & cmd.exe /c "`"$screenCmd`" audio-devices --print-json"
        if ($LASTEXITCODE -ne 0) { throw "Stripped-PATH audio-devices failed (exit $LASTEXITCODE)" }

        $bundledPy = Join-Path $pyDir 'python.exe'
        & $bundledPy -X utf8 -c "import screen_tools, recording_audio, recording_recovery, media_annotations, review_bundle, ordered_review, chat_preview; print('all 7 engine modules imported')"
        if ($LASTEXITCODE -ne 0) { throw 'Bundled trimmed Python failed to import all engine modules.' }

        $ff = Join-Path $ffDir 'ffmpeg.exe'
        $srcVideo = Join-Path $smokeDir 'src.mp4'
        & $ff -hide_banner -v error -n -f lavfi -i 'testsrc2=size=320x180:rate=15:duration=2' -c:v libx264 -preset veryfast -pix_fmt yuv420p $srcVideo
        if ($LASTEXITCODE -ne 0) { throw 'Minimal FFmpeg synthetic video creation failed.' }

        $specPath = Join-Path $smokeDir 'spec.json'
        $specJson = @{
            zoom = @(
                @{ start = 0.2; end = 1.6; center = @(160, 90); scale = 1.6 }
            )
            annotations = @(
                @{ type = 'arrow'; from = @(80, 50); to = @(155, 88); color = '#61e2c6'; stroke = 4; start = 0.1; end = 1.8 }
            )
        } | ConvertTo-Json -Depth 6
        [IO.File]::WriteAllText($specPath, $specJson, [Text.UTF8Encoding]::new($false))

        $annVideo = Join-Path $smokeDir 'annotated.mp4'
        $annOut = & cmd.exe /c "`"$screenCmd`" annotate `"$srcVideo`" --spec `"$specPath`" --output `"$annVideo`" --print-json"
        if ($LASTEXITCODE -ne 0) { throw "Stripped-PATH annotate failed: $annOut" }

        $reviewsRoot = Join-Path $smokeDir 'reviews'
        $revOut = & cmd.exe /c "`"$screenCmd`" review --project smoke --kind visual --title Smoke --summary Check --video `"$annVideo`" --root `"$reviewsRoot`" --print-json"
        if ($LASTEXITCODE -ne 0) { throw "Stripped-PATH review failed: $revOut" }
        $bundle = ($revOut | ConvertFrom-Json).results[0].bundle

        $webpPreview = Join-Path $smokeDir 'preview.webp'
        $prevWebp = & cmd.exe /c "`"$screenCmd`" chat-preview `"$bundle`" -o `"$webpPreview`" --print-json"
        if ($LASTEXITCODE -ne 0) { throw "Stripped-PATH chat-preview WebP failed: $prevWebp" }

        $mp4Preview = Join-Path $smokeDir 'preview.mp4'
        $prevMp4 = & cmd.exe /c "`"$screenCmd`" chat-preview `"$bundle`" -o `"$mp4Preview`" --duration 1.5 --print-json"
        if ($LASTEXITCODE -ne 0) { throw "Stripped-PATH chat-preview MP4 failed: $prevMp4" }

        Write-Output "Smoke test passed: ffmpeg=$($res.ffmpeg)"
    } finally {
        $env:PATH = $prevPath
        Remove-Item -LiteralPath $smokeDir -Recurse -Force -ErrorAction SilentlyContinue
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
