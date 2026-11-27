<#
.SYNOPSIS
  Mip quality comparison run (phase 1): converts one corpus under several configurations, scores them against each
  other and writes the comparison summary. NOTHING IN THIS SCRIPT DELETES, EMPTIES, MOVES OR OVERWRITES A FILE OR
  FOLDER: -RunRoot must not exist and every file the script writes is new.

.DESCRIPTION
  tools\mipq-compare.ps1 -Sdc <sdc.exe> -Scorer <engine lib test exe> -Corpus <folder> -Configs <json> -RunRoot <new folder>
      [-BaseSet <string[]>] [-Baseline <name>] [-CorpusJson <path>] [-Ssim2 <exe>] [-Guards <guards.json>]
      [-Summary <profile-summary.py>] [-DryRun]

  -Sdc        the release sdc.exe.
  -Scorer     the engine library's test executable (cargo test -p engine --lib --release --no-run prints its path).
  -Corpus     the source folder every configuration converts (recursively, --accept-suggestions high).
  -Configs    a JSON file: [{"name": "...", "set": ["k=v", ...]}]. A name is letters, digits, '.', '_' or '-'.
  -BaseSet    --set values passed to every configuration, before its own.
  -Baseline   the configuration the others are compared with (default: the first one).
  -CorpusJson the corpus file naming the scored entries (class and source per output); without it every baseline job is scored.
  -Ssim2      ssim2.exe: its scores fill the SSIMULACRA2 columns; without it they are null.
  -Guards     the decision rule as data; adds verdicts.json and a verdict table to the summary.
  -Summary    profile-summary.py (default: beside this script).
  -DryRun     prints the commands and the environment each would run with, creates nothing.

  Layout of RunRoot: appdata\ (empty; the children's APPDATA), logs\ (convert-<name>.txt, score.txt), out\<name>\,
  configs.json, report.json, work\, summary\.

  Every child runs with APPDATA pointed at appdata\ so that no user config or preset is read; the environment is set just
  before each call and restored in a finally block, because a child inherits the session's environment. The scorer also
  gets SDC_TEST_AVX512=1: a test build caps ISPC at AVX2 unless it is set, while the release sdc.exe dispatches AVX-512
  on a capable CPU, so without it the scorer's rebuild self-check of a BC7 or BC6H level would differ from the exe's bytes.
  A convert exit of 0, 1 (a partial batch) or 4 (a validation failure) continues, because outputs are written under all
  three and the scorer scores only the corpus file's entries; 2 or 3 stops the script and names the log.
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
    [string]$Summary = (Join-Path $PSScriptRoot 'profile-summary.py'),
    [switch]$DryRun
)
$ErrorActionPreference = 'Stop'

function Invoke-WithEnv {
    # Runs $Body with $Vars set in the process environment; the old values (or their absence) come back in finally.
    param([System.Collections.IDictionary]$Vars, [scriptblock]$Body)
    $old = @{}
    try {
        foreach ($k in $Vars.Keys) {
            $old[$k] = [Environment]::GetEnvironmentVariable($k, 'Process')   # $null when it was not set
            Set-Item -LiteralPath "Env:$k" -Value ([string]$Vars[$k])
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
    foreach ($k in ($Vars.Keys | Sort-Object)) { Write-Output ("  env {0}={1}" -f $k, $Vars[$k]) }
}

foreach ($f in @($Sdc, $Scorer, $Configs, $Summary)) { if (-not (Test-Path -LiteralPath $f -PathType Leaf)) { throw "missing file: $f" } }
if (-not (Test-Path -LiteralPath $Corpus -PathType Container)) { throw "missing folder: $Corpus" }
foreach ($f in @($CorpusJson, $Ssim2, $Guards)) { if ($f -and -not (Test-Path -LiteralPath $f -PathType Leaf)) { throw "missing file: $f" } }
$RunRoot = [IO.Path]::GetFullPath($RunRoot)
if (Test-Path -LiteralPath $RunRoot) { throw "RunRoot exists (this script never overwrites): $RunRoot" }

$cfgs = @(Get-Content -LiteralPath $Configs -Raw -Encoding utf8 | ConvertFrom-Json)
if ($cfgs.Count -eq 0) { throw "no configurations in $Configs" }
$names = @($cfgs | ForEach-Object { $_.name })
foreach ($n in $names) { if ($n -notmatch '^[A-Za-z0-9][A-Za-z0-9._-]*$') { throw "bad configuration name: '$n'" } }
if (@($names | Sort-Object -Unique).Count -ne $names.Count) { throw "duplicate configuration name in $Configs" }
if ($Baseline -and ($names -notcontains $Baseline)) { throw "baseline $Baseline is not a configuration" }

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
$scoreArgs = @('--exact', 'mip_compare::mip_quality_compare_on_a_corpus', '--ignored', '--nocapture')
$summaryArgs = @('-3.13', '-I', '-X', 'utf8', $Summary, '--mipq-compare', $report, '--out', $summaryOut)
if ($Guards) { $summaryArgs += @('--guards', $Guards) }

if ($DryRun) {
    Write-Output "dry run: nothing is created (RunRoot $RunRoot)"
    foreach ($p in $convertPlans) { Show-Command "convert $($p.Name)" $Sdc $p.Args @{ APPDATA = $appdata } }
    Show-Command 'score' $Scorer $scoreArgs $scoreVars
    Show-Command 'summary' 'py' $summaryArgs @{}
    return
}

New-Item -ItemType Directory -Path $RunRoot | Out-Null   # fails when it exists
New-Item -ItemType Directory -Path $appdata, $logs | Out-Null
foreach ($p in $convertPlans) { New-Item -ItemType Directory -Path $p.Out -Force | Out-Null }

foreach ($p in $convertPlans) {
    Write-Output "convert $($p.Name)"
    Invoke-WithEnv @{ APPDATA = $appdata } {
        & $Sdc @($p.Args) *> $p.Log
    }
    if ($LASTEXITCODE -notin 0, 1, 4) { throw "convert $($p.Name) exited ${LASTEXITCODE}: see $($p.Log)" }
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
& py @summaryArgs
if ($LASTEXITCODE -ne 0) { throw "the summary exited $LASTEXITCODE" }
Write-Output "done: $summaryOut"
