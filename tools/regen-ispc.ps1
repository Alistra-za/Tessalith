# Rebuilds the ISPC objects into a temp dir and compares SHA-256 with the vendored objects. One compiler:
# ISPC 1.32.0 (-Ispc) builds every vendored file (owner decision, release 3.2). 1.32.0 also fixes ISPC issue 3891,
# an AVX-512 miscompile in 1.31.0, so one compiler serves all three targets. -Update copies the new objects and
# the main header into vendor/ispc-objs/combined (then run tools/hash-vendor.ps1). -Ispc512, -Bc7eOnly and
# -Bc7eSource are gone: they stay as parameters only so that an old command line fails with a message instead of
# binding to nothing (or, for -Bc7eOnly, updating every file).
#
# One compile unit: vendor/bc7e/bc7e.ispc includes vendor/ispctc/kernel.ispc at its end, so one ISPC call builds both
# kernels. Edit the two sources in place; there is no other source to point the script at. bc7e scopes its asserts to
# a no-op inside that file, so the call keeps assertions on (the Intel kernel's asserts stay live) and passes no define.
#
# Targets: sse2, avx2 and avx512skx-x16 (`--target=sse2,avx2,avx512skx-x16`): the call gives one dispatcher object,
# one object per target and the main header, the five files in $artifacts. A build that does not produce all five
# fails before any comparison or -Update copy (ISPC's per-target headers are not vendored and are ignored). In verify
# mode a vendored file of the five that is absent is reported as MISSING, and any other file under vendor/ispc-objs as
# EXTRA; both count as differences. -Update never deletes a vendored file and refuses while an EXTRA one exists:
# remove it with `git rm` first.
#
# Reproducibility: ISPC embeds the source path it was given, so it is always run with the working
# directory at the repo root and a repo-relative source path, with the target pinned explicitly
# (--arch=x86-64 --target-os=windows). The generated header's line 2 (the output path, which is a
# temp dir) is normalised to the bare file name before hashing and vendoring.
param(
  [string]$Ispc = "ispc.exe",
  # removed: passing any of these is an error
  [string]$Ispc512 = "",
  [string]$Bc7eSource = "",
  [switch]$Bc7eOnly,
  [switch]$Update
)
$ErrorActionPreference = "Stop"
$repo = (Resolve-Path "$PSScriptRoot\..").Path
$vendor = Join-Path $repo "crates\encoders-sys\vendor"
if ($PSBoundParameters.ContainsKey('Ispc512')) { throw "ISPC 1.32.0 builds every object now: pass it as -Ispc and drop -Ispc512" }
if ($PSBoundParameters.ContainsKey('Bc7eSource') -or $PSBoundParameters.ContainsKey('Bc7eOnly')) {
  throw "bc7e and the Intel kernel are one compile unit now: edit vendor/bc7e/bc7e.ispc and vendor/ispctc/kernel.ispc in place and drop -Bc7eSource and -Bc7eOnly"
}
if (-not (Get-Command $Ispc -ErrorAction SilentlyContinue)) { throw "ISPC 1.32.0 not found as '$Ispc'; pass -Ispc <path to ispc.exe>" }
$ver = & $Ispc --version | Out-String
if ($ver -notmatch "1\.32\.0") { throw "ISPC 1.32.0 required as -Ispc; got: $ver" }

# Rewrites header line 2 ("// <output path>") to "// <file name>" so the header does not depend on the temp dir.
function Normalize-Header([string]$path) {
  $lines = [IO.File]::ReadAllLines($path)
  if ($lines.Length -gt 1 -and $lines[1] -match '^// .*[/\\]') { $lines[1] = "// " + [IO.Path]::GetFileName($path) }
  [IO.File]::WriteAllLines($path, $lines, (New-Object Text.UTF8Encoding($false)))
}

