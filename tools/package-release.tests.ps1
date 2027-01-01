<#
Self-check for the ZIP entry check of tools/package-release.ps1 (-CheckZip): scratch ZIPs with all entries, a missing one
and a wrong-case one. Prints each mismatch and exits 1, or exits 0 when every case matches.

  pwsh tools/package-release.tests.ps1
#>
$ErrorActionPreference = 'Stop'
$script = Join-Path $PSScriptRoot 'package-release.ps1'
$tmp = Join-Path ([IO.Path]::GetTempPath()) "package-release-tests-$([guid]::NewGuid().ToString('N'))"
New-Item -ItemType Directory $tmp | Out-Null
Add-Type -AssemblyName System.IO.Compression.FileSystem
$failures = 0

$all = 'tessalith.exe', 'sdc.exe', 'LICENSE', 'THIRD_PARTY_NOTICES.md', 'THIRD_PARTY_LICENSES.md', 'CHANGELOG.md', 'README.txt',
    'LICENSES/Apache-2.0-bc7e.txt', 'LICENSES/ISPCTextureCompressor-license.txt', 'LICENSES/bc7enc_rdo-LICENSE.txt',
    'targets/classic-skyrim.toml'

# Writes Tessalith-3.4.0-win-x64.zip under its own folder holding `$Entries` below Tessalith-3.4.0/, and returns its path.
function New-Zip([string]$Case, [string[]]$Entries) {
    $dir = Join-Path $tmp $Case
    New-Item -ItemType Directory $dir | Out-Null
    $path = Join-Path $dir 'Tessalith-3.4.0-win-x64.zip'
    $zip = [IO.Compression.ZipFile]::Open($path, 'Create')
    try {
        foreach ($e in $Entries) {
            $w = [IO.StreamWriter]::new($zip.CreateEntry("Tessalith-3.4.0/$e").Open())
            $w.Write('x')
            $w.Dispose()
        }
    } finally { $zip.Dispose() }
    $path
}

# Expects the check to exit with `$Code` and print exactly `$Missing`.
function Check([string]$Name, [string[]]$Entries, [int]$Code, [string[]]$Missing) {
    $out = @(& pwsh -NoProfile -File $script -CheckZip (New-Zip $Name $Entries))
    $exit = $LASTEXITCODE
    if ($exit -eq $Code -and ($out -join '|') -ceq ($Missing -join '|')) { "ok   $Name"; return }
    $script:failures++
    "FAIL $Name`n--- expected exit $Code, missing: $($Missing -join ', ')`n--- got exit $exit, missing: $($out -join ', ')"
}

try {
    Check 'every required entry' $all 0 @()
    Check 'missing Classic Skyrim' ($all | Where-Object { $_ -cne 'targets/classic-skyrim.toml' }) 1 @('Tessalith-3.4.0/targets/classic-skyrim.toml')
    Check 'a missing entry' ($all | Where-Object { $_ -ne 'LICENSES/bc7enc_rdo-LICENSE.txt' }) 1 @('Tessalith-3.4.0/LICENSES/bc7enc_rdo-LICENSE.txt')
    Check 'a wrong-case entry counts as missing' ($all -replace '^LICENSES/Apache-2\.0-bc7e\.txt$', 'LICENSES/apache-2.0-bc7e.txt') 1 @('Tessalith-3.4.0/LICENSES/Apache-2.0-bc7e.txt')
} finally {
    Remove-Item -Recurse -Force $tmp
}
if ($failures) { Write-Output "$failures case(s) failed"; exit 1 }
# The last case leaves $LASTEXITCODE at 1, and the CI pwsh wrapper exits with it.
exit 0
