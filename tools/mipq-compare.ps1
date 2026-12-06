<#
.SYNOPSIS
  Mip quality comparison run (phase 1): converts one corpus under several configurations, scores them against each
  other and writes the comparison summary. NOTHING IN THIS SCRIPT DELETES, EMPTIES, MOVES OR OVERWRITES A FILE OR
  FOLDER: -RunRoot must not exist and every file the script writes is new.

.DESCRIPTION
  tools\mipq-compare.ps1 -Sdc <sdc.exe> -Scorer <engine lib test exe> -Corpus <folder> -Configs <json> -RunRoot <new folder>
      [-BaseSet <string[]>] [-Baseline <name>] [-CorpusJson <path>] [-Ssim2 <exe>] [-Guards <guards.json> -RunType <colour|cutout>]
      [-Summary <profile-summary.py>] [-DryRun]

  -Sdc        the release sdc.exe.
  -Scorer     the engine library's test executable (cargo test -p engine --lib --release --no-run prints its path).
  -Corpus     the source folder every configuration converts (recursively, --accept-suggestions high).
  -Configs    a JSON file: [{"name": "...", "set": ["k=v", ...]}]. A name is 1 to 32 characters of a-z, 0-9, '_' or '-',
              and not "ref" (the engine's rule for a configuration name).
  -BaseSet    --set values passed to every configuration, before its own.
  -Baseline   the configuration the others are compared with (default: the first one).
  -CorpusJson the corpus file naming the scored entries (class and source per output); without it every baseline job is scored.
  -Ssim2      ssim2.exe: its scores fill the SSIMULACRA2 columns; without it they are null.
  -Guards     the decision rule as data; adds verdicts.json and a verdict table to the summary. The file is copied to
              guards.json in RunRoot before the first convert and its SHA-256 recorded in guards.sha256; the summary reads
              the copy and stops when its hash differs.
  -RunType    colour or cutout, required with -Guards. The summary checks the rule against this run: every configuration of
              -Configs but the baseline must be named by a guard, and a colour run needs its part B comparisons (an
              unmet part is "insufficient").
  -Summary    profile-summary.py (default: beside this script).
  -DryRun     prints the commands and the environment each would run with, creates nothing.

  Layout of RunRoot: appdata\ (empty; the children's APPDATA), logs\ (convert-<name>.txt, score.txt), out\<name>\,
  configs.json, report.json, work\, summary\, and with -Guards guards.json and guards.sha256.

  Every child (the converts, the scorer and the summary) runs with APPDATA pointed at appdata\ so that no user config or
  preset is read; the environment is set just before each call and restored in a finally block, because a child inherits
  the session's environment. The scorer's own variables are all set by this script: an option left out clears its variable
  (SDC_MIPQ_BASELINE, SDC_MIPQ_CORPUS_JSON, SDC_SSIM2, and any other SDC_MIPQ_* the session holds) for that child, so a
  value left in the session cannot choose the measurement. The scorer also gets SDC_TEST_AVX512=1: a test build caps ISPC
  at AVX2 unless it is set, while the release sdc.exe dispatches AVX-512 on a capable CPU, so without it the scorer's
  rebuild self-check of a BC7 or BC6H level would differ from the exe's bytes.
  A convert exit of 0, 1 (a partial batch) or 4 (a validation failure) continues, because outputs are written under all
  three and the scorer scores only the corpus file's entries; 2 or 3 stops the script and names the log. This holds
  whatever $PSNativeCommandUseErrorActionPreference the caller has: the script turns it off for its own native calls.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Sdc,
    [Parameter(Mandatory)][string]$Scorer,
    [Parameter(Mandatory)][string]$Corpus,
    [Parameter(Mandatory)][string]$Configs,
    [Parameter(Mandatory)][string]$RunRoot,
    [string[]]$BaseSet = @(),
    [string]$Baseline,
    [string]$CorpusJson,
    [string]$Ssim2,
    [string]$Guards,
    [ValidateSet('colour', 'cutout')][string]$RunType,
    [string]$Summary = (Join-Path $PSScriptRoot 'profile-summary.py'),
    [switch]$DryRun
)
$ErrorActionPreference = 'Stop'
# A native exit code is read below, not raised by the caller's preference (with it on, 1 and 4 would stop the script
# and 2 and 3 would skip the error that names the log). This is the script's own scope: the caller's value is untouched.
$PSNativeCommandUseErrorActionPreference = $false

function Invoke-WithEnv {
    # Runs $Body with $Vars set in the process environment (a $null value clears the variable for the call); the old
    # values (or their absence) come back in finally.
    param([System.Collections.IDictionary]$Vars, [scriptblock]$Body)
    $old = @{}
    try {
        foreach ($k in $Vars.Keys) {
            $old[$k] = [Environment]::GetEnvironmentVariable($k, 'Process')   # $null when it was not set
            if ($null -eq $Vars[$k]) { Remove-Item -LiteralPath "Env:$k" -ErrorAction SilentlyContinue }
            else { Set-Item -LiteralPath "Env:$k" -Value ([string]$Vars[$k]) }
        }
        & $Body
    }
    finally {
        foreach ($k in $old.Keys) {
            if ($null -eq $old[$k]) { Remove-Item -LiteralPath "Env:$k" -ErrorAction SilentlyContinue }
            else { Set-Item -LiteralPath "Env:$k" -Value $old[$k] }
        }
    }
}

function Show-Command([string]$Label, [string]$Exe, [string[]]$CmdArgs, [System.Collections.IDictionary]$Vars) {
    Write-Output ("{0}: {1} {2}" -f $Label, $Exe, ($CmdArgs -join ' '))
    foreach ($k in ($Vars.Keys | Sort-Object)) {
        Write-Output ("  env {0}={1}" -f $k, $(if ($null -eq $Vars[$k]) { '<cleared>' } else { $Vars[$k] }))
    }
}

foreach ($f in @($Sdc, $Scorer, $Configs, $Summary)) { if (-not (Test-Path -LiteralPath $f -PathType Leaf)) { throw "missing file: $f" } }
if (-not (Test-Path -LiteralPath $Corpus -PathType Container)) { throw "missing folder: $Corpus" }
foreach ($f in @($CorpusJson, $Ssim2, $Guards)) { if ($f -and -not (Test-Path -LiteralPath $f -PathType Leaf)) { throw "missing file: $f" } }
# A relative -Guards is read against PowerShell's location; .NET calls resolve against the process directory, which
# differs after Push-Location. One full path, taken here, serves the hash and the copy.
if ($Guards) { $Guards = (Resolve-Path -LiteralPath $Guards).ProviderPath }
if ($Guards -and -not $RunType) { throw '-Guards needs -RunType colour or cutout' }
if ($RunType -and -not $Guards) { throw '-RunType needs -Guards' }
$Configs = (Resolve-Path -LiteralPath $Configs).ProviderPath
$RunRoot = [IO.Path]::GetFullPath($RunRoot)
if (Test-Path -LiteralPath $RunRoot) { throw "RunRoot exists (this script never overwrites): $RunRoot" }

$cfgs = @(Get-Content -LiteralPath $Configs -Raw -Encoding utf8 | ConvertFrom-Json)
if ($cfgs.Count -eq 0) { throw "no configurations in $Configs" }
$names = @($cfgs | ForEach-Object { $_.name })
# The engine's rule for a configuration name: ASCII a-z, 0-9, '_' and '-', 1 to 32 characters (-cmatch: case counts;
# \z, not $, which also matches before a final newline), and not 'ref', the reference folder.
foreach ($n in $names) { if ($n -isnot [string] -or $n -cnotmatch '^[a-z0-9_-]{1,32}\z' -or $n -ceq 'ref') { throw "bad configuration name: '$n'" } }
if (@($names | Sort-Object -Unique).Count -ne $names.Count) { throw "duplicate configuration name in $Configs" }
if ($Baseline) {
    if ($names -cnotcontains $Baseline) { throw "baseline $Baseline is not a configuration" }
    $Baseline = @($names | Where-Object { $_ -eq $Baseline })[0]   # the configuration's own spelling, whatever case was typed
}

$appdata = Join-Path $RunRoot 'appdata'
$logs = Join-Path $RunRoot 'logs'
$report = Join-Path $RunRoot 'report.json'
$work = Join-Path $RunRoot 'work'
$summaryOut = Join-Path $RunRoot 'summary'
$configsOut = Join-Path $RunRoot 'configs.json'

$convertPlans = foreach ($c in $cfgs) {
    $out = Join-Path $RunRoot "out\$($c.name)"
    $sets = @($BaseSet) + @($c.set) | Where-Object { $_ }
    $cmdArgs = @('convert', $Corpus, '-o', $out, '--recursive', '--accept-suggestions', 'high')
    foreach ($s in $sets) { $cmdArgs += @('--set', $s) }
    [pscustomobject]@{ Name = $c.name; Out = $out; Sets = $sets; Args = $cmdArgs; Log = (Join-Path $logs "convert-$($c.name).txt") }
}

$scoreVars = [ordered]@{
    APPDATA = $appdata; SDC_MIPQ_INPUT = $Corpus; SDC_MIPQ_CONFIGS = $configsOut; SDC_MIPQ_REPORT = $report
    SDC_MIPQ_WORK = $work; SDC_TEST_AVX512 = '1'
}
if ($Baseline) { $scoreVars['SDC_MIPQ_BASELINE'] = $Baseline }
if ($CorpusJson) { $scoreVars['SDC_MIPQ_CORPUS_JSON'] = $CorpusJson }
if ($Ssim2) { $scoreVars['SDC_SSIM2'] = $Ssim2 }
# Every other scorer variable the session holds is cleared for the call: an option left out must not be answered by the
# environment (SDC_MIPQ_BASELINE, SDC_MIPQ_CORPUS_JSON, SDC_SSIM2 and any SDC_MIPQ_* besides).
foreach ($name in @('SDC_MIPQ_BASELINE', 'SDC_MIPQ_CORPUS_JSON', 'SDC_SSIM2') + @(Get-ChildItem Env: | Where-Object { $_.Name -like 'SDC_MIPQ_*' } | ForEach-Object { $_.Name })) {
    if (-not $scoreVars.Contains($name)) { $scoreVars[$name] = $null }
}
$scoreArgs = @('--exact', 'mip_compare::mip_quality_compare_on_a_corpus', '--ignored', '--nocapture')
# -Guards: the rule is copied into the run folder before the first convert and the summary reads the copy, checked
# against the hash taken at the copy.
$guardsCopy = Join-Path $RunRoot 'guards.json'
$guardsHash = Join-Path $RunRoot 'guards.sha256'
$guardsSha = $null
if ($Guards) { $guardsSha = (Get-FileHash -LiteralPath $Guards -Algorithm SHA256).Hash.ToLowerInvariant() }
$summaryArgs = @('-3.13', '-I', '-X', 'utf8', $Summary, '--mipq-compare', $report, '--out', $summaryOut)
# shortcut: the summary trusts this config list; one that disagrees with the report (edited during conversion) can hide a candidate. Phase 2 passes the report's own list and rejects a mismatch.
# shortcut: PowerShell matches -RunType case-insensitively but the Python choices are lowercase-only, so 'Colour' passes here and fails there; upgrade in phase 2 by lowercasing it before the call.
if ($Guards) { $summaryArgs += @('--guards', $guardsCopy, '--guards-sha256', $guardsSha, '--run-type', $RunType, '--expected-configs', $Configs) }

if ($DryRun) {
    Write-Output "dry run: nothing is created (RunRoot $RunRoot)"
    if ($Guards) { Write-Output "guards: copy $Guards to $guardsCopy (SHA-256 $guardsSha, recorded in $guardsHash) before the first convert" }
    foreach ($p in $convertPlans) { Show-Command "convert $($p.Name)" $Sdc $p.Args @{ APPDATA = $appdata } }
    Show-Command 'score' $Scorer $scoreArgs $scoreVars
    Show-Command 'summary' 'py' $summaryArgs @{ APPDATA = $appdata }
    return
}

New-Item -ItemType Directory -Path $RunRoot | Out-Null   # fails when it exists
New-Item -ItemType Directory -Path $appdata, $logs | Out-Null
if ($Guards) {
    [IO.File]::Copy($Guards, $guardsCopy, $false)   # a new file or an error
    $copied = (Get-FileHash -LiteralPath $guardsCopy -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($copied -ne $guardsSha) { throw "$Guards changed while it was copied" }
    $fs = [IO.File]::Open($guardsHash, [IO.FileMode]::CreateNew)
    try { $b = (New-Object Text.UTF8Encoding $false).GetBytes("$guardsSha  guards.json`n"); $fs.Write($b, 0, $b.Length) } finally { $fs.Dispose() }
}
foreach ($p in $convertPlans) { New-Item -ItemType Directory -Path $p.Out -Force | Out-Null }

foreach ($p in $convertPlans) {
    Write-Output "convert $($p.Name)"
    Invoke-WithEnv @{ APPDATA = $appdata } {
        & $Sdc @($p.Args) *> $p.Log
    }
    if ($LASTEXITCODE -notin 0, 1, 4) { throw "convert $($p.Name) exited ${LASTEXITCODE}: see $($p.Log)" }  # case-insensitive: integers
    Write-Output "  exit $LASTEXITCODE"
}

$rows = foreach ($p in $convertPlans) { [ordered]@{ name = $p.Name; set = ($p.Sets -join ';'); out = $p.Out } }
$json = ConvertTo-Json -InputObject @($rows) -Depth 4
$fs = [IO.File]::Open($configsOut, [IO.FileMode]::CreateNew)   # a new file or an error
try { $b = (New-Object Text.UTF8Encoding $false).GetBytes($json); $fs.Write($b, 0, $b.Length) } finally { $fs.Dispose() }

Write-Output 'score'
$scoreLog = Join-Path $logs 'score.txt'
Invoke-WithEnv $scoreVars {
    & $Scorer @scoreArgs *> $scoreLog
}
if ($LASTEXITCODE -ne 0) { throw "the scorer exited ${LASTEXITCODE}: see $scoreLog" }

Write-Output 'summary'
Invoke-WithEnv @{ APPDATA = $appdata } {
    & py @summaryArgs
}
if ($LASTEXITCODE -ne 0) { throw "the summary exited $LASTEXITCODE" }
Write-Output "done: $summaryOut"
