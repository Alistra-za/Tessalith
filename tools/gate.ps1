#Requires -Version 7
<#
.SYNOPSIS
  Runs the full gate on the current checkout and prints PASS or FAIL per step.
.DESCRIPTION
  Each step's output goes to <Out>\<step>.txt, ending in "exit N". Exits 1 if a step fails, 2 if it didn't start.
  <Out>\progress.txt gets one line per event (start, PASS or FAIL, skipped, final gate result), so a long run shows
  which step is running. The step logs fill as a step runs (measured through Step: a native child's stdout and stderr
  lines were readable with Get-Content while the step was still going). A 0-byte size seen on a long run was not
  reproduced; read a log's content, not its size, to see how far a step has got.
  Set CARGO_TARGET_DIR first (CLAUDE.md, Disk). A failed fmt, clippy or render3d-alone step skips the tests, which take about an hour.
  Test builds encode on AVX2 at most; the avx512 step re-runs the ISPC pins (level_identity, bc6h, target) and the BC6H
  refine parity (bc6h_refine) with SDC_TEST_AVX512=1, so on an AVX-512 CPU they check the AVX-512 path too. The script clears SDC_TEST_AVX512 in the
  process that runs it, so run it in a child shell if the caller's value matters.
.EXAMPLE
  tools\gate.ps1 -Out .claude\scratch\gate
#>
param([Parameter(Mandatory)][string]$Out)

$top = git rev-parse --show-toplevel
if ($LASTEXITCODE) { 'Stopped: not inside a git checkout.'; exit 2 }
$target = [IO.Path]::GetFullPath($(if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { $top }))
$freeGb = [int]([IO.DriveInfo]::new($target.Substring(0, 1)).AvailableFreeSpace / 1GB)
if ($freeGb -lt 20) { "Stopped: $freeGb GB free on the build drive (CLAUDE.md, Disk)."; exit 2 }
if (-not $env:CARGO_BUILD_JOBS) { $env:CARGO_BUILD_JOBS = 4 }

New-Item -ItemType Directory -Force $Out | Out-Null
$logs = 'progress', 'fmt', 'clippy-all', 'clippy', 'render3d-alone', 'physics-clippy', 'test', 'physics', 'physics-window', 'avx512', 'render', 'doc-dupes', 'doc-lint', 'index-lint', 'decisions-archive', 'doc-markers'
foreach ($name in $logs + @(Get-ChildItem -LiteralPath "$top/tools" -Filter '*.tests.ps1' -File | ForEach-Object { "selftest-$($_.BaseName)" })) {
    $path = Join-Path $Out "$name.txt"
    if (Test-Path -LiteralPath $path -PathType Leaf) { Remove-Item -LiteralPath $path }
}

$progress = Join-Path $Out 'progress.txt'
function Note([string]$Text) { "$(Get-Date -Format HH:mm:ss) $Text" >> $progress }
$failed = $false
function Step([string]$Name, [scriptblock]$Run) {
    $log = Join-Path $Out "$Name.txt"
    Note "start $Name"
    & $Run *> $log
    $code = $LASTEXITCODE
    "exit $code" >> $log
    if ($code) { $script:failed = $true; Note "$Name FAIL (exit $code)"; "$Name FAIL, see $log" } else { Note "$Name PASS"; "$Name PASS" }
}

# Every step but avx512 runs capped at AVX2, whatever the caller's shell holds.
Remove-Item Env:SDC_TEST_AVX512 -ErrorAction Ignore

Step fmt { cargo fmt --all --check }
Step clippy-all { cargo clippy --offline --workspace --all-targets -- -D warnings }
Step clippy { cargo clippy --offline --workspace -- -D warnings }
Step render3d-alone { cargo check --offline -p render3d }
Step physics-clippy { cargo clippy --offline -p smp-sim -p sdc-gui --all-targets --features sdc-gui/physics -- -D warnings }
if ($failed) {
    'Tests skipped: fix fmt, clippy and the render3d check first.'
    foreach ($s in 'test', 'physics', 'physics-window', 'avx512', 'render') { Note "$s skipped (an earlier step failed)" }
} else {
    Step test { cargo test --offline --workspace --no-fail-fast -- --skip render_ --skip render:: --test-threads=4 }
    Step physics { cargo test --offline -p smp-sim --features native }
    Step physics-window { cargo test --offline -p sdc-gui --features physics --test it physics:: }
    Step avx512 {
        $env:SDC_TEST_AVX512 = '1'
        try { cargo test --offline -p encoders-sys -p sdc --test level_identity --test bc6h --test target --test bc6h_refine }
        finally { Remove-Item Env:SDC_TEST_AVX512 }
    }
    Step render { cargo test --offline --workspace --no-fail-fast -- render_ render:: --test-threads=1 }
}
Step doc-dupes { py -3.13 -I "$top/tools/doc-dupes.py" --root $top }
Step doc-lint { py -3.13 -I "$top/tools/doc-lint.py" --root $top }
Step index-lint { py -3.13 -I "$top/tools/index-lint.py" --root $top }
Step decisions-archive { py -3.13 -I -B -X utf8 "$top/tools/decisions-archive.py" --check --base origin/main --root $top }
Step doc-markers { pwsh -NoProfile -File "$top/tools/doc-markers.ps1" -Root $top }
# Every tools/*.tests.ps1 runs the way the GitHub Actions pwsh shell runs a step: dot-sourced in a fresh pwsh, then
# `exit $LASTEXITCODE` when the variable exists. `pwsh -File` would pass a script whose last command leaves a nonzero
# $LASTEXITCODE (no final `exit 0`), which fails CI. A self-test that needs a tool this gate does not carry is listed in
# $needsTools and skipped: regen-ispc.tests.ps1 needs ISPC 1.32.0 (-Ispc), so it is not run here and not in ci.yml.
$needsTools = 'regen-ispc.tests.ps1'
foreach ($t in Get-ChildItem -LiteralPath "$top/tools" -Filter '*.tests.ps1' -File | Sort-Object Name) {
    if ($t.Name -in $needsTools) { Note "$($t.BaseName) skipped (needs a tool this gate does not carry)"; continue } # case-insensitive: file names on Windows
    $ci = ". '$($t.FullName.Replace("'", "''"))'; if ((Test-Path -LiteralPath variable:\LASTEXITCODE)) { exit `$LASTEXITCODE }"
    Step "selftest-$($t.BaseName)" { pwsh -NoProfile -Command $ci }.GetNewClosure()
}
Note "gate $(if ($failed) { 'FAIL' } else { 'PASS' })"
exit $(if ($failed) { 1 } else { 0 })
