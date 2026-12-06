# Checks tools/regen-ispc.ps1 against damaged copies of vendor/ispc-objs. Needs ISPC 1.32.0 (-Ispc), so it is not wired
# into ci.yml or gate.ps1. The script runs from a scratch repo layout; the committed vendor tree is never written.
# Usage: pwsh -File tools/regen-ispc.tests.ps1 -Ispc <path to ispc.exe>
param([Parameter(Mandatory)][string]$Ispc)
$ErrorActionPreference = "Stop"
$repo = (Resolve-Path "$PSScriptRoot\..").Path
$root = Join-Path ([IO.Path]::GetTempPath()) ("regen-ispc-tests-" + [guid]::NewGuid())
$fail = 0

function New-Layout([string]$name) {
  $dir = Join-Path $root $name
  New-Item -ItemType Directory "$dir\tools", "$dir\crates\encoders-sys" | Out-Null
  Copy-Item "$repo\tools\regen-ispc.ps1" "$dir\tools\"
  Copy-Item "$repo\crates\encoders-sys\vendor" "$dir\crates\encoders-sys\vendor" -Recurse
  $dir
}

function Run-Script([string]$dir, [switch]$Update) {
  $args2 = @("-NoProfile", "-File", "$dir\tools\regen-ispc.ps1", "-Ispc", $Ispc)
  if ($Update) { $args2 += "-Update" }
  $out = & pwsh @args2 2>&1 | Out-String
  [pscustomobject]@{ Code = $LASTEXITCODE; Out = $out }
}

function Check([string]$what, [bool]$ok, $r) {
  if ($ok) { "PASS $what" } else { $script:fail++; "FAIL $what (exit $($r.Code))"; $r.Out }
}

try {
  $base = New-Layout "base"
  $r = Run-Script $base
  Check "unmodified vendor tree verifies" ($r.Code -eq 0 -and ([regex]::Matches($r.Out, "MATCH")).Count -eq 5) $r

  foreach ($mode in "verify", "update") {
    $case = New-Layout "case-$mode"
    $objs = "$case\crates\encoders-sys\vendor\ispc-objs\combined"
    Rename-Item "$objs\encoders_sse2.obj" "tmp.obj"
    Rename-Item "$objs\tmp.obj" "ENCODERS_SSE2.OBJ"
    $r = Run-Script $case -Update:($mode -eq "update")
    Check "wrong-case artifact fails $mode with EXTRA and MISSING" ($r.Code -ne 0 -and $r.Out -match "EXTRA\s+combined/ENCODERS_SSE2.OBJ" -and $r.Out -match "MISSING\s+combined/encoders_sse2.obj") $r
    $names = (Get-ChildItem $objs).Name
    Check "wrong-case artifact is left alone by $mode" ($names -ccontains "ENCODERS_SSE2.OBJ" -and $names -cnotcontains "encoders_sse2.obj") $r

    $dir = New-Layout "dir-$mode"
    $objs = "$dir\crates\encoders-sys\vendor\ispc-objs\combined"
    Remove-Item "$objs\encoders_ispc.h"
    New-Item -ItemType Directory "$objs\encoders_ispc.h" | Out-Null
    $r = Run-Script $dir -Update:($mode -eq "update")
    Check "directory at an artifact path fails $mode" ($r.Code -ne 0) $r
    Check "directory at an artifact path is left alone by $mode" ((Get-ChildItem "$objs\encoders_ispc.h" -Force).Count -eq 0) $r

    $root2 = New-Layout "root-$mode"
    $vend = "$root2\crates\encoders-sys\vendor"
    Rename-Item "$vend\ispc-objs" "tmp-objs"
    Rename-Item "$vend\tmp-objs" "ISPC-OBJS"
    $r = Run-Script $root2 -Update:($mode -eq "update")
    Check "wrong-case ispc-objs directory fails $mode" ($r.Code -ne 0 -and $r.Out -match "EXTRA\s+ISPC-OBJS") $r
    Check "wrong-case ispc-objs directory is left alone by $mode" ((Get-ChildItem $vend -Directory).Name -ccontains "ISPC-OBJS") $r
  }
}
finally { Remove-Item -Recurse -Force $root -ErrorAction SilentlyContinue }
if ($fail) { "$fail check(s) failed"; exit 1 }
"all checks passed"
# The last child process fails on purpose; without this the Actions pwsh wrapper returns its exit code.
exit 0
