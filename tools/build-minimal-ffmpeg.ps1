param(
    [string]$OutZip = "",
    [string]$FfmpegVersion = "8.1",
    [string]$MsysRoot = "C:\msys64",
    [switch]$ForceRebuild
)

$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') { throw 'Minimal FFmpeg build runs on Windows with MSYS2 UCRT64.' }

$bash = Join-Path $MsysRoot 'usr\bin\bash.exe'
$pacman = Join-Path $MsysRoot 'usr\bin\pacman.exe'
if (-not (Test-Path -LiteralPath $bash -PathType Leaf)) {
    throw "MSYS2 bash was not found at $bash. Install MSYS2 or pass -MsysRoot."
}

$configureFlags = @(
    '--arch=x86_64'
    '--target-os=mingw32'
    '--pkg-config=pkg-config'
    '--pkg-config-flags=--static'
    '--extra-ldflags=-static-libgcc -Wl,-Bstatic -lwinpthread -lpthread -Wl,-Bdynamic'
    '--disable-everything'
    '--disable-autodetect'
    '--disable-doc'
    '--disable-debug'
    '--disable-network'
    '--disable-hwaccels'
    '--disable-ffplay'
    '--disable-static'
    '--enable-shared'
    '--enable-small'
    '--enable-gpl'
    '--enable-ffmpeg'
    '--enable-ffprobe'
    '--enable-zlib'
    '--enable-libx264'
    '--enable-libwebp'
    '--enable-protocol=file,pipe'
    '--enable-indev=gdigrab,lavfi'
    '--enable-demuxer=mov,matroska,wav,image2,image2pipe,png_pipe,mjpeg,webp_pipe,rawvideo'
    '--enable-muxer=mp4,null,image2,webp,rawvideo,wav'
    '--enable-parser=h264,aac,vp8,vp9,opus,png,mjpeg,webp'
    '--enable-bsf=aac_adtstoasc,h264_mp4toannexb,extract_extradata,null'
    '--enable-decoder=h264,aac,pcm_s16le,png,mjpeg,webp,bmp,rawvideo,vp8,vp9,opus,wrapped_avframe'
    '--enable-encoder=libx264,aac,png,libwebp,pcm_s16le,rawvideo,wrapped_avframe'
    '--enable-filter=buffer,buffersink,abuffer,abuffersink,format,aformat,null,anull,aresample,scale,pad,crop,setsar,overlay,setpts,fps,zoompan,amix,apad,fifo,afifo,trim,atrim,copy,color,testsrc2,sine'
)

$hashInput = "msystem=UCRT64`nffmpeg=$FfmpegVersion`n" + ($configureFlags -join "`n")
$sha = [Security.Cryptography.SHA256]::Create()
try {
    $hashBytes = $sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($hashInput))
    $configHash = ([BitConverter]::ToString($hashBytes) -replace '-', '').Substring(0, 10).ToLowerInvariant()
} finally {
    $sha.Dispose()
}

$cacheDir = Join-Path $env:TEMP 'shutterpane-release-cache'
New-Item -ItemType Directory -Path $cacheDir -Force | Out-Null

$defaultZip = Join-Path $cacheDir "ffmpeg-$FfmpegVersion-minimal-win64-gpl-shared-$configHash.zip"
$targetZip = if ($OutZip) { [IO.Path]::GetFullPath($OutZip) } else { $defaultZip }
if ((Test-Path -LiteralPath $defaultZip -PathType Leaf) -and -not $ForceRebuild) {
    if ($targetZip -ne $defaultZip) {
        New-Item -ItemType Directory -Path (Split-Path -Parent $targetZip) -Force | Out-Null
        Copy-Item -LiteralPath $defaultZip -Destination $targetZip -Force
        Write-Output "Copied cached minimal FFmpeg archive: $targetZip"
    } else {
        Write-Output "Using cached minimal FFmpeg archive: $defaultZip"
    }
    exit 0
}

# Ensure required MSYS2 build packages are installed.
$requiredPackages = @(
    'mingw-w64-ucrt-x86_64-gcc'
    'mingw-w64-ucrt-x86_64-pkgconf'
    'mingw-w64-ucrt-x86_64-nasm'
    'mingw-w64-ucrt-x86_64-libx264'
    'mingw-w64-ucrt-x86_64-libwebp'
    'mingw-w64-ucrt-x86_64-zlib'
    'make'
    'diffutils'
    'tar'
    'xz'
)
$missing = @()
$prevEap = $ErrorActionPreference
$ErrorActionPreference = 'Continue'
try {
    foreach ($pkg in $requiredPackages) {
        & $pacman -Q $pkg *> $null
        if ($LASTEXITCODE -ne 0) {
            $missing += $pkg
        }
    }
} finally {
    $ErrorActionPreference = $prevEap
}
if ($missing.Count -gt 0) {
    Write-Output "Installing MSYS2 packages: $($missing -join ', ')"
    & $pacman -Sy --needed --noconfirm @missing
    if ($LASTEXITCODE -ne 0) {
        throw "Failed to install MSYS2 packages: $($missing -join ', ')"
    }
}

