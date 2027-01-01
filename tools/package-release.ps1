#Requires -Version 7
# Builds (unless -NoBuild) and packages the release zip: dist/Tessalith-<version>-win-x64.zip + SHA256SUMS.txt.
# Run from anywhere. The zip holds the two exes and the named files only, nothing else.
#   tools\package-release.ps1                      build, stage, zip
#   tools\package-release.ps1 -Suffix alpha.1      names it Tessalith-0.8.0-alpha.1-win-x64.zip
#   tools\package-release.ps1 -NoBuild -TargetDir <dir holding tessalith.exe and sdc.exe>
# Warning for -NoBuild: the exes must come from a plain `cargo build --release`. After `cargo test --release` or a build with
# --tests, --examples or --all-targets the folder holds exes with the test-hooks AVX2 cap on (DECISIONS Note HZ3).
param(
    [switch]$NoBuild,
    [switch]$AllowDirty,
    [string]$TargetDir,
    [string]$Suffix = '',
    [string]$CheckZip
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

# The entries every release ZIP must hold below its Tessalith-<version>/ folder.
$required = 'tessalith.exe', 'sdc.exe', 'LICENSE', 'THIRD_PARTY_NOTICES.md', 'THIRD_PARTY_LICENSES.md', 'CHANGELOG.md', 'README.txt',
    'LICENSES/Apache-2.0-bc7e.txt', 'LICENSES/ISPCTextureCompressor-license.txt', 'LICENSES/bc7enc_rdo-LICENSE.txt',
    'targets/classic-skyrim.toml'

# The required entries missing from $zip. The comparison is case-sensitive: the ZIP is read on case-sensitive systems too.
function Get-MissingEntries([string]$zip, [string]$name) {
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $archive = [System.IO.Compression.ZipFile]::OpenRead($zip)
    try { $entries = @($archive.Entries | ForEach-Object { $_.FullName.Replace('\', '/') }) } finally { $archive.Dispose() }
    @($required | Where-Object { $entries -cnotcontains "$name/$_" } | ForEach-Object { "$name/$_" })
}

# tools/package-release.tests.ps1 drives the check on scratch ZIPs; nothing is built or written.
if ($CheckZip) {
    $missing = Get-MissingEntries $CheckZip ([IO.Path]::GetFileName($CheckZip) -replace '-win-x64\.zip$', '')
    $missing
    exit ($missing ? 1 : 0)
}

if (-not $AllowDirty -and (git status --porcelain)) {
    throw 'git tree is dirty; commit or pass -AllowDirty'
}
$m = [regex]::Match((Get-Content Cargo.toml -Raw -Encoding utf8),'(?ms)\[workspace\.package\].*?^version\s*=\s*"([^"]+)"')
if (-not $m.Success) { throw 'no workspace version in Cargo.toml' }
$version = $m.Groups[1].Value
if ($Suffix) { $version = "$version-$Suffix" }

if (-not $TargetDir) { $TargetDir = Join-Path $root 'target\x86_64-pc-windows-msvc\release' }
if (-not $NoBuild) {
    cargo build --release -p sdc-gui -p sdc
    if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }
    if ($env:CARGO_TARGET_DIR) { $TargetDir = Join-Path $env:CARGO_TARGET_DIR 'x86_64-pc-windows-msvc\release' }
}

$name = "Tessalith-$version"
$dist = Join-Path $root 'dist'
$stage = Join-Path $dist $name
$zip = Join-Path $dist "$name-win-x64.zip"
Remove-Item -Recurse -Force $stage, $zip -ErrorAction SilentlyContinue
New-Item -ItemType Directory $stage | Out-Null

foreach ($exe in 'tessalith.exe', 'sdc.exe') {
    $src = Join-Path $TargetDir $exe
    if (-not (Test-Path $src)) { throw "missing $src" }
    Copy-Item $src $stage
}
foreach ($f in 'LICENSE', 'THIRD_PARTY_NOTICES.md', 'THIRD_PARTY_LICENSES.md', 'CHANGELOG.md') {
    Copy-Item (Join-Path $root $f) $stage
}
Copy-Item (Join-Path $root 'LICENSES') (Join-Path $stage 'LICENSES') -Recurse
Copy-Item (Join-Path $dist 'README.txt') (Join-Path $stage 'README.txt')
# Extracting over an installation must leave every other target alone.
New-Item -ItemType Directory (Join-Path $stage 'targets') | Out-Null
Copy-Item (Join-Path $root 'targets/classic-skyrim.toml') (Join-Path $stage 'targets/classic-skyrim.toml')

Compress-Archive -Path $stage -DestinationPath $zip

# The notices travel with the binaries: read the finished ZIP, not the stage folder, before any checksum is written.
$missing = Get-MissingEntries $zip $name
if ($missing) {
    Remove-Item -Force $zip
    throw "release ZIP is missing required entries: $($missing -join ', ')"
}

$sums = foreach ($f in $zip, (Join-Path $stage 'tessalith.exe'), (Join-Path $stage 'sdc.exe')) {
    $h = (Get-FileHash $f -Algorithm SHA256).Hash.ToLower()
    "$h  $(Split-Path -Leaf $f)"
}
$sums | Set-Content (Join-Path $dist 'SHA256SUMS.txt') -Encoding ascii
$sums
