# Rebuilds the ISPC objects into a temp dir and compares SHA-256 with the vendored objects. One compiler:
# ISPC 1.32.0 (-Ispc) builds every vendored file (owner decision, release 3.2). 1.32.0 also fixes ISPC issue 3891,
# an AVX-512 miscompile in 1.31.0, so one compiler serves all three targets. -Update copies the new objects and
# main headers into vendor/ispc-objs (then run tools/hash-vendor.ps1). -Ispc512 is gone: it stays as a parameter
# only so that an old command line fails with a message instead of binding to nothing.
#
# Targets: sse2, avx2 and avx512skx-x16 (`--target=sse2,avx2,avx512skx-x16`): each source gives one dispatcher
# object, one object per target and the main header, the ten files in $artifacts. A build that does not produce all
# ten fails before any comparison or -Update copy (ISPC's per-target headers are not vendored and are ignored). In
# verify mode a vendored file of the ten that is absent is reported as MISSING, and any other file under
# vendor/ispc-objs as EXTRA; both count as differences. -Update never deletes a vendored file and refuses while an EXTRA one exists: remove it
# with `git rm` first.
#
# kernel.ispc is built with -DSDC_BC6H_ONLY (ISPC TC patch 0003). The fork removed the guarded non-BC6H encoders, so
# no line of the source reads it; the flag stays until the two kernels are combined into one compile unit.
# bc7e.ispc does not get the define.
#
# Reproducibility: ISPC embeds the source path it was given, so it is always run with the working
# directory at the repo root and a repo-relative source path, with the target pinned explicitly
# (--arch=x86-64 --target-os=windows). The generated header's line 2 (the output path, which is a
# temp dir) is normalised to the bare file name before hashing and vendoring.
param(
  [string]$Ispc = "ispc.exe",
  # removed: passing it is an error
  [string]$Ispc512 = "",
  [string]$Bc7eSource = "$PSScriptRoot\..\crates\encoders-sys\vendor\bc7e\bc7e.ispc",
  [switch]$Update,
  # with -Update: replace only the bc7e objects (leave the ISPC TC objects untouched)
  [switch]$Bc7eOnly
)
$ErrorActionPreference = "Stop"
$repo = (Resolve-Path "$PSScriptRoot\..").Path
$vendor = Join-Path $repo "crates\encoders-sys\vendor"
if ($PSBoundParameters.ContainsKey('Ispc512')) { throw "ISPC 1.32.0 builds every object now: pass it as -Ispc and drop -Ispc512" }
if (-not (Get-Command $Ispc -ErrorAction SilentlyContinue)) { throw "ISPC 1.32.0 not found as '$Ispc'; pass -Ispc <path to ispc.exe>" }
$ver = & $Ispc --version | Out-String
if ($ver -notmatch "1\.32\.0") { throw "ISPC 1.32.0 required as -Ispc; got: $ver" }

# Repo-relative, forward-slash source path (absolute only if the source lives outside the repo).
function Get-SourceArg([string]$path) {
  $full = (Resolve-Path $path).Path
  if ($full.StartsWith($repo + "\", [StringComparison]::OrdinalIgnoreCase)) { $full = $full.Substring($repo.Length + 1) }
  return $full.Replace([string][char]92, "/")
}

# Rewrites header line 2 ("// <output path>") to "// <file name>" so the header does not depend on the temp dir.
function Normalize-Header([string]$path) {
  $lines = [IO.File]::ReadAllLines($path)
  if ($lines.Length -gt 1 -and $lines[1] -match '^// .*[/\\]') { $lines[1] = "// " + [IO.Path]::GetFileName($path) }
  [IO.File]::WriteAllLines($path, $lines, (New-Object Text.UTF8Encoding($false)))
}

# Builds both sources into $out\bc7e and $out\ispctc.
function Build-Objects([string]$exe, [string]$out) {
  New-Item -ItemType Directory "$out\bc7e", "$out\ispctc" | Out-Null
  Push-Location $repo
  try {
    $common = @("-O2", "--arch=x86-64", "--target-os=windows", "--target=sse2,avx2,avx512skx-x16", "--opt=fast-math")
    # ISPC prints hundreds of compiler warnings for these two vendored sources; show them only on failure.
    $log = & $exe @common "--opt=disable-assertions" (Get-SourceArg $Bc7eSource) -o "$out\bc7e\bc7e.obj" -h "$out\bc7e\bc7e_ispc.h" 2>&1
    if ($LASTEXITCODE) { $log; throw "ispc failed on $Bc7eSource" }
    $log = & $exe @common "-DSDC_BC6H_ONLY" (Get-SourceArg "$vendor\ispctc\kernel.ispc") -o "$out\ispctc\kernel.obj" -h "$out\ispctc\kernel_ispc.h" 2>&1
    if ($LASTEXITCODE) { $log; throw "ispc failed on kernel.ispc" }
  }
  finally { Pop-Location }
  Normalize-Header "$out\bc7e\bc7e_ispc.h"
  Normalize-Header "$out\ispctc\kernel_ispc.h"
}

$artifacts = @(
  "bc7e/bc7e.obj", "bc7e/bc7e_sse2.obj", "bc7e/bc7e_avx2.obj", "bc7e/bc7e_avx512skx.obj", "bc7e/bc7e_ispc.h",
  "ispctc/kernel.obj", "ispctc/kernel_sse2.obj", "ispctc/kernel_avx2.obj", "ispctc/kernel_avx512skx.obj", "ispctc/kernel_ispc.h"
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
foreach ($a in $artifacts) {
  $old = "$vendor\ispc-objs\$a"
  if (-not (Test-Path -LiteralPath $old -PathType Leaf)) { $state = "MISSING" }
  elseif ((Get-FileHash -LiteralPath $old).Hash -eq (Get-FileHash -LiteralPath "$tmp\$a").Hash) { $state = "MATCH" }
  else { $state = "DIFF" }
  if ($state -ne "MATCH") { $diff++ }
  "{0,-7} {1}" -f $state, $a
}
# Any other vendored file (a dropped target's object, a stray header) is a difference too, so a stale one cannot hide.
foreach ($v in Get-ChildItem "$vendor\ispc-objs" -Recurse -File -Force) {
  $rel = $v.FullName.Substring("$vendor\ispc-objs\".Length).Replace([string][char]92, "/")
  if ($rel -notin $artifacts) { $diff++; $extra++; "{0,-7} {1}" -f "EXTRA", $rel }
}
if ($Update -and $extra) {
  Remove-Item -Recurse -Force $tmp
  Write-Error "vendor/ispc-objs holds $extra file(s) outside the ten artifacts (EXTRA above); nothing was copied. Remove them with git rm, then rerun -Update."
  exit 1
}
if ($Update) {
  foreach ($a in $artifacts) {
    if ($Bc7eOnly -and -not $a.StartsWith("bc7e/")) { continue }
    Copy-Item -LiteralPath "$tmp\$a" -Destination "$vendor\ispc-objs\$a" -Force
  }
  "Updated vendor/ispc-objs. Now run tools/hash-vendor.ps1."
}
Remove-Item -Recurse -Force $tmp
exit $(if ($Update) { 0 } else { $diff })