$tarball = Join-Path $cacheDir "ffmpeg-$FfmpegVersion.tar.xz"
if (-not (Test-Path -LiteralPath $tarball -PathType Leaf)) {
    $url = "https://ffmpeg.org/releases/ffmpeg-$FfmpegVersion.tar.xz"
    Write-Output "Downloading FFmpeg $FfmpegVersion source from $url..."
    Invoke-WebRequest -Uri $url -OutFile $tarball -UseBasicParsing
}

$buildRoot = Join-Path $env:TEMP 'shutterpane-ffmpeg-build'
if (Test-Path -LiteralPath $buildRoot) {
    Remove-Item -LiteralPath $buildRoot -Recurse -Force
}
New-Item -ItemType Directory -Path $buildRoot -Force | Out-Null

$scriptPath = Join-Path $buildRoot 'build.sh'
$escapedFlags = ($configureFlags | ForEach-Object {
    "'" + ($_ -replace "'", "'\''") + "'"
}) -join " \`n  "

$bashScript = @"
#!/usr/bin/env bash
set -euo pipefail
export MSYSTEM=UCRT64
export PATH="/ucrt64/bin:/usr/bin:`$PATH"

BUILD_ROOT="`$(cygpath -u '$buildRoot')"
TARBALL="`$(cygpath -u '$tarball')"
SRC_DIR="`$BUILD_ROOT/src"
PREFIX="`$BUILD_ROOT/install"
BIN_DIR="`$PREFIX/bin"

mkdir -p "`$SRC_DIR" "`$PREFIX"
echo "Extracting FFmpeg tarball..."
tar -xJf "`$TARBALL" -C "`$SRC_DIR" --strip-components=1

echo "Available static libs in /ucrt64/lib:"
ls -lh /ucrt64/lib/libx264* /ucrt64/lib/libwebp* /ucrt64/lib/libsharpyuv* /ucrt64/lib/libz* 2>/dev/null || true

cd "`$SRC_DIR"
./configure \
  --prefix="`$PREFIX" \
  $escapedFlags

make -j"`$(nproc)"
make install

