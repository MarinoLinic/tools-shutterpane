param(
    [string]$Version = ""
)

$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') { throw 'Installer compilation runs on Windows.' }

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
if (-not $Version) {
    $cargoToml = Get-Content -LiteralPath (Join-Path $repoRoot 'Cargo.toml') -Raw
    if ($cargoToml -match '(?m)^version\s*=\s*"([^"]+)"') {
        $Version = $Matches[1]
    } else {
        throw 'Could not read package version from Cargo.toml.'
    }
}

$distDir = Join-Path $repoRoot 'dist'
$stageDir = Join-Path $distDir "Shutterpane-$Version-windows-x64"
if (-not (Test-Path -LiteralPath (Join-Path $stageDir 'Shutterpane.exe') -PathType Leaf)) {
    throw "Missing staged portable bundle at $stageDir. Run tools\package-release.ps1 first."
}

$iscc = (Get-Command ISCC.exe -ErrorAction SilentlyContinue).Source
if (-not $iscc) {
    foreach ($candidate in @(
        (Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 6\ISCC.exe'),
        (Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe'),
        (Join-Path $env:ProgramFiles 'Inno Setup 6\ISCC.exe')
    )) {
        if ($candidate -and (Test-Path -LiteralPath $candidate -PathType Leaf)) {
            $iscc = $candidate
            break
        }
    }
}
if (-not $iscc) {
    throw 'Inno Setup 6 (ISCC.exe) was not found. Install JRSoftware.InnoSetup before running build-installer.ps1.'
}

$issPath = Join-Path $repoRoot 'installer\Shutterpane.iss'
& $iscc "/DProductVersion=$Version" $issPath
if ($LASTEXITCODE -ne 0) {
    throw "Inno Setup compiler failed (exit $LASTEXITCODE)."
}

$setupPath = Join-Path $distDir "Shutterpane-Setup-$Version-x64.exe"
if (-not (Test-Path -LiteralPath $setupPath -PathType Leaf)) {
    throw "Expected installer missing at $setupPath"
}

# Regenerate SHA256SUMS.txt covering both .exe and .zip plus THIRD_PARTY_NOTICES.txt
$checksumFiles = Get-ChildItem -LiteralPath $distDir -File | Where-Object {
    $_.Extension -in @('.zip', '.exe') -or $_.Name -eq 'THIRD_PARTY_NOTICES.txt'
} | Sort-Object Name
$checksumLines = foreach ($f in $checksumFiles) {
    $hash = (Get-FileHash -LiteralPath $f.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    "$hash  $($f.Name)"
}
[IO.File]::WriteAllLines((Join-Path $distDir 'SHA256SUMS.txt'), $checksumLines, [Text.UTF8Encoding]::new($false))

$exeSizeMb = [math]::Round((Get-Item -LiteralPath $setupPath).Length / 1MB, 2)
Write-Output "Built installer: $setupPath ($exeSizeMb MB)"