function Build-Objects([string]$exe, [string]$out) {
  New-Item -ItemType Directory "$out\combined" | Out-Null
  Push-Location $repo
  try {
    $common = @("-O2", "--arch=x86-64", "--target-os=windows", "--target=sse2,avx2,avx512skx-x16", "--opt=fast-math")
    # ISPC prints hundreds of compiler warnings for the vendored sources; show them only on failure.
    $log = & $exe @common "crates/encoders-sys/vendor/bc7e/bc7e.ispc" -o "$out\combined\encoders.obj" -h "$out\combined\encoders_ispc.h" 2>&1
    if ($LASTEXITCODE) { $log; throw "ispc failed on crates/encoders-sys/vendor/bc7e/bc7e.ispc" }
  }
  finally { Pop-Location }
  if (Test-Path -LiteralPath "$out\combined\encoders_ispc.h") { Normalize-Header "$out\combined\encoders_ispc.h" }
}

$artifacts = @(
  "combined/encoders.obj", "combined/encoders_sse2.obj", "combined/encoders_avx2.obj",
  "combined/encoders_avx512skx.obj", "combined/encoders_ispc.h"
)

$tmp = Join-Path ([IO.Path]::GetTempPath()) ("sdc-ispc-" + [guid]::NewGuid())
Build-Objects $Ispc $tmp

$notBuilt = @($artifacts | Where-Object { -not (Test-Path -LiteralPath "$tmp\$_" -PathType Leaf) })
if ($notBuilt) {
  Remove-Item -Recurse -Force $tmp
  throw "ISPC did not produce $($notBuilt -join ', '); nothing was compared or copied"
}

$diff = 0
$extra = 0
# Windows resolves a path case-insensitively, but vendor_manifest and the Linux build need the exact spelling, so the
# files on disk are listed with their real names and compared with -c operators. A directory on an artifact path
# would take the copy as a child, so it counts as EXTRA too.
$present = @()
$dirOnArtifact = @()
# The walk below strips the root by length, so a differently spelled ispc-objs directory would pass unseen; its
# on-disk name is read from vendor\ instead.
$badRoot = @(Get-ChildItem $vendor -Directory -Force | Where-Object { $_.Name -ieq "ispc-objs" -and $_.Name -cne "ispc-objs" })
if (Test-Path -LiteralPath "$vendor\ispc-objs") {
  foreach ($v in Get-ChildItem "$vendor\ispc-objs" -Recurse -Force) {
    $rel = $v.FullName.Substring("$vendor\ispc-objs\".Length).Replace([string][char]92, "/")
    if ($v.PSIsContainer) { if ($rel -cin $artifacts) { $dirOnArtifact += $rel } }
    else { $present += $rel }
  }
}
foreach ($a in $artifacts) {
  $old = "$vendor\ispc-objs\$a"
  if ($a -cin $dirOnArtifact) { $state = "MISSING" }
  elseif ($a -cnotin $present) { $state = "MISSING" }
  elseif ((Get-FileHash -LiteralPath $old).Hash -eq (Get-FileHash -LiteralPath "$tmp\$a").Hash) { $state = "MATCH" }
  else { $state = "DIFF" }
  if ($state -ne "MATCH") { $diff++ }
  "{0,-7} {1}" -f $state, $a
}
# Any other vendored file (a dropped target's object, a stray header) is a difference too, so a stale one cannot hide.
foreach ($rel in $present) {
  if ($rel -cnotin $artifacts) { $diff++; $extra++; "{0,-7} {1}" -f "EXTRA", $rel }
}
foreach ($rel in $dirOnArtifact) { $diff++; $extra++; "{0,-7} {1} (a directory)" -f "EXTRA", $rel }
foreach ($d in $badRoot) { $diff++; $extra++; "{0,-7} {1} (the directory must be spelled ispc-objs)" -f "EXTRA", $d.Name }
if ($Update -and $extra) {
  Remove-Item -Recurse -Force $tmp
  Write-Error "vendor/ispc-objs holds $extra file(s) that are not the five artifacts at their exact paths (EXTRA above); nothing was copied. Remove them with git rm, then rerun -Update."
  exit 1
}
if ($Update) {
  New-Item -ItemType Directory -Force "$vendor\ispc-objs\combined" | Out-Null
  foreach ($a in $artifacts) {
    Copy-Item -LiteralPath "$tmp\$a" -Destination "$vendor\ispc-objs\$a" -Force
  }
  "Updated vendor/ispc-objs. Now run tools/hash-vendor.ps1."
}
Remove-Item -Recurse -Force $tmp
exit $(if ($Update) { 0 } else { $diff })