# Collect transitive non-Windows DLL dependencies from /ucrt64/bin if any were dynamically linked.
declare -A seen
queue=( "`$BIN_DIR"/*.exe "`$BIN_DIR"/*.dll )
idx=0
while [ `$idx -lt `${#queue[@]} ]; do
  item="`${queue[`$idx]}"
  idx=`$((idx + 1))
  [ -f "`$item" ] || continue
  while IFS= read -r dll; do
    dll="`$(echo "`$dll" | tr -d '\r')"
    [ -n "`$dll" ] || continue
    lower="`$(echo "`$dll" | tr '[:upper:]' '[:lower:]')"
    [ -n "`${seen[`$lower]+x}" ] && continue
    seen["`$lower"]=1
    if [ -f "`$BIN_DIR/`$dll" ]; then
      continue
    fi
    match="`$(find /ucrt64/bin -maxdepth 1 -iname "`$dll" -type f | head -n 1 || true)"
    if [ -n "`$match" ]; then
      echo "Bundling runtime DLL dependency: `$match"
      cp -f "`$match" "`$BIN_DIR/"
      queue+=( "`$BIN_DIR/`$(basename "`$match")" )
    fi
  done < <(/ucrt64/bin/objdump -p "`$item" | awk '/DLL Name:/{print `$3}')
done

strip --strip-all "`$BIN_DIR"/*.exe
strip --strip-unneeded "`$BIN_DIR"/*.dll

STAGE="`$BUILD_ROOT/ffmpeg-minimal"
rm -rf "`$STAGE"
mkdir -p "`$STAGE/bin"
cp -f "`$BIN_DIR"/*.exe "`$BIN_DIR"/*.dll "`$STAGE/bin/"
cp -f "`$SRC_DIR/COPYING.GPLv2" "`$STAGE/LICENSE.txt"

echo "Built minimal FFmpeg files:"
ls -lh "`$STAGE/bin"
"@

[IO.File]::WriteAllText($scriptPath, ($bashScript -replace "`r`n", "`n"), [Text.UTF8Encoding]::new($false))

$msysScript = '/' + $scriptPath.Substring(0, 1).ToLowerInvariant() + ($scriptPath.Substring(2) -replace '\\', '/')
Write-Output "Building minimal FFmpeg $FfmpegVersion (config $configHash)..."
& $bash -lc "bash '$msysScript'"
if ($LASTEXITCODE -ne 0) {
    throw "Minimal FFmpeg build failed (exit $LASTEXITCODE)."
}

$stageDir = Join-Path $buildRoot 'ffmpeg-minimal'
$binDir = Join-Path $stageDir 'bin'
if (-not (Test-Path -LiteralPath (Join-Path $binDir 'ffmpeg.exe') -PathType Leaf) -or
    -not (Test-Path -LiteralPath (Join-Path $binDir 'ffprobe.exe') -PathType Leaf)) {
    throw "Minimal FFmpeg output is missing ffmpeg.exe or ffprobe.exe under $binDir"
}

# Stripped-PATH self-check covering every codec/filter path Shutterpane uses.
Write-Output 'Running minimal FFmpeg stripped-PATH self-check...'
$prevPath = $env:PATH
$checkDir = Join-Path $buildRoot 'self-check'
New-Item -ItemType Directory -Path $checkDir -Force | Out-Null
try {
    $env:PATH = "$binDir;$env:SystemRoot\System32;$env:SystemRoot"
    $ff = Join-Path $binDir 'ffmpeg.exe'
    $fp = Join-Path $binDir 'ffprobe.exe'
    & $ff -version | Select-Object -First 2
    if ($LASTEXITCODE -ne 0) { throw 'ffmpeg -version failed under stripped PATH.' }
    & $fp -version | Select-Object -First 2
    if ($LASTEXITCODE -ne 0) { throw 'ffprobe -version failed under stripped PATH.' }

    $mp4 = Join-Path $checkDir 'sample.mp4'
    & $ff -hide_banner -v error -n -f lavfi -i 'testsrc2=size=160x90:rate=15' -f lavfi -i 'sine=frequency=440:duration=1' -t 1 -c:v libx264 -preset veryfast -pix_fmt yuv420p -c:a aac -movflags +faststart $mp4
    if ($LASTEXITCODE -ne 0) { throw 'Minimal FFmpeg MP4 (libx264+aac) encode failed.' }

    & $ff -hide_banner -v error -xerror -err_detect explode -nostdin -i $mp4 -map 0:v -map 0:a -f null -
    if ($LASTEXITCODE -ne 0) { throw 'Minimal FFmpeg strict decode failed.' }

    $webp = Join-Path $checkDir 'frame.webp'
    & $ff -hide_banner -v error -n -i $mp4 -frames:v 1 -vf 'scale=120:120:force_original_aspect_ratio=decrease:flags=lanczos' -c:v libwebp -quality 80 $webp
    if ($LASTEXITCODE -ne 0) { throw 'Minimal FFmpeg libwebp encode failed.' }

    $png = Join-Path $checkDir 'frame.png'
    & $ff -hide_banner -v error -n -i $mp4 -frames:v 1 -update 1 $png
    if ($LASTEXITCODE -ne 0) { throw 'Minimal FFmpeg PNG encode failed.' }
} finally {
    $env:PATH = $prevPath
}

Add-Type -AssemblyName System.IO.Compression.FileSystem
New-Item -ItemType Directory -Path (Split-Path -Parent $targetZip) -Force | Out-Null
if (Test-Path -LiteralPath $targetZip) {
    Remove-Item -LiteralPath $targetZip -Force
}
[IO.Compression.ZipFile]::CreateFromDirectory($stageDir, $targetZip, [IO.Compression.CompressionLevel]::Optimal, $true)
if ($targetZip -ne $defaultZip) {
    Copy-Item -LiteralPath $targetZip -Destination $defaultZip -Force
}

$unpackedBytes = (Get-ChildItem -LiteralPath $binDir -File | Measure-Object -Property Length -Sum).Sum
$zipBytes = (Get-Item -LiteralPath $targetZip).Length
Write-Output ("Built minimal FFmpeg: {0} ({1:N2} MB zipped, {2:N2} MB unpacked bin)" -f $targetZip, ($zipBytes / 1MB), ($unpackedBytes / 1MB))

Remove-Item -LiteralPath $buildRoot -Recurse -Force -ErrorAction SilentlyContinue
